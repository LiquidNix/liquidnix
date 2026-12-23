//! What the Finder does to files, without any window. The rules, in order of importance:
//!   nothing is ever replaced without an answer, and what is replaced goes to the Trash;
//!   a copy is made beside its place under a hidden name and gets its real name only when it is complete;
//!   what is moved to another disk is removed only after its copy is on that disk, and only what was copied;
//!   everything can be undone, unless it has changed since.
//! Names are bytes and never have to be text.
use super::clock;
use rustix::{fs::{self as sys, AtFlags, CWD, RenameFlags, XattrFlags}, io::Errno};
use std::{
    ffi::{OsStr, OsString},
    fmt, fs::{self, File, FileTimes, Metadata, OpenOptions}, io::{self, Read, Write},
    os::unix::{ffi::{OsStrExt, OsStringExt}, fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt, symlink}},
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
    time::SystemTime,
};

#[derive(Debug, PartialEq)]
pub enum Trouble {
    /// Someone pressed Stop.
    Stopped,
    IntoItself(PathBuf),
    /// The folder that would be replaced holds what should replace it.
    HoldsIt(PathBuf),
    Taken(OsString),
    BadName(OsString),
    /// It isn't what it was when we were done with it.
    Changed(PathBuf),
    /// Neither a file, a folder nor a link.
    Special(PathBuf),
    /// The copy is complete, but these originals could not be removed.
    Remains(PathBuf, String),
    NoTrash(PathBuf),
    System(PathBuf, String),
}
use Trouble::*;

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let n = |p: &Path| shown(p.file_name().unwrap_or(p.as_os_str()));
        match self {
            Stopped => write!(f, "Stopped."),
            IntoItself(p) => write!(f, "The folder “{}” can’t be put into itself.", n(p)),
            HoldsIt(p) => write!(f, "The folder “{}” can’t be replaced by something inside it.", n(p)),
            Taken(p) => write!(f, "The name “{}” is already taken.", shown(p)),
            BadName(p) => write!(f, "The name “{}” can’t be used.", shown(p)),
            Changed(p) => write!(f, "“{}” has changed since, so it was left alone.", n(p)),
            Special(p) => write!(f, "“{}” is not a file or folder that can be copied.", n(p)),
            Remains(p, e) => write!(f, "“{}” was copied, but the original could not be removed: {e}.", n(p)),
            NoTrash(p) => write!(f, "The disk of “{}” can’t have a Trash.", n(p)),
            System(p, e) => write!(f, "“{}”: {e}.", n(p)),
        }
    }
}

/// A name as text, for people only.
pub fn shown(name: &OsStr) -> String {
    name.to_string_lossy().chars().map(|c| if c.is_control() { '\u{fffd}' } else { c }).collect()
}

trait At<T> {
    fn at(self, path: &Path) -> Result<T, Trouble>;
}
impl<T, E: Into<io::Error>> At<T> for Result<T, E> {
    fn at(self, path: &Path) -> Result<T, Trouble> {
        self.map_err(|e| {
            let e: io::Error = e.into();
            let text = e.to_string();
            System(path.into(), text.split(" (os error").next().unwrap_or(&text).into())
        })
    }
}

/// How we recognise something later. The time of the last change of content too, so an edited copy isn't thrown away by Undo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mark {
    disk: u64,
    file: u64,
    /// Not for folders we only moved: people may work in them.
    content: Option<(i64, i64, u64)>,
}
fn mark(path: &Path, content: bool) -> Result<Mark, Trouble> {
    let m = fs::symlink_metadata(path).at(path)?;
    Ok(Mark { disk: m.dev(), file: m.ino(), content: content.then(|| (m.mtime(), m.mtime_nsec(), if m.is_dir() { 0 } else { m.size() })) })
}
fn mark_of(path: &Path) -> Option<(u64, u64)> {
    fs::symlink_metadata(path).ok().map(|m| (m.dev(), m.ino()))
}
fn still(path: &Path, was: Mark) -> Result<(), Trouble> {
    if mark(path, was.content.is_some()) == Ok(was) { Ok(()) } else { Err(Changed(path.into())) }
}

/// Something that happened, with what is needed to take it back.
#[derive(Debug)]
pub enum Step {
    Moved { from: PathBuf, to: PathBuf, mark: Mark },
    Made { path: PathBuf, mark: Mark },
    Trashed { from: PathBuf, to: PathBuf, note: PathBuf, mark: Mark },
}

/// What a Finder's command did, also when it stopped half way: `trouble` tells why.
#[derive(Debug, Default)]
pub struct Done {
    pub steps: Vec<Step>,
    pub trouble: Option<Trouble>,
}
impl Done {
    fn of(result: Result<Step, Trouble>) -> Self {
        match result {
            Ok(s) => Self { steps: vec![s], trouble: None },
            Err(t) => Self { steps: vec![], trouble: Some(t) },
        }
    }
    /// Where things are now.
    pub fn places(&self) -> Vec<PathBuf> {
        self.steps.iter().filter_map(|s| match s {
            Step::Moved { to, .. } => Some(to.clone()),
            Step::Made { path, .. } => Some(path.clone()),
            Step::Trashed { .. } => None,
        }).collect()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Answer {
    Replace,
    KeepBoth,
    Skip,
    Stop,
}

/// Who watches a long command: asked when a name is taken, told how far it is.
pub trait Watch {
    /// The one that wants to come, the one that is there.
    fn taken(&mut self, new: &Path, old: &Path) -> Answer;
    /// So many bytes more; false stops it.
    fn went(&mut self, _bytes: u64) -> bool {
        true
    }
}

/// Where thrown away files go. Tests give a folder of their own and never see a disk.
#[derive(Clone, Debug)]
pub struct Bin {
    pub home: PathBuf,
    /// Also the Trash of other disks.
    pub disks: bool,
}

static COUNT: AtomicU32 = AtomicU32::new(0);

/// A hidden name that nobody has, beside where the thing will be.
fn aside(dir: &Path) -> PathBuf {
    loop {
        let p = dir.join(format!(".liquidnix-{}-{}.part", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed)));
        if fs::symlink_metadata(&p).is_err() {
            return p;
        }
    }
}

/// Renames only if nothing has the new name.
fn place(from: &Path, to: &Path) -> io::Result<()> {
    match sys::renameat_with(CWD, from, CWD, to, RenameFlags::NOREPLACE) {
        // Some network and FUSE disks can't promise it. Looking first leaves a moment in which another program could take the name.
        Err(Errno::INVAL | Errno::NOSYS | Errno::NOTSUP) => {
            if fs::symlink_metadata(to).is_ok() {
                return Err(io::ErrorKind::AlreadyExists.into());
            }
            fs::rename(from, to)
        }
        r => Ok(r?),
    }
}

/// name, " copy", ".txt": where a number or "copy" goes.
fn split(name: &OsStr, folder: bool) -> (Vec<u8>, Vec<u8>) {
    let b = name.as_bytes();
    let dot = b.iter().rposition(|c| *c == b'.').filter(|i| *i > 0 && !folder && !b[*i..].contains(&b' ') && *i + 1 < b.len());
    let at = dot.unwrap_or(b.len());
    (b[..at].to_vec(), b[at..].to_vec())
}

const LONGEST: usize = 255;
/// The parts together, the first shortened where a letter ends if the whole would be too long.
fn joined(stem: &[u8], end: &str, extension: &[u8]) -> OsString {
    let room = LONGEST.saturating_sub(end.len() + extension.len());
    let mut n = stem.len().min(room);
    while n > 0 && n < stem.len() && stem[n] & 0xc0 == 0x80 {
        n -= 1;
    }
    OsString::from_vec([&stem[..n], end.as_bytes(), extension].concat())
}

/// "name copy", "name copy 2" and so on; a copy of a copy counts on.
fn copy_names(name: &OsStr, folder: bool) -> impl Iterator<Item = OsString> {
    let (stem, extension) = split(name, folder);
    let mut base = stem;
    let mut first = 1u32;
    let digits = base.iter().rev().take_while(|c| c.is_ascii_digit()).count();
    let cut = base.len() - digits;
    if base.ends_with(b" copy") {
        base.truncate(base.len() - 5);
        first = 2;
    } else if digits > 0 && base[..cut].ends_with(b" copy ") && let Some(n) = std::str::from_utf8(&base[cut..]).ok().and_then(|n| n.parse::<u32>().ok()) {
        base.truncate(cut - 6);
        first = n.saturating_add(1);
    }
    (first..).map(move |n| joined(&base, &if n == 1 { " copy".into() } else { format!(" copy {n}") }, &extension))
}

/// Gives `from` the first free of the names.
fn place_named(from: &Path, dir: &Path, names: impl Iterator<Item = OsString>) -> Result<PathBuf, Trouble> {
    for name in names {
        let to = dir.join(name);
        match place(from, &to) {
            Ok(()) => return Ok(to),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            Err(e) => return Err(e).at(&to),
        }
    }
    unreachable!("names never end")
}

fn is_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
}

/// Whether `dir` is `item` or somewhere in it. A link to a folder holds nothing itself.
fn inside(dir: &Path, item: &Path) -> bool {
    is_dir(item) && match (dir.canonicalize(), item.canonicalize()) {
        (Ok(d), Ok(i)) => d.starts_with(i),
        _ => true,
    }
}

/// What was copied, to remove exactly that and nothing that came later.
type Copied = Vec<(PathBuf, bool, Mark)>;

fn attributes(from: &Path, to: &Path) {
    // As many as the other disk takes: not every kind of disk has them.
    let mut names = vec![0u8; 65536];
    let Ok(n) = sys::llistxattr(from, &mut names) else { return };
    let mut value = vec![0u8; 65536];
    for name in names[..n].split(|b| *b == 0).filter(|n| !n.is_empty()) {
        let name = OsStr::from_bytes(name);
        if let Ok(len) = sys::lgetxattr(from, name, &mut value) {
            let _ = sys::lsetxattr(to, name, &value[..len], XattrFlags::empty());
        }
    }
}

fn copy_file(from: &Path, to: &Path, meta: &Metadata, sync: bool, watch: &mut dyn Watch) -> Result<(), Trouble> {
    // Between looking and opening it could have become something that never ends.
    let mut source = OpenOptions::new().read(true).custom_flags((sys::OFlags::NOFOLLOW | sys::OFlags::NONBLOCK).bits() as i32).open(from).at(from)?;
    if !source.metadata().at(from)?.is_file() {
        return Err(Special(from.into()));
    }
    let mut target = OpenOptions::new().write(true).create_new(true).mode(0o600).open(to).at(to)?;
    // Shared blocks take no time and no room, where the disk can do it.
    if sys::ioctl_ficlone(&target, &source).is_ok() {
        if !watch.went(meta.size()) {
            return Err(Stopped);
        }
    } else {
        loop {
            let n = io::copy(&mut Read::by_ref(&mut source).take(8 << 20), &mut target).at(from)?;
            if !watch.went(n) {
                return Err(Stopped);
            }
            if n == 0 {
                break;
            }
        }
    }
    target.flush().at(to)?;
    attributes(from, to);
    finish(&target, to, meta)?;
    if sync {
        target.sync_all().at(to)?;
    }
    Ok(())
}

/// Rights and times, last because writing changes them.
fn finish(target: &File, to: &Path, meta: &Metadata) -> Result<(), Trouble> {
    // Never the right to become somebody else. Disks without rights refuse, which is no reason to stop.
    let _ = target.set_permissions(fs::Permissions::from_mode(meta.mode() & 0o777));
    let mut times = FileTimes::new();
    if let (Ok(m), Ok(a)) = (meta.modified(), meta.accessed()) {
        times = times.set_modified(m).set_accessed(a);
    }
    let _ = target.set_times(times);
    let _ = to;
    Ok(())
}

fn copy_tree(from: &Path, to: &Path, sync: bool, copied: &mut Copied, watch: &mut dyn Watch) -> Result<(), Trouble> {
    let meta = fs::symlink_metadata(from).at(from)?;
    let was = mark(from, !meta.is_dir())?;
    if meta.is_symlink() {
        symlink(fs::read_link(from).at(from)?, to).at(to)?;
        attributes(from, to);
        if let (Ok(m), Ok(a)) = (meta.modified(), meta.accessed()) {
            let spec = |t: SystemTime| sys::Timespec { tv_sec: clock::seconds(t), tv_nsec: 0 };
            let _ = sys::utimensat(CWD, to, &sys::Timestamps { last_access: spec(a), last_modification: spec(m) }, AtFlags::SYMLINK_NOFOLLOW);
        }
    } else if meta.is_dir() {
        fs::DirBuilder::new().mode(0o700).create(to).at(to)?;
        for e in fs::read_dir(from).at(from)? {
            let e = e.at(from)?;
            copy_tree(&e.path(), &to.join(e.file_name()), sync, copied, watch)?;
        }
        attributes(from, to);
        let folder = File::open(to).at(to)?;
        finish(&folder, to, &meta)?;
        if sync {
            folder.sync_all().at(to)?;
        }
    } else if meta.is_file() {
        copy_file(from, to, &meta, sync, watch)?;
    } else {
        return Err(Special(from.into()));
    }
    still(from, was)?;
    copied.push((from.into(), meta.is_dir(), was));
    Ok(())
}

/// Removes something that this program made and nobody has seen: a copy that wasn't finished.
fn discard(path: &Path) {
    let _ = if is_dir(path) { crate::trash::remove(path) } else { fs::remove_file(path) };
}

/// A complete copy under a hidden name in `dir`.
fn copy_aside(from: &Path, dir: &Path, sync: bool, watch: &mut dyn Watch) -> Result<(PathBuf, Copied), Trouble> {
    let (part, mut copied) = (aside(dir), vec![]);
    match copy_tree(from, &part, sync, &mut copied, watch) {
        Ok(()) => Ok((part, copied)),
        Err(t) => {
            discard(&part);
            Err(t)
        }
    }
}

/// The originals after a move to another disk. What changed or came since stays.
fn remove_copied(item: &Path, copied: Copied) -> Result<(), Trouble> {
    for (path, folder, was) in copied {
        still(&path, was).map_err(|_| Remains(item.into(), "it changed meanwhile".into()))?;
        let gone = if folder { fs::remove_dir(&path) } else { fs::remove_file(&path) };
        gone.map_err(|e| Remains(item.into(), e.to_string()))?;
    }
    Ok(())
}

/// One item to exactly this place. `watch` is asked nothing here.
fn move_to(from: &Path, to: &Path, watch: &mut dyn Watch) -> Result<Step, (Option<Step>, Trouble)> {
    match place(from, to) {
        Ok(()) => return Ok(Step::Moved { from: from.into(), to: to.into(), mark: mark(to, false).map_err(|t| (None, t))? }),
        Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => return Err((None, Taken(to.file_name().unwrap_or_default().into()))),
        Err(e) => return Err((None, Err::<(), _>(e).at(from).unwrap_err())),
    }
    let dir = to.parent().unwrap_or(Path::new("/"));
    let (part, copied) = copy_aside(from, dir, true, watch).map_err(|t| (None, t))?;
    if let Err(e) = place(&part, to) {
        discard(&part);
        return Err((None, Err::<(), _>(e).at(to).unwrap_err()));
    }
    let _ = File::open(dir).and_then(|d| d.sync_all());
    let made = mark(to, false).map_err(|t| (None, t))?;
    match remove_copied(from, copied) {
        Ok(()) => Ok(Step::Moved { from: from.into(), to: to.into(), mark: made }),
        // Both exist now: taking it back means throwing the copy away.
        Err(t) => Err((mark(to, true).ok().map(|mark| Step::Made { path: to.into(), mark }), t)),
    }
}

impl Bin {
    /// The Trash for something, and the folder its notes count from: the home folder's on the same disk, otherwise the disk's own.
    fn of(&self, item: &Path) -> Result<(PathBuf, Option<PathBuf>), Trouble> {
        let parent = item.parent().ok_or_else(|| NoTrash(item.into()))?;
        let disk = fs::symlink_metadata(item).at(item)?.dev();
        let make = |dir: &Path| {
            for d in [dir.to_path_buf(), dir.join("files"), dir.join("info")] {
                match fs::DirBuilder::new().mode(0o700).recursive(d == self.home).create(&d) {
                    Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e).at(&d),
                    _ => {}
                }
            }
            Ok(())
        };
        make(&self.home)?;
        if fs::metadata(&self.home).at(&self.home)?.dev() == disk {
            return Ok((self.home.clone(), None));
        }
        if !self.disks {
            return Err(NoTrash(item.into()));
        }
        let mut top = parent.canonicalize().at(parent)?;
        if fs::metadata(&top).at(&top)?.dev() != disk {
            return Err(NoTrash(item.into())); // the disk itself
        }
        while let Some(up) = top.parent() && fs::metadata(up).is_ok_and(|m| m.dev() == disk) {
            top = up.into();
        }
        // Where it would not be shown it must not go: servers, and parts of a disk that are not mounted themselves
        if !crate::trash::disks().contains(&top) {
            return Err(NoTrash(item.into()));
        }
        let user = crate::trash::uid();
        let ours = |p: &Path| fs::symlink_metadata(p).is_ok_and(|m| m.is_dir() && m.uid() == user);
        // An administrator's shared folder only counts if it is safe: a real one where nobody removes what others put there.
        let shared = top.join(".Trash");
        if fs::symlink_metadata(&shared).is_ok_and(|m| m.is_dir() && m.mode() & 0o1000 != 0) {
            let dir = shared.join(user.to_string());
            if make(&dir).is_ok() && ours(&dir) {
                return Ok((dir, Some(top)));
            }
        }
        let dir = top.join(format!(".Trash-{user}"));
        if make(&dir).is_ok() && ours(&dir) { Ok((dir, Some(top))) } else { Err(NoTrash(item.into())) }
    }

    fn put(&self, item: &Path) -> Result<Step, Trouble> {
        let name = item.file_name().ok_or_else(|| BadName(item.into()))?;
        let full = item.parent().unwrap_or(Path::new("/")).canonicalize().at(item)?.join(name);
        let (dir, top) = self.of(&full)?;
        if dir.canonicalize().is_ok_and(|d| d.starts_with(&full) || full.starts_with(d.join("files")) || full.starts_with(d.join("info"))) {
            return Err(NoTrash(item.into()));
        }
        let was = mark(&full, false)?;
        let (stem, extension) = split(name, is_dir(&full));
        let place_in_note = top.as_ref().and_then(|t| full.strip_prefix(t).ok()).unwrap_or(&full);
        let text = format!("[Trash Info]\nPath={}\nDeletionDate={}\n", encoded(place_in_note), clock::format(&clock::local(clock::seconds(SystemTime::now())), "%Y-%m-%dT%H:%M:%S"));
        for n in 1u32.. {
            // Room for ".trashinfo"
            let short = &stem[..stem.len().min(LONGEST - 10 - 11 - extension.len().min(100))];
            let try_name = if n == 1 { joined(short, "", &extension) } else { joined(short, &format!(" {n}"), &extension) };
            let mut note_name = try_name.clone();
            note_name.push(".trashinfo");
            let (to, note) = (dir.join("files").join(&try_name), dir.join("info").join(note_name));
            // The note first: having made it is having the name.
            let mut file = match OpenOptions::new().write(true).create_new(true).mode(0o600).open(&note) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                r => r.at(&note)?,
            };
            let moved = file.write_all(text.as_bytes()).and_then(|()| file.sync_all()).and_then(|()| place(&full, &to));
            match moved {
                Ok(()) => return Ok(Step::Trashed { from: full, to, note, mark: was }),
                Err(e) => {
                    let _ = fs::remove_file(&note);
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e).at(item);
                    }
                }
            }
        }
        unreachable!("numbers never end")
    }

    /// From the Trash to where they were.
    pub fn put_back(&self, items: &[PathBuf]) -> Done {
        let mut done = Done::default();
        for i in items {
            let r = self.note_of(i).and_then(|(from, note)| back(&Step::Trashed { from, to: i.clone(), note, mark: mark(i, false)? }));
            match r {
                Ok(s) => done.steps.push(s),
                Err(t) => {
                    done.trouble = Some(t);
                    break;
                }
            }
        }
        done
    }
    /// Where something in a Trash was, and the note that says so. A note on a disk may only name a place on that disk: a stick from somebody else must
    /// not be able to put a file into the home folder.
    fn note_of(&self, item: &Path) -> Result<(PathBuf, PathBuf), Trouble> {
        let unknown = || System(item.into(), "where it was is not known".into());
        let trash = item.parent().filter(|p| p.file_name().is_some_and(|n| n == "files")).and_then(Path::parent).ok_or_else(unknown)?;
        let disk = if trash == self.home { None } else { Some(crate::trash::disk_of(trash).filter(|_| self.disks).ok_or_else(unknown)?) };
        let name = item.file_name().ok_or_else(unknown)?;
        let mut note = name.to_os_string();
        note.push(".trashinfo");
        let note = trash.join("info").join(note);
        let text = fs::read(&note).map_err(|_| unknown())?;
        let line = text.split(|b| *b == b'\n').find_map(|l| l.strip_prefix(b"Path=")).ok_or_else(unknown)?;
        let from = decoded(line).filter(|p| p.is_absolute() == disk.is_none() && p.components().all(|c| matches!(c, Component::RootDir | Component::Normal(_)))).ok_or_else(unknown)?;
        let from = match disk {
            Some(d) => {
                let from = d.join(from);
                // Nor by a link on the way
                let real = from.parent().ok_or_else(unknown)?.canonicalize().at(&from)?;
                if !real.starts_with(d.canonicalize().at(d)?) {
                    return Err(unknown());
                }
                from
            }
            None => from,
        };
        Ok((from, note))
    }
    pub fn trash(&self, items: &[PathBuf]) -> Done {
        let mut done = Done::default();
        for i in items {
            match self.put(i) {
                Ok(s) => done.steps.push(s),
                Err(t) => {
                    done.trouble = Some(t);
                    break;
                }
            }
        }
        done
    }

    /// Copies or moves the items into a folder. In the folder they are already in, copies get names like "name copy" and a move does nothing.
    pub fn bring(&self, items: &[PathBuf], dir: &Path, moving: bool, watch: &mut dyn Watch) -> Done {
        let mut done = Done::default();
        for item in items {
            if let Err(t) = self.bring_one(item, dir, moving, watch, &mut done.steps) {
                done.trouble = Some(t);
                break;
            }
        }
        done
    }

    fn bring_one(&self, item: &Path, dir: &Path, moving: bool, watch: &mut dyn Watch, steps: &mut Vec<Step>) -> Result<(), Trouble> {
        let name = item.file_name().ok_or_else(|| BadName(item.into()))?;
        if inside(dir, item) {
            return Err(IntoItself(item.into()));
        }
        let to = dir.join(name);
        let home = item.parent().and_then(|p| p.canonicalize().ok()).is_some_and(|p| dir.canonicalize().is_ok_and(|d| d == p));
        if home && moving {
            return Ok(());
        }
        let folder = is_dir(item);
        let mut answer = if home { Some(Answer::KeepBoth) } else { None };
        let mut part: Option<(PathBuf, Copied)> = None;
        let result = loop {
            // Asked before the long work when that is known, and again if the name was taken meanwhile.
            if answer.is_none() && fs::symlink_metadata(&to).is_ok() {
                answer = Some(watch.taken(item, &to));
            }
            match answer {
                Some(Answer::Skip) => break Ok(()),
                Some(Answer::Stop) => break Err(Stopped),
                Some(Answer::Replace) if inside(item.parent().unwrap_or(item), &to) => break Err(HoldsIt(to.clone())),
                _ => {}
            }
            if !moving && part.is_none() {
                match copy_aside(item, dir, false, watch) {
                    Ok(p) => part = Some(p),
                    Err(t) => break Err(t),
                }
            }
            if answer == Some(Answer::Replace) && fs::symlink_metadata(&to).is_ok() {
                match self.put(&to) {
                    Ok(s) => steps.push(s),
                    Err(t) => break Err(t),
                }
            }
            if moving {
                let names: Box<dyn Iterator<Item = OsString>> = if answer == Some(Answer::KeepBoth) { Box::new(copy_names(name, folder)) } else { Box::new(std::iter::once(name.into())) };
                let mut last = Err(Taken(name.into()));
                for n in names {
                    let target = dir.join(&n);
                    if answer == Some(Answer::KeepBoth) && fs::symlink_metadata(&target).is_ok() {
                        continue;
                    }
                    last = move_to(item, &target, watch).map(|s| steps.push(s)).map_err(|(s, t)| {
                        steps.extend(s);
                        t
                    });
                    if !matches!(last, Err(Taken(_))) {
                        break;
                    }
                }
                if matches!(last, Err(Taken(_))) {
                    answer = None;
                    continue;
                }
                break last;
            }
            let from = part.as_ref().map(|p| p.0.clone()).unwrap_or_default();
            let placed = if answer == Some(Answer::KeepBoth) {
                place_named(&from, dir, copy_names(name, folder))
            } else {
                match place(&from, &to) {
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                        answer = None;
                        continue;
                    }
                    r => r.map(|()| to.clone()).at(&to),
                }
            };
            break match placed {
                Ok(path) => {
                    part = None;
                    mark(&path, true).map(|mark| steps.push(Step::Made { path, mark }))
                }
                Err(t) => Err(t),
            };
        };
        if let Some((p, _)) = part {
            discard(&p);
        }
        // Something was to be replaced, but nothing came: it goes back.
        if result.is_err() && let Some(Step::Trashed { from, .. }) = steps.last() && *from == full_name(&to) && let Some(s) = steps.pop() && let Err(e) = back(&s) {
            steps.push(s);
            return Err(e);
        }
        result
    }

    /// Takes everything back, last first. The result can be taken back too, which is Redo.
    pub fn undo(&self, done: Done, watch: &mut dyn Watch) -> Done {
        let mut now = Done::default();
        for step in done.steps.into_iter().rev() {
            let r = match &step {
                Step::Moved { from, to, mark } => still(to, *mark).and_then(|()| move_to(to, from, watch).map_err(|(s, t)| {
                    now.steps.extend(s);
                    t
                })),
                Step::Made { path, mark } => {
                    // A folder that is empty again, such as that of New Folder with Selection, has lost nothing
                    let empty = || mark_of(path) == Some((mark.disk, mark.file)) && fs::read_dir(path).is_ok_and(|mut d| d.next().is_none());
                    still(path, *mark).or_else(|t| if empty() { Ok(()) } else { Err(t) }).and_then(|()| self.put(path))
                }
                Step::Trashed { .. } => back(&step),
            };
            match r {
                Ok(s) => now.steps.push(s),
                Err(t) => {
                    now.trouble = Some(t);
                    break;
                }
            }
        }
        now
    }
}

fn full_name(p: &Path) -> PathBuf {
    match (p.parent().and_then(|d| d.canonicalize().ok()), p.file_name()) {
        (Some(d), Some(n)) => d.join(n),
        _ => p.into(),
    }
}

/// Out of the Trash to where it was.
fn back(step: &Step) -> Result<Step, Trouble> {
    let Step::Trashed { from, to, note, mark: was } = step else { unreachable!("only for what is in the Trash") };
    still(to, *was)?;
    place(to, from).map_err(|e| if e.kind() == io::ErrorKind::AlreadyExists { Taken(from.file_name().unwrap_or_default().into()) } else { Err::<(), _>(e).at(from).unwrap_err() })?;
    let _ = fs::remove_file(note);
    Ok(Step::Made { path: from.clone(), mark: mark(from, true)? })
}

/// As the Trash's notes have it: everything but letters, digits and a few signs as %XX.
fn encoded(path: &Path) -> String {
    path.as_os_str().as_bytes().iter().map(|b| match b {
        b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'/' | b'-' | b'_' | b'.' | b'~' => (*b as char).to_string(),
        _ => format!("%{b:02X}"),
    }).collect()
}

/// The other way round.
pub fn decoded(text: &[u8]) -> Option<PathBuf> {
    let (mut out, mut bytes) = (vec![], text.iter().copied());
    while let Some(b) = bytes.next() {
        out.push(if b == b'%' {
            let digits = [bytes.next()?, bytes.next()?];
            u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
        } else {
            b
        });
    }
    (!out.contains(&0)).then(|| OsString::from_vec(out).into())
}

pub fn new_folder(dir: &Path) -> Done {
    let mut n = 1;
    Done::of(loop {
        let path = dir.join(if n == 1 { "untitled folder".into() } else { format!("untitled folder {n}") });
        match fs::create_dir(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => n += 1,
            r => break r.at(&path).and_then(|()| Ok(Step::Made { mark: mark(&path, true)?, path })),
        }
    })
}

pub fn rename(item: &Path, name: &OsStr) -> Done {
    let ok = !name.is_empty() && name.len() <= LONGEST && !name.as_bytes().contains(&b'/') && !name.as_bytes().contains(&0)
        && matches!(Path::new(name).components().next(), Some(Component::Normal(_)));
    if !ok {
        return Done { trouble: Some(BadName(name.into())), ..Done::default() };
    }
    let to = item.with_file_name(name);
    if to.as_os_str() == item.as_os_str() {
        return Done::default();
    }
    let result = match place(item, &to) {
        // "a" to "A" on a disk where both are the same name
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists && name.to_ascii_lowercase() == item.file_name().unwrap_or_default().to_ascii_lowercase()
            && mark(item, false).ok() == mark(&to, false).ok() => fs::rename(item, &to).at(item),
        Err(e) if e.kind() == io::ErrorKind::AlreadyExists => Err(Taken(name.into())),
        r => r.at(item),
    };
    Done::of(result.and_then(|()| Ok(Step::Moved { from: item.into(), mark: mark(&to, false)?, to })))
}

/// How many bytes there are to copy, for the progress.
pub fn weigh(items: &[PathBuf]) -> u64 {
    items.iter().map(|p| match fs::symlink_metadata(p) {
        Ok(m) if m.is_dir() => weigh(&fs::read_dir(p).into_iter().flatten().flatten().map(|e| e.path()).collect::<Vec<_>>()),
        Ok(m) if m.is_file() => m.size(),
        _ => 0,
    }).sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder on each of two disks, removed at the end. The Trash is in the first.
    struct Room {
        a: PathBuf,
        b: PathBuf,
        bin: Bin,
    }
    impl Room {
        fn new() -> Self {
            let name = format!("liquidnix-files-{}-{}", std::process::id(), COUNT.fetch_add(1, Ordering::Relaxed));
            let (a, b) = (std::env::temp_dir().join(&name), Path::new("/dev/shm").join(&name));
            fs::create_dir_all(&a).unwrap();
            fs::create_dir_all(&b).unwrap();
            assert_ne!(fs::metadata(&a).unwrap().dev(), fs::metadata(&b).unwrap().dev(), "needs two disks");
            Self { bin: Bin { home: a.join("Trash"), disks: false }, a, b }
        }
        fn file(&self, name: &str, text: &str) -> PathBuf {
            let p = self.a.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, text).unwrap();
            p
        }
    }
    impl Drop for Room {
        fn drop(&mut self) {
            let _ = crate::trash::remove(&self.a);
            let _ = crate::trash::remove(&self.b);
        }
    }
    struct Says(Answer, u32, u64);
    impl Watch for Says {
        fn taken(&mut self, _: &Path, _: &Path) -> Answer {
            self.1 += 1;
            self.0
        }
        fn went(&mut self, bytes: u64) -> bool {
            self.2 = self.2.saturating_sub(bytes.max(1));
            self.2 > 0
        }
    }
    fn says(a: Answer) -> Says {
        Says(a, 0, u64::MAX)
    }
    fn names(dir: &Path) -> Vec<String> {
        let mut v: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
        v.sort();
        v
    }
    fn text(p: impl AsRef<Path>) -> String {
        fs::read_to_string(p).unwrap()
    }
    fn fine(d: Done) -> Done {
        assert_eq!(d.trouble, None);
        d
    }

    #[test]
    fn names_of_copies() {
        let first = |n: &str, folder| copy_names(OsStr::new(n), folder).take(2).map(|n| n.into_string().unwrap()).collect::<Vec<_>>();
        assert_eq!(first("notes.txt", false), ["notes copy.txt", "notes copy 2.txt"]);
        assert_eq!(first("notes copy.txt", false), ["notes copy 2.txt", "notes copy 3.txt"]);
        assert_eq!(first("notes copy 9.txt", false), ["notes copy 10.txt", "notes copy 11.txt"]);
        assert_eq!(first(".profile", false)[0], ".profile copy");
        assert_eq!(first("v1.2", true)[0], "v1.2 copy");
        assert_eq!(first("Mr. Smith", false)[0], "Mr. Smith copy");
        let long = "é".repeat(127) + ".txt";
        let n = copy_names(OsStr::new(&long), false).next().unwrap();
        assert!(n.len() <= 255 && n.to_str().is_some_and(|n| n.ends_with("é copy.txt")));
        // Not text at all
        assert_eq!(copy_names(OsStr::from_bytes(b"\xff\xfe.x"), false).next().unwrap().as_bytes(), b"\xff\xfe copy.x");
    }

    #[test]
    fn copies_everything_about_a_folder() {
        let r = Room::new();
        r.file("src/deep/file", "hello");
        fs::write(r.a.join("src").join(OsStr::from_bytes(b"bad\xff\n")), "x").unwrap();
        symlink("/nowhere", r.a.join("src/link")).unwrap();
        fs::set_permissions(r.a.join("src/deep/file"), fs::Permissions::from_mode(0o4750)).unwrap();
        File::open(r.a.join("src/deep/file")).unwrap().set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_000_000)).unwrap();
        fs::set_permissions(r.a.join("src/deep"), fs::Permissions::from_mode(0o500)).unwrap();
        for dir in [&r.a.join("to"), &r.b] {
            fs::create_dir_all(dir).unwrap();
            fine(r.bin.bring(&[r.a.join("src")], dir, false, &mut says(Answer::Stop)));
            let m = fs::metadata(dir.join("src/deep/file")).unwrap();
            assert_eq!((m.mode() & 0o7777, m.mtime(), text(dir.join("src/deep/file"))), (0o750, 1_000_000, "hello".into()));
            assert_eq!(fs::metadata(dir.join("src/deep")).unwrap().mode() & 0o777, 0o500);
            assert_eq!(fs::read_link(dir.join("src/link")).unwrap(), Path::new("/nowhere"));
            assert!(dir.join("src").join(OsStr::from_bytes(b"bad\xff\n")).exists());
            assert_eq!(names(dir), ["src"], "nothing hidden is left");
        }
        assert_eq!(text(r.a.join("src/deep/file")), "hello");
    }

    #[test]
    fn a_taken_name_is_never_lost() {
        for moving in [false, true] {
            for other_disk in [false, true] {
                let r = Room::new();
                let to = if other_disk { r.b.clone() } else { r.a.join("to") };
                fs::create_dir_all(&to).unwrap();
                let new = r.file("x.txt", "new");
                fs::write(to.join("x.txt"), "old").unwrap();
                for a in [Answer::Skip, Answer::Stop] {
                    let d = r.bin.bring(std::slice::from_ref(&new), &to, moving, &mut says(a));
                    assert_eq!((d.steps.len(), d.trouble), (0, (a == Answer::Stop).then_some(Stopped)));
                    assert_eq!((text(&new), text(to.join("x.txt")), names(&to).len()), ("new".into(), "old".into(), 1));
                }
                let d = fine(r.bin.bring(std::slice::from_ref(&new), &to, moving, &mut says(Answer::KeepBoth)));
                assert_eq!((text(to.join("x.txt")), text(to.join("x copy.txt")), new.exists()), ("old".into(), "new".into(), !moving));
                let d = r.bin.undo(d, &mut says(Answer::Stop));
                if other_disk && !moving {
                    // Taking a copy back needs a Trash there: rather two than none.
                    assert_eq!(d.trouble, Some(NoTrash(to.join("x copy.txt"))));
                    fs::remove_file(to.join("x copy.txt")).unwrap();
                } else {
                    fine(d);
                }
                assert_eq!((text(&new), names(&to)), ("new".into(), vec!["x.txt".to_string()]));
                let d = r.bin.bring(std::slice::from_ref(&new), &to, moving, &mut says(Answer::Replace));
                if other_disk {
                    // This Trash can't take from there, so nothing may happen.
                    assert!(matches!(d.trouble, Some(NoTrash(_))));
                    assert_eq!((text(&new), text(to.join("x.txt")), names(&to).len()), ("new".into(), "old".into(), 1));
                    continue;
                }
                assert_eq!((d.steps.len(), text(to.join("x.txt")), new.exists()), (2, "new".into(), !moving));
                fine(r.bin.undo(d, &mut says(Answer::Stop)));
                assert_eq!((text(&new), text(to.join("x.txt"))), ("new".into(), "old".into()));
            }
        }
    }

    #[test]
    fn stopping_leaves_everything_as_it_was() {
        for moving in [false, true] {
            let r = Room::new();
            r.file("big/one", &"1".repeat(3000));
            r.file("big/two", &"2".repeat(3000));
            let d = r.bin.bring(&[r.a.join("big")], &r.b, moving, &mut Says(Answer::Stop, 0, 4000));
            assert_eq!((d.steps.len(), d.trouble), (0, Some(Stopped)));
            assert_eq!((names(&r.b).len(), text(r.a.join("big/one")).len(), text(r.a.join("big/two")).len()), (0, 3000, 3000));
        }
    }

    #[test]
    fn moving_to_another_disk_removes_only_what_was_copied() {
        let r = Room::new();
        r.file("f/one", "1");
        let d = fine(r.bin.bring(&[r.a.join("f")], &r.b, true, &mut says(Answer::Stop)));
        assert!(!r.a.join("f").exists() && text(r.b.join("f/one")) == "1");
        let d = fine(r.bin.undo(d, &mut says(Answer::Stop)));
        assert!(!r.b.join("f").exists() && text(r.a.join("f/one")) == "1");
        fine(r.bin.undo(d, &mut says(Answer::Stop))); // Redo
        assert!(!r.a.join("f").exists() && text(r.b.join("f/one")) == "1");

        // A file that comes while it copies
        struct Late(PathBuf);
        impl Watch for Late {
            fn taken(&mut self, _: &Path, _: &Path) -> Answer {
                Answer::Stop
            }
            fn went(&mut self, _: u64) -> bool {
                fs::write(self.0.join("late"), "late").is_ok()
            }
        }
        r.file("g/one", "1");
        fs::create_dir(r.a.join("g/sub")).unwrap();
        r.file("g/sub/two", "2");
        let d = r.bin.bring(&[r.a.join("g")], &r.b, true, &mut Late(r.a.join("g/sub")));
        assert!(matches!(d.trouble, Some(Remains(..))) || r.b.join("g/sub/late").exists());
        assert!(r.a.join("g/sub/late").exists() || text(r.b.join("g/sub/late")) == "late");
        assert_eq!(text(r.b.join("g/one")), "1");
    }

    #[test]
    fn a_folder_never_goes_into_itself() {
        let r = Room::new();
        r.file("f/in/x", "x");
        symlink(r.a.join("f/in"), r.a.join("way")).unwrap();
        for moving in [false, true] {
            for to in ["f", "f/in", "way"] {
                assert_eq!(r.bin.bring(&[r.a.join("f")], &r.a.join(to), moving, &mut says(Answer::Replace)).trouble, Some(IntoItself(r.a.join("f"))));
            }
        }
        // …nor is a folder replaced by what it holds
        r.file("f/in/f", "inner");
        let d = r.bin.bring(&[r.a.join("f/in/f")], &r.a, true, &mut says(Answer::Replace));
        assert_eq!(d.trouble, Some(HoldsIt(r.a.join("f"))));
        assert_eq!(text(r.a.join("f/in/f")), "inner");
        // A link to a folder is only a link
        fine(r.bin.bring(&[r.a.join("way")], &r.a.join("f/in"), true, &mut says(Answer::Stop)));
    }

    #[test]
    fn trash_and_back() {
        let r = Room::new();
        let one = r.file("d/ü 1%.txt", "one");
        let d = fine(r.bin.trash(std::slice::from_ref(&one)));
        let two = r.file("d/ü 1%.txt", "two");
        let e = fine(r.bin.trash(std::slice::from_ref(&two)));
        assert_eq!(names(&r.bin.home.join("files")), ["ü 1% 2.txt", "ü 1%.txt"]);
        let note = text(r.bin.home.join("info/ü 1%.txt.trashinfo"));
        assert!(note.starts_with("[Trash Info]\nPath=/") && note.contains("/d/%C3%BC%201%25.txt\nDeletionDate=20"), "{note}");
        let redo = fine(r.bin.undo(e, &mut says(Answer::Stop)));
        assert_eq!(text(&one), "two");
        let d = r.bin.undo(d, &mut says(Answer::Stop));
        assert_eq!((d.trouble, text(&one)), (Some(Taken("ü 1%.txt".into())), "two".into()));
        fine(r.bin.undo(redo, &mut says(Answer::Stop)));
        assert!(!one.exists());
        assert_eq!(names(&r.bin.home.join("files")).len(), 2);
        // The Trash itself, and what is on a disk without one
        assert!(r.bin.trash(std::slice::from_ref(&r.a)).trouble.is_some());
        assert!(r.bin.trash(&[r.bin.home.join("files/ü 1%.txt")]).trouble.is_some());
        fs::write(r.b.join("x"), "x").unwrap();
        assert_eq!(r.bin.trash(&[r.b.join("x")]).trouble, Some(NoTrash(r.b.join("x"))));
    }

    #[test]
    fn new_and_renamed() {
        let r = Room::new();
        let d = fine(new_folder(&r.a));
        fine(new_folder(&r.a));
        assert_eq!(names(&r.a), ["untitled folder", "untitled folder 2"]);
        fs::write(r.a.join("untitled folder/x"), "x").unwrap();
        assert!(matches!(r.bin.undo(d, &mut says(Answer::Stop)).trouble, Some(Changed(_))), "a folder with something in it stays");
        let f = r.file("a.txt", "a");
        r.file("b.txt", "b");
        assert_eq!(rename(&f, OsStr::new("b.txt")).trouble, Some(Taken("b.txt".into())));
        for bad in ["", ".", "..", "a/b", "/x"] {
            assert_eq!(rename(&f, OsStr::new(bad)).trouble, Some(BadName(bad.into())), "{bad}");
        }
        let d = fine(rename(&f, OsStr::new("A.txt")));
        assert_eq!(text(r.a.join("A.txt")), "a");
        fine(r.bin.undo(d, &mut says(Answer::Stop)));
        assert_eq!((text(&f), text(r.a.join("b.txt"))), ("a".into(), "b".into()));
        assert!(fine(rename(&f, OsStr::new("a.txt"))).steps.is_empty());
    }

    #[test]
    fn undo_leaves_what_was_edited_and_never_waits_for_a_pipe() {
        let r = Room::new();
        let f = r.file("a.txt", "a");
        let d = fine(r.bin.bring(std::slice::from_ref(&f), &r.a, false, &mut says(Answer::Stop)));
        fs::write(r.a.join("a copy.txt"), "work of an hour").unwrap();
        assert!(matches!(r.bin.undo(d, &mut says(Answer::Stop)).trouble, Some(Changed(_))));
        assert_eq!(text(r.a.join("a copy.txt")), "work of an hour");
        assert!(fine(r.bin.bring(std::slice::from_ref(&f), &r.a, true, &mut says(Answer::Replace))).steps.is_empty(), "moving to where it is");
        let pipe = r.a.join("pipe");
        sys::mknodat(CWD, &pipe, sys::FileType::Fifo, sys::Mode::RWXU, 0).unwrap();
        assert_eq!(r.bin.bring(std::slice::from_ref(&pipe), &r.b, false, &mut says(Answer::Stop)).trouble, Some(Special(pipe.clone())));
        assert!(names(&r.b).is_empty());
    }

    /// Needs a disk that is only ours: test/finder_files.sh gives it one that no other program sees.
    #[test]
    #[ignore]
    fn a_disk_has_its_own_trash() {
        let r = Room::new();
        let disk = PathBuf::from(std::env::var_os("OWN_DISK").unwrap());
        assert_eq!(names(&disk).len(), 0);
        let bin = Bin { disks: true, ..r.bin.clone() };
        fs::create_dir(disk.join("in")).unwrap();
        fs::write(disk.join("in/x y"), "x").unwrap();
        let d = fine(bin.trash(&[disk.join("in/x y")]));
        let own = disk.join(format!(".Trash-{}", crate::trash::uid()));
        assert_eq!((text(own.join("files/x y")), fs::metadata(&own).unwrap().mode() & 0o777), ("x".into(), 0o700));
        assert!(text(own.join("info/x y.trashinfo")).contains("\nPath=in/x%20y\n"), "counted from the disk");
        fine(bin.undo(d, &mut says(Answer::Stop)));
        assert_eq!(text(disk.join("in/x y")), "x");
        // The disk itself can't be thrown away
        assert_eq!(bin.trash(std::slice::from_ref(&disk)).trouble, Some(NoTrash(disk.clone())));
        // A shared folder counts only with its sticky bit
        fs::create_dir(disk.join(".Trash")).unwrap();
        fine(bin.trash(&[disk.join("in/x y")]));
        assert!(own.join("files/x y").exists());
        fs::set_permissions(disk.join(".Trash"), fs::Permissions::from_mode(0o1777)).unwrap();
        fs::write(disk.join("z"), "z").unwrap();
        fine(bin.trash(&[disk.join("z")]));
        assert!(disk.join(".Trash").join(crate::trash::uid().to_string()).join("files/z").exists());
        // A link in its place is somebody's trick
        crate::trash::remove(&own).unwrap();
        crate::trash::remove(&disk.join(".Trash")).unwrap();
        fs::create_dir(disk.join("trap")).unwrap();
        symlink(disk.join("trap"), &own).unwrap();
        fs::write(disk.join("z"), "z").unwrap();
        assert_eq!(bin.trash(&[disk.join("z")]).trouble, Some(NoTrash(disk.join("z"))));
        assert_eq!(text(disk.join("z")), "z");
        // A full disk leaves nothing half done
        fs::write(r.a.join("big"), vec![1u8; 3 << 20]).unwrap();
        let before = names(&disk);
        assert!(matches!(bin.bring(&[r.a.join("big")], &disk, true, &mut says(Answer::Stop)).trouble, Some(System(..))));
        assert_eq!((names(&disk), fs::metadata(r.a.join("big")).unwrap().len()), (before, 3 << 20));
    }
    #[test]
    fn put_back_where_it_was() {
        let r = Room::new();
        let f = r.file("some where/a %é.txt", "a");
        let there = fine(r.bin.trash(&[f.clone()]));
        let Step::Trashed { to, note, .. } = &there.steps[0] else { panic!() };
        let (to, note) = (to.clone(), note.clone());
        r.file("some where/a %é.txt", "new");
        assert_eq!(r.bin.put_back(&[to.clone()]).trouble, Some(Taken("a %é.txt".into())), "nothing is replaced");
        fs::remove_file(&f).unwrap();
        fine(r.bin.put_back(&[to.clone()]));
        assert_eq!((text(&f).as_str(), to.exists(), note.exists()), ("a", false, false));
        // Not known, or a note that leads elsewhere
        let odd = r.file("Trash/files/odd", "x");
        assert!(r.bin.put_back(&[odd.clone()]).trouble.is_some());
        r.file("Trash/info/odd.trashinfo", "[Trash Info]\nPath=/tmp/../odd\n");
        assert!(r.bin.put_back(&[odd.clone()]).trouble.is_some() && odd.exists());
    }
    #[test]
    fn put_back_on_its_own_disk_only() {
        let r = Room::new();
        let (disk, bin) = (r.a.join("stick"), Bin { home: r.bin.home.clone(), disks: true });
        let trash = format!("stick/.Trash-{}", crate::trash::uid());
        let try_it = |path: &str| {
            let item = r.file(&format!("{trash}/files/x"), "x");
            r.file(&format!("{trash}/info/x.trashinfo"), &format!("[Trash Info]\nPath={path}\n"));
            (bin.put_back(&[item.clone()]).trouble.is_none(), item.exists())
        };
        fs::create_dir_all(disk.join("in")).unwrap();
        fs::create_dir_all(r.a.join("home")).unwrap();
        std::os::unix::fs::symlink(r.a.join("home"), disk.join("link")).unwrap();
        assert_eq!(try_it("in/x%20y"), (true, false));
        assert!(disk.join("in/x y").exists());
        for bad in ["link/x", "../home/x", &r.a.join("home/x").to_string_lossy()] {
            assert_eq!(try_it(bad), (false, true), "{bad}");
        }
        assert_eq!(fs::read_dir(r.a.join("home")).unwrap().count(), 0);
    }
    #[test]
    fn a_new_folder_that_was_used_and_emptied_can_be_undone() {
        let r = Room::new();
        let mut done = fine(new_folder(&r.a));
        let new = done.places()[0].clone();
        let f = r.file("a.txt", "a");
        done.steps.extend(fine(r.bin.bring(&[f.clone()], &new, true, &mut says(Answer::Stop))).steps);
        fine(r.bin.undo(done, &mut says(Answer::Stop)));
        assert_eq!((f.exists(), new.exists()), (true, false));
        // With something else in it, it stays
        let done = fine(new_folder(&r.a));
        r.file("untitled folder/mine", "x");
        assert!(r.bin.undo(done, &mut says(Answer::Stop)).trouble.is_some() && r.a.join("untitled folder/mine").exists());
    }
}
