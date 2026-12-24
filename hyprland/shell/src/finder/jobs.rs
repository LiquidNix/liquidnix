//! What the Finder does to files, one thing after another on a thread of its own, with what can be taken back. The windows share the list of what was done.
use super::{clipboard, files::{self, Answer, Bin, Done, Trouble, Watch}};
use std::{ffi::OsString, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed}, mpsc}, time::{Duration, Instant}};

pub enum Job {
    Duplicate(Vec<PathBuf>),
    /// What is on the clipboard comes to this folder.
    Paste(PathBuf, bool),
    Copy(Vec<PathBuf>),
    /// Let go on this folder, and whether they move.
    Bring(Vec<PathBuf>, PathBuf, bool),
    Trash(Vec<PathBuf>),
    PutBack(Vec<PathBuf>),
    NewFolder(PathBuf, Vec<PathBuf>),
    Rename(PathBuf, OsString),
    Empty,
    Undo,
    Redo,
    Open(PathBuf),
    /// A desktop file, and what to open with it.
    OpenWith(PathBuf, Vec<PathBuf>),
}

pub enum Say {
    Work(Option<(String, f64)>),
    /// The new one, the old one, and whether more could follow.
    Taken(PathBuf, PathBuf, bool, mpsc::Sender<(Answer, bool)>),
    /// Where things are now, and whether the new one is to be named.
    Done(Vec<PathBuf>, bool),
    Trouble(String, String),
}

/// What can be taken back, and what was taken back. For all windows, as in the Finder.
static DONE: Mutex<(Vec<Done>, Vec<Done>)> = Mutex::new((vec![], vec![]));
/// Commands that aren't finished. The program waits for them, also without a window.
pub static BUSY: AtomicUsize = AtomicUsize::new(0);

struct Watcher<'a> {
    say: &'a dyn Fn(Say) -> bool,
    stop: &'a AtomicBool,
    title: String,
    many: bool,
    /// For every other one too.
    always: Option<Answer>,
    all: u64,
    went: u64,
    since: Instant,
    told: Instant,
}
impl Watch for Watcher<'_> {
    fn taken(&mut self, new: &Path, old: &Path) -> Answer {
        if let Some(a) = self.always {
            return a;
        }
        let (to, answer) = mpsc::channel();
        // Without a window there is nobody to ask, and nothing may be lost
        if !(self.say)(Say::Taken(new.into(), old.into(), self.many, to)) {
            return Answer::Skip;
        }
        let (answer, always) = answer.recv().unwrap_or((Answer::Skip, false));
        self.always = always.then_some(answer);
        answer
    }
    fn went(&mut self, bytes: u64) -> bool {
        self.went += bytes;
        if self.since.elapsed() > Duration::from_millis(400) && self.told.elapsed() > Duration::from_millis(100) {
            self.told = Instant::now();
            (self.say)(Say::Work(Some((self.title.clone(), self.went as f64 / self.all.max(1) as f64))));
        }
        !self.stop.load(Relaxed)
    }
}

fn count(n: usize) -> String {
    if n == 1 { "1 item".into() } else { format!("{n} items") }
}
fn name(p: &Path) -> String {
    p.file_name().map_or("Computer".into(), files::shown)
}
fn folder(p: &Path) -> PathBuf {
    p.parent().unwrap_or(p).into()
}

/// Does them until the window is gone and the last one is finished.
pub fn work(jobs: mpsc::Receiver<Job>, bin: Bin, stop: Arc<AtomicBool>, say: impl Fn(Say) -> bool) {
    for job in jobs {
        stop.store(false, Relaxed);
        run(job, &bin, &stop, &say);
        say(Say::Work(None));
        BUSY.fetch_sub(1, Relaxed);
    }
}

fn run(job: Job, bin: &Bin, stop: &AtomicBool, say: &dyn Fn(Say) -> bool) {
    let watcher = |title: String, items: &[PathBuf], weigh: bool| Watcher {
        say, stop, title, many: items.len() > 1, always: None, all: if weigh { files::weigh(items) } else { 1 }, went: 0, since: Instant::now(), told: Instant::now(),
    };
    let mut named = false;
    let sound = match job {
        Job::Trash(_) => Some(crate::apps::TRASHED),
        Job::Duplicate(_) | Job::Paste(..) | Job::Bring(..) => Some(crate::apps::COPIED),
        _ => None,
    };
    let done = match job {
        Job::Copy(items) => {
            if let Err(e) = clipboard::copy(&items) {
                say(Say::Trouble("The items could not be copied.".into(), e));
            }
            return;
        }
        Job::Open(file) => {
            // The program that people chose for this kind of file. It never runs the file itself
            let done = std::process::Command::new("gio").arg("open").arg(&file).stdin(std::process::Stdio::null()).stdout(std::process::Stdio::null()).stderr(std::process::Stdio::null()).status();
            if !done.is_ok_and(|s| s.success()) {
                say(Say::Trouble(format!("“{}” can’t be opened.", name(&file)), "No application is set for this kind of file.".into()));
            }
            return;
        }
        Job::OpenWith(app, files) => {
            if !crate::openers::open(&app, &files) {
                say(Say::Trouble("The app can’t be opened.".into(), String::new()));
            }
            return;
        }
        Job::Empty => {
            let failed = crate::trash::empty();
            if failed.is_empty() {
                crate::apps::play(crate::apps::EMPTIED);
            }
            if let Some(f) = failed.first() {
                say(Say::Trouble("Some items in the Trash could not be removed.".into(), f.clone()));
            }
            // What was in it can't come back
            *DONE.lock().unwrap() = Default::default();
            say(Say::Done(vec![], false));
            return;
        }
        Job::Undo | Job::Redo => {
            let undo = matches!(job, Job::Undo);
            let last = {
                let mut all = DONE.lock().unwrap();
                if undo { all.0.pop() } else { all.1.pop() }
            };
            let Some(last) = last else { return };
            let mut done = bin.undo(last, &mut watcher(if undo { "Undoing" } else { "Redoing" }.into(), &[], false));
            let (places, trouble) = (done.places(), done.trouble.take());
            if !done.steps.is_empty() {
                let mut all = DONE.lock().unwrap();
                if undo { all.1.push(done) } else { all.0.push(done) }
            }
            tell(say, places, trouble, false);
            return;
        }
        Job::Duplicate(items) => {
            let Some(dir) = items.first().map(|i| folder(i)) else { return };
            bin.bring(&items, &dir, false, &mut watcher(format!("Duplicating {}", count(items.len())), &items, true))
        }
        Job::Paste(dir, moving) => {
            let (items, cut) = clipboard::files();
            if items.is_empty() {
                return;
            }
            let moving = moving || cut;
            let title = format!("{} {} to “{}”", if moving { "Moving" } else { "Copying" }, count(items.len()), name(&dir));
            let done = bin.bring(&items, &dir, moving, &mut watcher(title, &items, true));
            if cut && done.trouble.is_none() {
                clipboard::clear();
            }
            done
        }
        Job::Bring(mut items, dir, moving) => {
            // What is in the folder already stays there, and so does the folder itself
            items.retain(|i| i != &dir && !(moving && i.parent() == Some(&dir)));
            if items.is_empty() {
                return;
            }
            let title = format!("{} {} to “{}”", if moving { "Moving" } else { "Copying" }, count(items.len()), name(&dir));
            bin.bring(&items, &dir, moving, &mut watcher(title, &items, true))
        }
        Job::Trash(items) => bin.trash(&items),
        Job::PutBack(items) => bin.put_back(&items),
        Job::NewFolder(dir, items) => {
            named = true;
            let mut done = files::new_folder(&dir);
            if let Some(new) = done.places().first().filter(|_| !items.is_empty()) {
                let more = bin.bring(&items, new, true, &mut watcher(format!("Moving {}", count(items.len())), &items, true));
                done.steps.extend(more.steps);
                done.trouble = more.trouble;
            }
            done
        }
        Job::Rename(item, name) => files::rename(&item, &name),
    };
    let mut done = done;
    let mut places = done.places();
    if named {
        places.truncate(1);
    }
    let trouble = done.trouble.take();
    if let Some(s) = sound.filter(|_| trouble.is_none() && !done.steps.is_empty()) {
        crate::apps::play(s);
    }
    if !done.steps.is_empty() {
        let mut all = DONE.lock().unwrap();
        all.0.push(done);
        if all.0.len() > 100 {
            all.0.remove(0);
        }
        all.1.clear();
    }
    tell(say, places, trouble, named);
}

fn tell(say: &dyn Fn(Say) -> bool, places: Vec<PathBuf>, trouble: Option<Trouble>, named: bool) {
    let named = named && trouble.is_none();
    say(Say::Done(places, named));
    if let Some(t) = trouble.filter(|t| *t != Trouble::Stopped) {
        say(Say::Trouble("The operation can’t be completed.".into(), t.to_string()));
    }
}

/// Whether something can be taken back, and done again.
pub fn steps() -> (bool, bool) {
    let all = DONE.lock().unwrap();
    (!all.0.is_empty(), !all.1.is_empty())
}
