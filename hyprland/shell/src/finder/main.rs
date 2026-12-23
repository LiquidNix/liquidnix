//! liquidnix-finder: our own Finder.
//!   liquidnix-finder [FOLDER | FILE]…     a window for each folder, or for the folder of a file with that file chosen; without one the home folder
//!   liquidnix-finder --trash              the Trash
//!   liquidnix-finder --service            no window, but there for "Show in Folder" of other programs (org.freedesktop.FileManager1): our session starts it
//! There is one program for all windows: a second start only tells the first one what to open.
#[path = "../apps.rs"]
#[allow(dead_code)]
mod apps;
#[path = "../assets.rs"]
mod assets;
#[path = "../controls.rs"]
#[allow(dead_code)]
mod controls;
#[path = "../draw.rs"]
#[allow(dead_code)]
mod draw;
#[path = "../ease.rs"]
mod ease;
#[path = "../field.rs"]
#[allow(dead_code)]
mod field;
#[path = "../font.rs"]
#[allow(dead_code)]
mod font;
#[path = "../hypr.rs"]
#[allow(dead_code)]
mod hypr;
#[path = "../keys.rs"]
#[allow(dead_code)]
mod keys;
#[path = "../settings.rs"]
#[allow(dead_code)]
mod settings;
#[path = "../symbols.rs"]
#[allow(dead_code)]
mod symbols;
#[path = "../trash.rs"]
#[allow(dead_code)]
mod trash;
#[path = "../window.rs"]
#[allow(dead_code)]
mod window;
mod clipboard;
mod clock;
mod files;
mod folder;
mod info;
mod jobs;
mod menubar;
mod openers;
mod service;
mod view;

use calloop::channel::Sender;
use folder::{Entry, Sort};
use jobs::{BUSY, Job, Say};
use std::{
    collections::VecDeque, error::Error, ffi::{OsStr, OsString}, io::{Read, Write},
    os::unix::{ffi::{OsStrExt, OsStringExt}, net::{UnixDatagram, UnixStream}}, path::{Path, PathBuf},
    sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}, mpsc}, time::Duration,
};
use view::{Command, Effect, Finder, Hit, Item, Question, Side, Style};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;
use window::{App, Event, ResizeEdge, Wish};

/// The window has the radius of one with a toolbar because of this name (../../plugin/TitleBar.cpp).
const ID: &str = "liquidnix-finder";
const LEAST: (f64, f64) = (520., 260.);

fn main() {
    apps::take_over();
    if let Err(e) = run() {
        eprintln!("liquidnix-finder: {e}");
        std::process::exit(1);
    }
}

fn home() -> PathBuf {
    std::env::var_os("HOME").filter(|h| !h.is_empty()).unwrap_or("/".into()).into()
}
/// A socket of this session: another Hyprland, such as a test in a window, has its own.
fn socket(name: impl std::fmt::Display) -> PathBuf {
    let session = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default();
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())).join(format!("liquidnix-finder-{}{name}.sock", &session[..session.len().min(24)]))
}

/// A folder, and what to choose in it.
struct Place(PathBuf, Vec<OsString>);
impl Place {
    fn of(path: &Path) -> Option<Self> {
        if path.is_dir() {
            return Some(Self(path.into(), vec![]));
        }
        std::fs::symlink_metadata(path).ok()?;
        Some(Self(path.parent()?.into(), vec![path.file_name()?.into()]))
    }
}

enum Go {
    Open(Place),
    Info(PathBuf),
    /// A window has gone, or a command has ended.
    Closed,
}

/// Where the windows ask for another one.
static WINDOWS: Mutex<Option<mpsc::Sender<Go>>> = Mutex::new(None);
fn tell(go: Go) {
    if let Some(to) = &*WINDOWS.lock().unwrap() {
        let _ = to.send(go);
    }
}

fn run() -> Result<(), Box<dyn Error>> {
    let (mut paths, mut stays) = (vec![], false);
    for a in std::env::args_os().skip(1) {
        match a.to_str() {
            Some("--clipboard") => return clipboard::hold(),
            Some("--trash") => paths.push(trash_folder()),
            Some("--service") => stays = true,
            Some(o) if o.starts_with("--") => {
                println!("liquidnix-finder [FOLDER | FILE]… | --trash | --service");
                return Ok(());
            }
            Some(u) if u.starts_with("file://") => paths.push(clipboard::path(u).ok_or("not the address of a file")?),
            _ => paths.push(std::path::absolute(&a)?),
        }
    }
    let mut places = vec![];
    for p in &paths {
        places.push(Place::of(p).ok_or_else(|| format!("there is no {}", p.display()))?);
    }
    if paths.is_empty() && !stays {
        paths.push(home());
        places.push(Place(home(), vec![]));
    }
    folder::use_language();
    let own = socket("");
    if let Ok(other) = UnixDatagram::unbound() && other.connect(&own).is_ok() {
        for p in &paths {
            other.send(p.as_os_str().as_bytes())?;
        }
        return Ok(());
    }
    let _ = std::fs::remove_file(&own);
    let listener = UnixDatagram::bind(&own)?;
    let (to, orders) = mpsc::channel();
    *WINDOWS.lock().unwrap() = Some(to);
    std::thread::spawn(move || {
        let mut text = [0; 8192];
        while let Ok(n) = listener.recv(&mut text) {
            if let Some(place) = Place::of(Path::new(OsStr::from_bytes(&text[..n]))) {
                tell(Go::Open(place));
            }
        }
    });
    if stays {
        service::offer(|p| tell(Go::Open(p)), |p| tell(Go::Info(p)))?;
    }
    places.into_iter().for_each(|p| tell(Go::Open(p)));
    let (mut open, mut number) = (0, 0);
    let failure = Arc::new(Mutex::new(None));
    loop {
        let go = match orders.recv_timeout(Duration::from_millis(if open > 0 || stays { 60_000 } else { 50 })) {
            Ok(go) => go,
            // A copy goes on when its window is closed
            Err(_) if open == 0 && !stays && BUSY.load(Relaxed) == 0 => break,
            Err(_) => continue,
        };
        match go {
            Go::Open(place) => {
                (open, number) = (open + 1, number + 1);
                let failure = failure.clone();
                std::thread::spawn(move || {
                    let to = socket(format!("-{}-{number}", std::process::id()));
                    let _ = std::fs::remove_file(&to);
                    let title = view::title(&place.0);
                    let done = UnixDatagram::bind(&to).map_err(Into::into).and_then(|l| window::run(ID, &title, |look, sender| Window::new(place, look, sender, l, to.clone(), number)));
                    let _ = std::fs::remove_file(&to);
                    if let Err(e) = done {
                        *failure.lock().unwrap() = Some(e.to_string());
                    }
                    tell(Go::Closed);
                });
            }
            Go::Info(path) => {
                open += 1;
                std::thread::spawn(move || {
                    let done = info::known(&path).map(|known| window::run(info::ID, &info::title(&path), |look, to| info::Info::new(path.clone(), known, look, to)));
                    if let Some(Err(e)) = done {
                        eprintln!("liquidnix-finder: {e}");
                    }
                    tell(Go::Closed);
                });
            }
            Go::Closed => open -= 1,
        }
    }
    let _ = std::fs::remove_file(&own);
    let failed: Option<String> = failure.lock().unwrap().take();
    failed.map_or(Ok(()), |e| Err(e.into()))
}

enum Message {
    Folder(PathBuf, Result<Vec<Entry>, String>, String),
    Sides(Vec<Side>),
    /// The choice in a menu.
    Chosen(usize),
    /// The same in the menu bar.
    Command(Command),
    /// The menu has gone, and another window is in front.
    Away,
    Themes(apps::Themes),
    Icon(apps::Warm),
    Settings,
    Job(Say),
}

/// What a question on the window is about.
enum Asked {
    Taken(mpsc::Sender<(files::Answer, bool)>),
    Empty,
    Nothing,
}

struct Window {
    view: Finder,
    to: Sender<Message>,
    jobs: mpsc::Sender<Job>,
    stop: Arc<AtomicBool>,
    /// Ends the thread that watches the folders before.
    over: Arc<AtomicBool>,
    socket: PathBuf,
    choices: Vec<Command>,
    menu: bool,
    active: bool,
    /// The new folder gets its name as soon as it is there.
    edit_next: bool,
    questions: VecDeque<(Question, Asked)>,
    title: PathBuf,
    menus: Option<menubar::Menus>,
}

impl Window {
    fn new(place: Place, look: draw::Look, to: Sender<Message>, listener: UnixDatagram, socket: PathBuf, number: usize) -> Self {
        let (jobs, orders) = mpsc::channel();
        let stop = Arc::new(AtomicBool::new(false));
        let (say, halt) = (to.clone(), stop.clone());
        let bin = files::Bin { home: apps::data_home().join("Trash"), disks: true };
        std::thread::spawn(move || jobs::work(orders, bin, halt, move |s| say.send(Message::Job(s)).is_ok()));
        let say = to.clone();
        std::thread::spawn(move || say.send(Message::Themes(apps::Icons::look(None))));
        let say = to.clone();
        settings::watch(move || _ = say.send(Message::Settings));
        let say = to.clone();
        std::thread::spawn(move || watch_disks(|| say.send(Message::Sides(sides())).is_ok()));
        let say = to.clone();
        std::thread::spawn(move || {
            let mut text = [0; 64];
            while let Ok(n) = listener.recv(&mut text) {
                let chosen = std::str::from_utf8(&text[..n]).ok().and_then(|t| t.strip_prefix("chosen ")?.parse().ok());
                if chosen.is_some_and(|c| say.send(Message::Chosen(c)).is_err()) {
                    return;
                }
            }
        });
        let mut view = Finder::new(look, &place.0);
        view.day24 = settings::on("clock.24h");
        remembered(&mut view);
        let style = std::mem::replace(&mut view.style, Style::Icons);
        view.set_style(style);
        view.wants(place.1);
        let say = to.clone();
        let menus = menubar::Menus::new(number, move |c| _ = say.send(Message::Command(c)));
        let mut all = Self {
            menus, view, to, jobs, stop, over: Arc::default(), socket, choices: vec![], menu: false, active: true, edit_next: false, questions: VecDeque::new(), title: place.0,
        };
        all.read();
        all.show_menus();
        all
    }
    fn show_menus(&self) {
        if let Some(m) = &self.menus {
            m.show(self.view.menu_bar(jobs::steps()));
        }
    }

    /// Reads the folders on screen on another thread, and again when they change.
    fn read(&mut self) {
        self.over.store(true, Relaxed);
        self.over = Arc::default();
        let (to, hidden) = (self.to.clone(), self.view.hidden);
        // The one with the keys first
        let mut all: Vec<PathBuf> = self.view.panes.iter().map(|p| p.path.clone()).collect();
        all.sort_by_key(|p| p != self.view.path());
        // The Trash is that of every disk
        let bin = apps::data_home().join("Trash/files");
        let others: Vec<PathBuf> = if all.contains(&bin) { trash::trashes().into_iter().skip(1).map(|t| t.join("files")).collect() } else { vec![] };
        all.extend(others.iter().cloned());
        folder::watch(all, self.over.clone(), move |p| {
            let p = if others.iter().any(|o| o == p) { &bin } else { p };
            let entries = if *p == *bin { folder::read_trash(p) } else { folder::read(p, hidden) }.map_err(|e| match e.kind() {
                std::io::ErrorKind::PermissionDenied => "You don’t have permission to see the contents of this folder.".to_string(),
                std::io::ErrorKind::NotFound => "This folder isn’t there any more.".into(),
                _ => e.to_string(),
            });
            let free = rustix::fs::statvfs(p).map_or(String::new(), |s| folder::size(s.f_bavail * s.f_frsize));
            to.send(Message::Folder(p.into(), entries, free)).is_ok()
        });
    }
    /// As on the Mac: moved on the same disk, copied to another one; Option copies and Command moves. What other programs give out is copied,
    /// since they can't say that they mean it to go away.
    fn moves(&self, to: &Path, kind: &str) -> bool {
        let Some(disk) = clipboard::ours(kind) else { return self.view.held & view::COMMAND != 0 && !self.view.carried.is_empty() };
        let held = self.view.held;
        to == trash_folder() || (held & view::OPTION == 0 && (held & view::COMMAND != 0 || clipboard::disk_of(&[to.into()]) == Some(disk)))
    }
    fn job(&self, job: Job) {
        BUSY.fetch_add(1, Relaxed);
        if self.jobs.send(job).is_err() {
            BUSY.fetch_sub(1, Relaxed);
        }
    }
    fn ask(&mut self, q: Question, about: Asked) {
        self.view.stop_editing();
        self.questions.push_back((q, about));
        self.next_question();
    }
    fn next_question(&mut self) {
        if self.view.question.is_none() && let Some((q, _)) = self.questions.front_mut() {
            self.view.question = Some(Question { title: q.title.clone(), text: q.text.clone(), buttons: q.buttons.clone(), all: q.all, lossy: q.lossy });
        }
    }
    fn answer(&mut self, n: usize) {
        let all = self.view.question.take().and_then(|q| q.all).unwrap_or(false);
        match self.questions.pop_front().map(|q| q.1) {
            Some(Asked::Taken(to)) => {
                use files::Answer::*;
                let _ = to.send(([KeepBoth, Replace, Skip, Stop][n.min(3)], all));
            }
            Some(Asked::Empty) if n == 0 => self.job(Job::Empty),
            _ => {}
        }
        self.next_question();
    }

    fn command(&mut self, c: Command, wish: &mut Wish) {
        let chosen = self.view.chosen();
        let here = self.view.path().to_path_buf();
        let trash = self.view.in_trash();
        match c {
            Command::Open => {
                let folders: Vec<PathBuf> = chosen.iter().filter(|p| p.is_dir()).cloned().collect();
                chosen.iter().filter(|p| !p.is_dir()).for_each(|p| self.job(Job::Open(p.clone())));
                if let ([one], 1) = (&folders[..], chosen.len()) {
                    let done = self.view.go(one);
                    self.all(done, wish);
                } else {
                    folders.into_iter().for_each(|f| tell(Go::Open(Place(f, vec![]))));
                }
            }
            Command::OpenWith(app) if !chosen.is_empty() => self.job(Job::OpenWith(app, chosen)),
            Command::Info => {
                let of = if chosen.is_empty() { vec![here] } else { chosen };
                of.into_iter().take(10).for_each(|p| tell(Go::Info(p)));
            }
            Command::NewWindow => tell(Go::Open(Place(home(), vec![]))),
            Command::NewFolder if !trash => self.job(Job::NewFolder(here, vec![])),
            Command::FolderWithSelection if !trash && !chosen.is_empty() => self.job(Job::NewFolder(here, chosen)),
            Command::Rename if !trash => self.view.edit(),
            Command::Trash if !trash && !chosen.is_empty() => self.job(Job::Trash(chosen)),
            Command::PutBack if trash && !chosen.is_empty() => self.job(Job::PutBack(chosen)),
            Command::EmptyTrash if trash::full() => {
                // What the question is about has to be on the window
                if here == trash_folder() {
                    self.read();
                }
                let q = Question {
                    title: "Empty the Trash?".into(), text: match trash::count() {
                        1 => "The item in it is removed for good. This can’t be undone.".into(),
                        n => format!("The {n} items in it are removed for good. This can’t be undone."),
                    }, buttons: vec!["Empty Trash".into(), "Cancel".into()], all: None, lossy: true,
                };
                self.ask(q, Asked::Empty);
            }
            Command::Duplicate if !trash && !chosen.is_empty() => self.job(Job::Duplicate(chosen)),
            Command::Copy if !chosen.is_empty() => self.job(Job::Copy(chosen)),
            Command::CopyPath if !chosen.is_empty() => wish.copy = Some(chosen.iter().map(|p| p.to_string_lossy()).collect::<Vec<_>>().join("\n")),
            Command::Paste | Command::MoveHere if !trash => self.job(Job::Paste(here, c == Command::MoveHere)),
            Command::SelectAll | Command::DeselectAll => self.view.select_all(c == Command::SelectAll),
            Command::Undo => self.job(Job::Undo),
            Command::Redo => self.job(Job::Redo),
            Command::Style(s) => {
                let done = self.view.set_style(s);
                self.all(done, wish);
                self.remember();
            }
            Command::Sort(s) => {
                self.view.sort_by(s);
                self.remember();
            }
            Command::Back | Command::Forward => {
                let done = self.view.back(c == Command::Forward);
                self.all(done, wish);
            }
            Command::Up => {
                if let Some(up) = here.parent() {
                    let done = self.view.go(up);
                    self.all(done, wish);
                }
            }
            Command::Go(to) => {
                let done = self.view.go(&to);
                self.all(done, wish);
            }
            Command::Hidden => {
                self.view.hidden = !self.view.hidden;
                self.read();
                self.remember();
            }
            Command::PathBar => {
                self.view.show_bars(!self.view.path_bar, self.view.status_bar);
                self.remember();
            }
            Command::StatusBar => {
                self.view.show_bars(self.view.path_bar, !self.view.status_bar);
                self.remember();
            }
            Command::Close => wish.close = true,
            Command::Minimize => wish.minimize = true,
            Command::Zoom => wish.zoom = true,
            _ => {}
        }
    }
    fn all(&mut self, effects: Vec<Effect>, wish: &mut Wish) {
        for e in effects {
            match e {
                Effect::Command(c) => self.command(c, wish),
                Effect::Read => self.read(),
                Effect::Name(item, name) => self.job(Job::Rename(item, name)),
                Effect::Answer(n) => self.answer(n),
                Effect::Stop => self.stop.store(true, Relaxed),
                Effect::Carry(pane) => {
                    let (size, at, all) = self.view.in_hand(pane);
                    // Drawn now: the window goes on while the picture is in the hand
                    let picture = cairo::RecordingSurface::create(cairo::Content::ColorAlpha, None);
                    let Ok(picture) = picture else { continue };
                    if let Ok(c) = cairo::Context::new(&picture) {
                        self.view.paint_hand(&c, pane, &all);
                    }
                    wish.carry = Some(window::Carry { forms: clipboard::dragged(&self.view.carried), picture: (size, at, Box::new(move |c| {
                        let _ = c.set_source_surface(&picture, 0., 0.);
                        let _ = c.paint();
                    })) });
                }
                Effect::Minimize => wish.minimize = true,
                Effect::Zoom => wish.zoom = true,
                Effect::Popup(items, at) => {
                    self.choices.clear();
                    let items = rows(&items, &mut self.choices);
                    let message = serde_json::json!({ "pid": std::process::id(), "x": at.0, "y": at.1, "rows": items, "to": self.socket });
                    if ask(&format!("popup {message}")) {
                        self.menu = true;
                        self.wait_for_menu();
                    }
                }
            }
        }
    }
    /// The compositor doesn't tell a window without the keyboard when a menu has gone.
    fn wait_for_menu(&self) {
        let to = self.to.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(1));
            while hypr::json("activewindow")["pid"] == std::process::id() {
                std::thread::sleep(Duration::from_millis(500));
            }
            to.send(Message::Away)
        });
    }

    fn news(&mut self, m: Message, wish: &mut Wish) {
        match m {
            Message::Folder(path, entries, free) => {
                let waited = self.view.panes.iter().any(|p| p.path == path && !p.wanted.is_empty());
                if path == self.view.path() {
                    self.view.free = free;
                }
                // Where we are has gone: to the nearest folder that is still there
                if entries.is_err() && path == self.view.path() && !path.exists() {
                    let there = path.ancestors().find(|p| p.is_dir()).unwrap_or(Path::new("/")).to_path_buf();
                    let done = self.view.go(&there);
                    return self.all(done, wish);
                }
                self.view.read(&path, entries);
                if waited && path == self.view.path() && self.view.panes[self.view.focus].wanted.is_empty() {
                    self.view.reveal_chosen();
                    if std::mem::take(&mut self.edit_next) {
                        self.view.edit();
                    }
                }
            }
            Message::Sides(s) => {
                self.view.sides = s;
                // A disk brings its Trash with it, or takes it away
                if self.view.path() == trash_folder() {
                    self.read();
                }
            }
            Message::Chosen(n) => {
                if let Some(c) = std::mem::take(&mut self.choices).into_iter().nth(n) {
                    self.command(c, wish);
                }
            }
            Message::Command(c) => self.command(c, wish),
            Message::Away => {
                if std::mem::take(&mut self.menu) {
                    self.view.active = self.active;
                }
            }
            Message::Themes(t) => self.view.icons = Some(apps::Icons::of(t)),
            Message::Icon(i) => {
                if let Some(icons) = &mut self.view.icons {
                    icons.warmed(i);
                }
            }
            Message::Settings => {
                draw::set_accent(&settings::text("look.accent"));
                self.view.day24 = settings::on("clock.24h");
                self.view.look = hypr::monitor(None).look;
            }
            Message::Job(Say::Work(w)) => self.view.work = w,
            Message::Job(Say::Trouble(title, text)) => self.ask(Question { title, text, buttons: vec!["OK".into()], all: None, lossy: false }, Asked::Nothing),
            Message::Job(Say::Taken(new, old, many, to)) => {
                let name = |p: &Path| p.file_name().map(files::shown).unwrap_or_default();
                let place = old.parent().map(view::title).unwrap_or_default();
                let q = Question {
                    title: format!("“{}” is already in “{place}”.", name(&old)),
                    text: if new.is_dir() { "Do you want to replace the folder with the one you’re bringing?" } else { "Do you want to replace it with the one you’re bringing?" }.into(),
                    buttons: ["Keep Both", "Replace", "Skip", "Stop"].map(String::from).into(), all: many.then_some(false), lossy: false,
                };
                self.ask(q, Asked::Taken(to));
            }
            Message::Job(Say::Done(places, named)) => {
                let here: Vec<OsString> = places.iter().filter(|p| p.parent() == Some(self.view.path())).filter_map(|p| Some(p.file_name()?.into())).collect();
                if !here.is_empty() {
                    self.edit_next = named;
                    self.view.wants(here);
                }
                self.read();
            }
        }
    }
    fn remember(&self) {
        let v = &self.view;
        let style = ["icons", "list", "columns"][v.style as usize];
        let sort = ["name", "modified", "size", "kind"][v.sort.0 as usize];
        let all = serde_json::json!({ "style": style, "sort": sort, "up": v.sort.1, "hidden": v.hidden, "path_bar": v.path_bar, "status_bar": v.status_bar });
        let file = remembers();
        let new = file.with_extension("json.new");
        let _ = file.parent().map(std::fs::create_dir_all);
        if let Err(e) = std::fs::write(&new, format!("{all:#}\n")).and_then(|()| std::fs::rename(&new, &file)) {
            eprintln!("liquidnix-finder: {}: {e}", file.display());
        }
    }
}

fn remembers() -> PathBuf {
    apps::config_dir().join("liquidnix/finder.json")
}
/// How the last window was.
fn remembered(v: &mut Finder) {
    let all: serde_json::Value = std::fs::read_to_string(remembers()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    v.style = match all["style"].as_str() { Some("list") => Style::List, Some("columns") => Style::Columns, _ => Style::Icons };
    let sort = match all["sort"].as_str() { Some("modified") => Sort::Modified, Some("size") => Sort::Size, Some("kind") => Sort::Kind, _ => Sort::Name };
    v.sort = (sort, all["up"].as_bool().unwrap_or(true));
    let on = |k: &str| all[k].as_bool().unwrap_or(false);
    v.hidden = on("hidden");
    v.begin_bars(on("path_bar"), on("status_bar"));
}

/// The rows of a menu for the panels: what can be chosen gets the number of its command.
fn rows(items: &[Option<Item>], choices: &mut Vec<Command>) -> serde_json::Value {
    items.iter().map(|i| {
        let Some(i) = i else { return serde_json::Value::Null };
        let mut row = serde_json::json!({ "label": i.label, "note": i.note, "icon": i.icon, "key": i.key, "on": i.on });
        if !i.sub.is_empty() {
            row["sub"] = rows(&i.sub, choices);
        } else if let Some(c) = &i.command {
            row["id"] = choices.len().into();
            choices.push(c.clone());
        }
        row
    }).collect()
}

/// The folders at the left: the user's own (xdg-user-dirs), the computer, disks and the Trash.
fn sides() -> Vec<Side> {
    let title = |t: &str| Side { title: t.into(), icon: "", path: None };
    let side = |icon, path: PathBuf| Side { title: view::title(&path), icon, path: Some(path) };
    let mut all = vec![title("Favorites")];
    let config = std::env::var_os("XDG_CONFIG_HOME").filter(|d| !d.is_empty()).map_or_else(|| home().join(".config"), PathBuf::from);
    let named = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    for (key, usual, icon) in [("DESKTOP", "Desktop", "fi-menubar-dock-rectangle"), ("DOCUMENTS", "Documents", "fi-document"), ("DOWNLOAD", "Downloads", "fi-arrow-down-circle")] {
        let line = named.lines().find_map(|l| l.trim().strip_prefix(&format!("XDG_{key}_DIR=\""))?.strip_suffix('"'));
        let path = match line.map(|l| (l, l.strip_prefix("$HOME"))) {
            Some((_, Some(rest))) => home().join(rest.trim_start_matches('/')),
            Some((l, None)) => l.into(),
            None => home().join(usual),
        };
        // A folder that isn't used is set to the home folder
        if path.is_dir() && path != home() {
            all.push(side(icon, path));
        }
    }
    all.push(side("fi-house", home()));
    all.push(title("Locations"));
    all.push(side("fi-internaldrive", "/".into()));
    all.extend(disks().into_iter().map(|d| side("fi-externaldrive", d)));
    all.push(Side { title: "Trash".into(), icon: "fi-trash", path: Some(trash_folder()) });
    all
}
/// It is made when it isn't there, for its owner only as the rules for it have it.
fn trash_folder() -> PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    let path = apps::data_home().join("Trash/files");
    let _ = std::fs::DirBuilder::new().recursive(true).mode(0o700).create(&path);
    path
}
/// What is mounted where disks of people are.
fn disks() -> Vec<PathBuf> {
    let text = std::fs::read("/proc/self/mountinfo").unwrap_or_default();
    let mut all: Vec<PathBuf> = text.split(|b| *b == b'\n').filter_map(|l| {
        let place = l.split(|b| *b == b' ').nth(4)?;
        // \040 and such for spaces
        let (mut path, mut i) = (vec![], 0);
        while i < place.len() {
            let code = place.get(i + 1..i + 4).filter(|_| place[i] == b'\\').and_then(|d| u8::from_str_radix(std::str::from_utf8(d).ok()?, 8).ok());
            path.push(code.unwrap_or(place[i]));
            i += if code.is_some() { 4 } else { 1 };
        }
        let path = PathBuf::from(OsString::from_vec(path));
        ["/run/media", "/media", "/mnt"].iter().any(|d| path.starts_with(d)).then_some(path)
    }).collect();
    all.sort();
    all.dedup();
    all
}
/// Now, and each time something is mounted or taken away.
fn watch_disks(changed: impl Fn() -> bool) {
    use rustix::event::{PollFd, PollFlags, Timespec, poll};
    let Ok(file) = std::fs::File::open("/proc/self/mountinfo") else {
        changed();
        return;
    };
    while changed() {
        while poll(&mut [PollFd::new(&file, PollFlags::PRI)], Some(&Timespec { tv_sec: 3600, tv_nsec: 0 })) == Ok(0) {}
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// Which edge of the window the pointer is at.
fn edge(p: (f64, f64), size: (f64, f64)) -> Option<(ResizeEdge, Shape)> {
    const NEAR: f64 = 4.;
    let (left, right) = (p.0 < NEAR, p.0 >= size.0 - NEAR);
    let (top, bottom) = (p.1 < NEAR, p.1 >= size.1 - NEAR);
    Some(match (left, right, top, bottom) {
        (true, _, true, _) => (ResizeEdge::TopLeft, Shape::NwResize),
        (_, true, true, _) => (ResizeEdge::TopRight, Shape::NeResize),
        (true, _, _, true) => (ResizeEdge::BottomLeft, Shape::SwResize),
        (_, true, _, true) => (ResizeEdge::BottomRight, Shape::SeResize),
        (true, ..) => (ResizeEdge::Left, Shape::WResize),
        (_, true, ..) => (ResizeEdge::Right, Shape::EResize),
        (_, _, true, _) => (ResizeEdge::Top, Shape::NResize),
        (_, _, _, true) => (ResizeEdge::Bottom, Shape::SResize),
        _ => return None,
    })
}

impl App for Window {
    type Message = Message;

    fn size(&self) -> (f64, f64) {
        self.view.size
    }
    fn sizes(&self) -> Option<(f64, f64)> {
        Some(LEAST)
    }
    fn menus(&self) -> Option<(String, String)> {
        self.menus.as_ref()?.place()
    }
    fn accepts(&self, offered: &[String]) -> Option<String> {
        clipboard::best(offered)
    }
    fn paint(&mut self, c: &cairo::Context, _: bool) -> Option<Duration> {
        let next = self.view.paint(c);
        if let Some(icons) = self.view.icons.as_ref().filter(|_| !self.view.wanted.is_empty()) {
            let to = self.to.clone();
            icons.warm(self.view.wanted.iter().map(String::as_str), move |i| to.send(Message::Icon(i)).is_ok());
            self.view.wanted.clear();
        }
        next
    }
    fn event(&mut self, event: Event<Message>, wish: &mut Wish) {
        wish.redraw = true;
        let moves = matches!(event, Event::Point(_) | Event::Leave | Event::Scroll(..) | Event::Sideways(..) | Event::Held(_) | Event::Message(Message::Icon(_)));
        let effects = match event {
            Event::Point(at) if let Some(carry) = self.view.takes(at) => vec![carry],
            Event::Point(at) => {
                wish.redraw = self.view.point(Some(at));
                wish.cursor = Some(match (edge(at, self.view.size), self.view.at(at)) {
                    (Some((_, shape)), _) => shape,
                    (_, Some(Hit::Divider(_))) => Shape::ColResize,
                    _ => Shape::Default,
                });
                vec![]
            }
            Event::Leave => {
                wish.redraw = self.view.point(None);
                vec![]
            }
            Event::Press(at, clicks) => {
                if let Some((edge, _)) = edge(at, self.view.size) {
                    wish.resize = Some(edge);
                    return;
                }
                let hit = self.view.at(at);
                let effects = self.view.press(at, clicks);
                if hit == Some(Hit::Toolbar) {
                    wish.drag = clicks == 1;
                    if clicks == 2 {
                        match settings::text("window.double_click").as_str() {
                            "minimize" => wish.minimize = true,
                            "none" => {}
                            _ => wish.zoom = true,
                        }
                    }
                }
                effects
            }
            Event::Release(at) => {
                let before = (self.view.style, self.view.sort);
                let effects = self.view.release(at);
                if before != (self.view.style, self.view.sort) {
                    self.remember();
                }
                effects
            }
            Event::Menu(at) => self.view.menu(at),
            Event::Held(down) => {
                self.view.held = down;
                wish.redraw = false;
                vec![]
            }
            Event::Scroll(at, by) => {
                // Shift turns a wheel to the side
                wish.redraw = if self.view.held & view::SHIFT != 0 { self.view.sideways(by) } else { self.view.wheel(at, by) };
                wish.redraw |= self.view.point(Some(at));
                vec![]
            }
            Event::Sideways(at, by) => {
                wish.redraw = self.view.sideways(by);
                wish.redraw |= self.view.point(Some(at));
                vec![]
            }
            Event::Key(k) => self.view.key(&k, wish),
            Event::Size(size, active) => {
                self.view.size = size.map_or(self.view.size, |s| (s.0.max(LEAST.0), s.1.max(LEAST.1)));
                // Another window may have made a disk's first Trash, which nobody watches yet
                if active && !self.active && self.view.path() == trash_folder() {
                    self.read();
                }
                self.active = active;
                self.menu &= !active;
                if !active {
                    self.view.held = 0;
                }
                self.view.active = active || self.menu;
                self.view.settle();
                self.view.end_columns();
                vec![]
            }
            Event::Paste(text) => {
                self.view.paste(&text);
                vec![]
            }
            Event::Look(look) => {
                self.view.look = look;
                vec![]
            }
            Event::Close => {
                wish.close = true;
                vec![]
            }
            Event::Message(m) => {
                self.news(m, wish);
                vec![]
            }
            Event::Over(over) => {
                let to = self.view.over(over.as_ref().map(|o| o.0));
                wish.take = to.zip(over).map(|(to, o)| if self.moves(&to, &o.1) { window::Take::Move } else { window::Take::Copy });
                vec![]
            }
            Event::Dropped(at, kind, data, moves) => {
                let to = self.view.over(Some(at));
                self.view.over(None);
                let items = clipboard::listed(&data);
                if let Some(to) = to.filter(|_| !items.is_empty()) {
                    // Only what our own windows give out is taken away from where it was
                    let moves = moves && self.moves(&to, &kind);
                    self.job(if to == trash_folder() { Job::Trash(items) } else { Job::Bring(items, to, moves) });
                }
                self.view.carried.clear();
                vec![]
            }
            Event::Carried => {
                // What was let go here may still be on its way: `Dropped` clears the list too
                self.view.carried.clear();
                self.view.over(None);
                vec![]
            }
            Event::Raw(..) | Event::Shape(..) => vec![],
        };
        self.all(effects, wish);
        if !moves {
            self.show_menus();
        }
        if self.view.path() != self.title {
            self.title = self.view.path().into();
            wish.title = Some(if self.view.in_trash() { "Trash".into() } else { view::title(&self.title) });
        }
        if wish.close {
            self.over.store(true, Relaxed);
            let done = self.view.finish_editing();
            for e in done {
                if let Effect::Name(item, name) = e {
                    self.job(Job::Rename(item, name));
                }
            }
        }
    }
}

/// Whether the panels took a message.
fn ask(message: &str) -> bool {
    let send = || -> Option<String> {
        let instance = std::env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?;
        let path = format!("{}/liquidnix-{}.sock", std::env::var("XDG_RUNTIME_DIR").ok()?, &instance[..instance.len().min(24)]);
        let mut socket = UnixStream::connect(path).ok()?;
        socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
        socket.write_all(message.as_bytes()).ok()?;
        socket.shutdown(std::net::Shutdown::Write).ok()?;
        let mut answer = String::new();
        socket.read_to_string(&mut answer).ok()?;
        Some(answer)
    };
    send().as_deref() == Some("ok")
}
