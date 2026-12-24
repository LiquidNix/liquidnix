//! What is in a folder, and how the Finder writes it: kinds, dates, sizes and the order of names.
use super::{clock, files::shown};
use rustix::{event::{PollFd, PollFlags, Timespec, poll}, fs::inotify::{self, CreateFlags, WatchFlags}};
use std::{
    cell::RefCell, cmp::Ordering, collections::HashMap, ffi::{CStr, CString, OsStr, OsString, c_char, c_int}, fs, io,
    os::unix::{ffi::OsStrExt, fs::MetadataExt}, path::{Path, PathBuf},
    sync::{Arc, LazyLock, Mutex, atomic::{AtomicBool, Ordering::Relaxed}}, time::Duration,
};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: OsString,
    pub shown: String,
    /// Also a link to one: it opens like one.
    pub folder: bool,
    pub link: bool,
    pub size: u64,
    pub modified: i64,
    pub mime: Arc<str>,
    /// Longest first.
    pub kinds: Arc<[String]>,
    pub order: Vec<u8>,
    /// In a list with open folders: how many of them it is in, and whether it is open itself.
    pub depth: usize,
    pub tags: Arc<[String]>,
    pub open: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sort {
    Name,
    Modified,
    Size,
    Kind,
}

unsafe extern "C" {
    fn setlocale(category: c_int, locale: *const c_char) -> *mut c_char;
    fn strxfrm(to: *mut c_char, from: *const c_char, most: usize) -> usize;
}
/// The user's language for letters and the order of names; everything else of the C library stays as it is. Call it before there are threads.
pub fn use_language() {
    const CTYPE: c_int = 0;
    const COLLATE: c_int = 3;
    for category in [CTYPE, COLLATE] {
        // SAFETY: called from main before any thread, with strings that end.
        unsafe {
            let now = setlocale(category, c"".as_ptr());
            if now.is_null() || [c"C", c"POSIX", c"C.UTF-8", c"C.utf8"].contains(&CStr::from_ptr(now)) {
                setlocale(category, c"en_US.UTF-8".as_ptr());
            }
        }
    }
}

/// The C library's key for a text in the user's language.
fn transformed(text: &str) -> Vec<u8> {
    let Ok(text) = CString::new(text.replace('\0', "")) else { return vec![] };
    // SAFETY: strxfrm writes at most what it is told, and says how much it needs.
    unsafe {
        let n = strxfrm(std::ptr::null_mut(), text.as_ptr(), 0);
        let mut key = vec![0u8; n + 1];
        strxfrm(key.as_mut_ptr().cast(), text.as_ptr(), key.len());
        key.truncate(n);
        key
    }
}

/// A key that sorts like the Mac's names, which ICU compares: spaces and signs first in this order, then numbers by their value, then letters as the
/// language has them. Accents and capitals only count when everything else is the same. The C library alone would pass over the signs.
fn order(name: &str) -> Vec<u8> {
    const SIGNS: &str = " _-,;:!?.'\"()[]{}@*/\\&#%`^+<=>|~$";
    thread_local!(static LETTERS: RefCell<HashMap<char, Vec<u8>>> = RefCell::default());
    let mut key = Vec::with_capacity(name.len() * 6);
    let mut rest = name.chars().peekable();
    while let Some(c) = rest.next() {
        if let Some(i) = SIGNS.find(c) {
            key.extend([1, i as u8 + 1]);
        } else if c.is_ascii_digit() {
            let mut number = String::from(c);
            while let Some(d) = rest.next_if(char::is_ascii_digit) {
                number.push(d);
            }
            // How long it is comes first, so 10 is after 9.
            let digits = number.trim_start_matches('0');
            key.extend([2, digits.len().min(255) as u8]);
            key.extend(digits.bytes());
        } else {
            key.push(3);
            // The first of the levels, which are divided by 1, is the letter without its accent.
            LETTERS.with_borrow_mut(|l| key.extend(l.entry(c).or_insert_with(|| {
                let k = transformed(c.encode_utf8(&mut [0; 4]));
                k.split(|b| *b == 1).next().unwrap_or(&k).to_vec()
            }).iter()));
        }
    }
    key.push(0);
    key.extend(transformed(name));
    key
}

pub fn sort(all: &mut [Entry], by: Sort, up: bool) {
    let name = |a: &Entry, b: &Entry| a.order.cmp(&b.order).then_with(|| a.name.cmp(&b.name));
    all.sort_unstable_by(|a, b| {
        let first = match by {
            Sort::Name => name(a, b),
            Sort::Modified => a.modified.cmp(&b.modified),
            // A folder has no size here, so it is before the smallest
            Sort::Size => (!a.folder, a.size).cmp(&(!b.folder, b.size)),
            Sort::Kind => a.kinds.first().cmp(&b.kinds.first()),
        };
        let first = if up { first } else { first.reverse() };
        if first == Ordering::Equal { name(a, b) } else { first }
    });
}

pub fn read(dir: &Path, hidden: bool) -> io::Result<Vec<Entry>> {
    let mut all = vec![];
    for e in fs::read_dir(dir)?.flatten() {
        let name = e.file_name();
        if !hidden && (name.as_bytes().starts_with(b".") || name.as_bytes().ends_with(b"~")) {
            continue;
        }
        all.extend(entry(&e.path()));
    }
    Ok(all)
}

/// What was thrown away, on every disk, also with a hidden name: Empty Trash deletes all of it, so all of it has to be seen. What is on another disk has
/// its whole path as its name, so joining it to any folder still gives where it is.
pub fn read_trash(home: &Path) -> io::Result<Vec<Entry>> {
    let mut all = read(home, true)?;
    for t in crate::trash::trashes().iter().skip(1).map(|t| t.join("files")) {
        all.extend(read(&t, true).into_iter().flatten().map(|e| Entry { name: t.join(&e.name).into(), ..e }));
    }
    Ok(all)
}

pub fn entry(path: &Path) -> Option<Entry> {
    let name = path.file_name()?.to_os_string();
    let own = fs::symlink_metadata(path).ok()?;
    let link = own.is_symlink();
    // A link to nothing is shown as itself.
    let meta = if link { fs::metadata(path).unwrap_or(own) } else { own };
    let folder = meta.is_dir();
    let mime = if folder { FOLDER.clone() } else { mime(&name, meta.mode() & 0o111 != 0 && meta.is_file()) };
    let kinds = if link && !folder && meta.is_symlink() { ALIAS.clone() } else { kinds(&mime) };
    let shown = shown(&name);
    Some(Entry { order: order(&shown), shown, folder, link, size: if folder { 0 } else { meta.size() }, modified: meta.mtime(), mime, kinds, name, tags: super::find::tags(path), depth: 0, open: false })
}

// ---- kinds ----

static FOLDER: LazyLock<Arc<str>> = LazyLock::new(|| "inode/directory".into());
static ALIAS: LazyLock<Arc<[String]>> = LazyLock::new(|| vec!["Alias".to_string()].into());

#[derive(Default)]
struct Names {
    /// The whole name, or what it ends with, dot included.
    whole: HashMap<String, Arc<str>>,
    ends: HashMap<String, (u32, Arc<str>)>,
    /// Those for which capitals matter: .C is another language than .c.
    exact: HashMap<String, Arc<str>>,
}
/// The kinds that this computer knows (shared-mime-info).
static NAMES: LazyLock<Names> = LazyLock::new(|| {
    let mut all = Names::default();
    for dir in data_dirs() {
        for line in fs::read_to_string(dir.join("mime/globs2")).unwrap_or_default().lines().filter(|l| !l.starts_with('#')) {
            let mut f = line.splitn(4, ':');
            let (Some(weight), Some(mime), Some(glob)) = (f.next().and_then(|w| w.parse().ok()), f.next(), f.next()) else { continue };
            match glob.strip_prefix('*') {
                Some(end) if f.next().is_some_and(|o| o.split(',').any(|o| o == "cs")) => _ = all.exact.entry(end.into()).or_insert(mime.into()),
                Some(end) if !end.contains(['*', '?', '[']) => {
                    let new = (weight, mime.into());
                    all.ends.entry(end.to_lowercase()).and_modify(|o| if weight > o.0 { *o = new.clone() }).or_insert(new);
                }
                None if !glob.contains(['*', '?', '[']) => _ = all.whole.entry(glob.to_lowercase()).or_insert(mime.into()),
                _ => {}
            }
        }
    }
    all
});
fn data_dirs() -> Vec<PathBuf> {
    let more = std::env::var("XDG_DATA_DIRS").ok().filter(|d| !d.is_empty()).unwrap_or("/usr/local/share:/usr/share".into());
    std::iter::once(crate::apps::data_home()).chain(std::env::split_paths(&more)).collect()
}

fn mime(name: &OsStr, runs: bool) -> Arc<str> {
    let given = name.to_string_lossy();
    if let Some(m) = given.rfind('.').and_then(|i| NAMES.exact.get(&given[i..])) {
        return m.clone();
    }
    let name = given.to_lowercase();
    if let Some(m) = NAMES.whole.get(&name) {
        return m.clone();
    }
    // The longest end that is known: .tar.gz before .gz
    for (i, _) in name.match_indices('.') {
        if let Some((_, m)) = NAMES.ends.get(&name[i..]) {
            return m.clone();
        }
    }
    if runs { "application/x-executable".into() } else { "application/octet-stream".into() }
}

/// The Finder's names for common kinds, longest first: the first that fits is shown.
const KINDS: [(&str, &[&str]); 32] = [
    ("inode/directory", &["Folder"]),
    ("application/octet-stream", &["Document", "Doc"]),
    ("application/x-executable", &["Unix Executable File"]),
    ("application/x-sharedlib", &["Unix Executable File"]),
    ("application/x-pie-executable", &["Unix Executable File"]),
    ("image/gif", &["Graphics Interchange Format (GIF)", "Graphics Interchange Format", "GIF Image", "GIF"]),
    ("image/jpeg", &["JPEG image", "JPEG"]),
    ("image/tiff", &["TIFF image", "TIFF"]),
    ("image/png", &["Portable Network Graphics image", "PNG image", "PNG"]),
    ("image/heif", &["High Efficiency Image File Format", "High Efficiency Image", "HEIF Image", "HEIF"]),
    ("text/plain", &["Plain Text Document", "Plain Text", "Text"]),
    ("text/rtf", &["Rich Text Document", "RTF Document", "RTF"]),
    ("application/rtf", &["Rich Text Document", "RTF Document", "RTF"]),
    ("application/pdf", &["Portable Document Format (PDF)", "Portable Document Format", "PDF Document", "PDF"]),
    ("text/html", &["HTML document", "HTML"]),
    ("application/zip", &["ZIP archive", "ZIP"]),
    ("video/quicktime", &["QuickTime movie", "QT movie", "Movie"]),
    ("video/mp4", &["Apple MPEG-4 movie", "MPEG-4 movie", "Movie"]),
    ("application/vnd.apple.keynote", &["Keynote Presentation", "Keynote"]),
    ("application/vnd.apple.numbers", &["Numbers Spreadsheet", "Numbers"]),
    ("application/vnd.apple.pages", &["Pages Publication", "Pages"]),
    ("application/x-mswinurl", &["Web internet location", "Internet location", "URL"]),
    ("application/vnd.openxmlformats-officedocument.wordprocessingml.document", &["Office Open XML word processing document", "Office word processing document", "Word document", "Word"]),
    ("application/msword", &["Microsoft Word 97 - 2004 document", "Microsoft Word document", "Word document", "Word"]),
    ("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", &["Office Open XML spreadsheet", "Office spreadsheet", "Spreadsheet"]),
    ("text/x-objcsrc", &["Objective-C Source", "Objective-C", "ObjC"]),
    ("text/x-objc++src", &["Objective-C++ Source", "Objective-C++", "ObjC++"]),
    ("application/epub+zip", &["Electronic Publication (EPUB)", "EPUB"]),
    ("application/x-desktop", &["Application", "App"]),
    ("inode/symlink", &["Alias"]),
    ("inode/fifo", &["Pipe"]),
    ("inode/socket", &["Socket"]),
];

pub fn kinds(mime: &str) -> Arc<[String]> {
    static KNOWN: LazyLock<Mutex<HashMap<String, Arc<[String]>>>> = LazyLock::new(Mutex::default);
    if let Some(k) = KNOWN.lock().unwrap().get(mime) {
        return k.clone();
    }
    let new: Arc<[String]> = match KINDS.iter().find(|k| k.0 == mime) {
        Some(k) => k.1.iter().map(|s| s.to_string()).collect(),
        None => vec![comment(mime).unwrap_or("Document".into())].into(),
    };
    KNOWN.lock().unwrap().insert(mime.into(), new.clone());
    new
}
/// What shared-mime-info calls it in English, with a capital like the Mac's.
fn comment(mime: &str) -> Option<String> {
    let text = data_dirs().into_iter().find_map(|d| fs::read_to_string(d.join("mime").join(format!("{mime}.xml"))).ok())?;
    let text = text.split_once("<comment>")?.1.split_once("</comment>")?.0.replace("&amp;", "&").replace("&lt;", "<").replace("&gt;", ">");
    let mut letters = text.chars();
    Some(letters.next()?.to_uppercase().chain(letters).collect())
}

// ---- texts ----

/// As the Finder has it: tens, and one place after the point from a megabyte on.
pub fn size(bytes: u64) -> String {
    let n = bytes as f64;
    match bytes {
        0 => "Zero bytes".into(),
        1 => "1 byte".into(),
        2..1000 => format!("{bytes} bytes"),
        1000..999_500 => format!("{:.0} KB", n / 1e3),
        999_500..999_950_000 => trimmed(n / 1e6, 1, "MB"),
        999_950_000..999_995_000_000 => trimmed(n / 1e9, 2, "GB"),
        _ => trimmed(n / 1e12, 2, "TB"),
    }
}
/// No zeros at the end: 2 MB, 21.5 GB.
fn trimmed(n: f64, places: usize, unit: &str) -> String {
    let t = format!("{n:.places$}");
    format!("{} {unit}", t.trim_end_matches('0').trim_end_matches('.'))
}

/// The date in five lengths, longest first. Today and yesterday begin at the fourth.
pub fn dates(at: i64, now: i64, day24: bool) -> Vec<String> {
    let (t, today) = (clock::local(at), clock::local(now));
    let time = clock::format(&t, if day24 { "%H:%M" } else { "%-I:%M %p" });
    let yesterday = clock::local(now - (today.hour as i64 * 3600 + today.min as i64 * 60 + today.sec as i64) - 7200);
    let same = |a: &clock::Moment| (a.year, a.yearday) == (t.year, t.yearday);
    let short = format!("{}/{}/{:02}", t.month + 1, t.day, t.year.rem_euclid(100));
    if same(&today) {
        return vec![format!("Today at {time}"), time];
    }
    if same(&yesterday) {
        return vec![format!("Yesterday at {time}"), "Yesterday".into()];
    }
    let (day, month) = (clock::format(&t, "%A"), clock::format(&t, "%B"));
    let rest = format!("{}, {} at {time}", t.day, t.year + 1900);
    vec![format!("{day}, {month} {rest}"), format!("{month} {rest}"), format!("{} {rest}", clock::format(&t, "%b")), format!("{short}, {time}"), short]
}

/// The first text that fits, or the last.
pub fn fitting<'a>(texts: &'a [String], room: f64, width: impl Fn(&str) -> f64) -> &'a str {
    texts.iter().find(|t| width(t) <= room).or(texts.last()).map_or("", |t| t)
}

// ---- changes ----

/// Calls `read` for each of these folders at once, and again a moment after something in it changes, until `over` or until it says false. The watching
/// begins before the reading, so nothing falls between them.
pub fn watch(folders: Vec<PathBuf>, over: Arc<AtomicBool>, read: impl Fn(&Path) -> bool + Send + 'static) {
    std::thread::spawn(move || {
        let fd = inotify::init(CreateFlags::NONBLOCK | CreateFlags::CLOEXEC);
        let what = WatchFlags::CREATE | WatchFlags::DELETE | WatchFlags::MOVED_FROM | WatchFlags::MOVED_TO | WatchFlags::CLOSE_WRITE | WatchFlags::ATTRIB | WatchFlags::DELETE_SELF | WatchFlags::MOVE_SELF;
        let known: HashMap<i32, &PathBuf> = fd.iter().flat_map(|fd| folders.iter().filter_map(move |f| Some((inotify::add_watch(fd, f, what).ok()?, f)))).collect();
        if !folders.iter().all(|f| !over.load(Relaxed) && read(f)) {
            return;
        }
        let Ok(fd) = &fd else { return };
        let mut room = [std::mem::MaybeUninit::uninit(); 4096];
        while !over.load(Relaxed) {
            let wait = Timespec { tv_sec: 1, tv_nsec: 0 };
            if poll(&mut [PollFd::new(fd, PollFlags::IN)], Some(&wait)).unwrap_or(0) == 0 {
                continue;
            }
            // Many changes come together: once for all of them.
            std::thread::sleep(Duration::from_millis(80));
            let mut hit = vec![];
            let mut reader = inotify::Reader::new(fd, &mut room);
            while let Ok(e) = reader.next() {
                if !hit.contains(&e.wd()) {
                    hit.push(e.wd());
                }
            }
            if over.load(Relaxed) || !hit.iter().filter_map(|w| known.get(w)).all(|f| read(f)) {
                return;
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn named(all: &[&str]) -> Vec<Entry> {
        all.iter().map(|n| Entry { name: n.into(), shown: n.to_string(), folder: false, link: false, size: 0, modified: 0, mime: "".into(), kinds: kinds("text/plain"), order: order(n), tags: [].into(), depth: 0, open: false }).collect()
    }
    #[test]
    fn names_as_the_finder_sorts_them() {
        use_language();
        // The order of the Finder
        let want = ["big.bin", "empty.zip", "File1.txt", "file2.txt", "file10.txt", "Folder", "main.c", "notes.txt", "old.txt", "read.md", "Second", "small.dat", "yesterday.txt"];
        let mut all = named(&want);
        all.reverse();
        sort(&mut all, Sort::Name, true);
        assert_eq!(all.iter().map(|e| e.shown.as_str()).collect::<Vec<_>>(), want);
        let mut all = named(&["a100000000000", "a99999999999", "a007", "a8", "é", "f", "e", "_x", "1", "éa", "eb", "a b", "ab", "a-b", "E"]);
        sort(&mut all, Sort::Name, true);
        assert_eq!(all.iter().map(|e| e.shown.as_str()).collect::<Vec<_>>(), ["_x", "1", "a b", "a-b", "a007", "a8", "a99999999999", "a100000000000", "ab", "e", "E", "é", "éa", "eb", "f"]);
    }
    #[test]
    fn a_large_folder_is_quick() {
        use_language();
        let start = std::time::Instant::now();
        let names: Vec<String> = (0..50_000).map(|i| format!("Picture {} (copy) é.jpg", i * 7919 % 50_000)).collect();
        let mut all = named(&names.iter().map(String::as_str).collect::<Vec<_>>());
        sort(&mut all, Sort::Name, true);
        assert_eq!((all[2].shown.as_str(), start.elapsed().as_millis() < 1500), ("Picture 2 (copy) é.jpg", true), "{:?}", start.elapsed());
    }
    #[test]
    fn sizes_as_the_finder_writes_them() {
        let all = [0, 4, 13, 5300, 1_234_567, 21_590_000_000, 999_999, 2_000_000].map(size);
        assert_eq!(all, ["Zero bytes", "4 bytes", "13 bytes", "5 KB", "1.2 MB", "21.59 GB", "1 MB", "2 MB"]);
    }
    #[test]
    fn dates_as_the_finder_writes_them() {
        // Built from the local time, so the test is right in every zone
        let midday = |days: i64| {
            let now = 1_798_020_000;
            let l = clock::local(now);
            now - (l.hour as i64 - 12) * 3600 - l.min as i64 * 60 - l.sec as i64 - days * 86400
        };
        let now = midday(0);
        assert_eq!(dates(now - 1740, now, false), ["Today at 11:31 AM", "11:31 AM"]);
        assert_eq!(dates(midday(1) - 10500, now, false)[0], "Yesterday at 9:05 AM");
        let old = dates(midday(354) + 300, now, false);
        assert_eq!(old.len(), 5);
        assert_eq!(fitting(&old, 171., |t| crate::draw::width(t, 13., "")), old[2]);
        assert!(old[2].ends_with(" at 12:05 PM") && old[0].len() > old[1].len() && old[3].contains('/'), "{old:?}");
    }
    #[test]
    fn kinds_of_names() {
        let kind = |n: &str| kinds(&mime(OsStr::new(n), false))[0].clone();
        assert_eq!([kind("a.txt"), kind("A.ZIP"), kind("x.dat"), kind("Portable.pdf")], ["Plain Text Document", "ZIP archive", "Document", "Portable Document Format (PDF)"]);
        assert_eq!([kind("main.c"), kind("main.C")], ["C source code", "C++ source code"]);
        assert_ne!(mime(OsStr::new("a.tar.gz"), false), mime(OsStr::new("a.gz"), false));
        assert_eq!(&*mime(OsStr::new("tool"), true), "application/x-executable");
    }
    #[test]
    fn tells_of_changes_until_it_is_over() {
        let dir = std::env::temp_dir().join(format!("liquidnix-watch-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let (say, heard) = std::sync::mpsc::channel();
        let over = Arc::new(AtomicBool::new(false));
        watch(vec![dir.clone()], over.clone(), move |p| say.send(p.to_path_buf()).is_ok());
        assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), dir, "at once");
        fs::write(dir.join("a"), "a").unwrap();
        fs::write(dir.join("b"), "b").unwrap();
        assert_eq!(heard.recv_timeout(Duration::from_secs(2)).unwrap(), dir);
        assert!(heard.recv_timeout(Duration::from_millis(300)).is_err(), "once for all");
        over.store(true, Relaxed);
        assert!(heard.recv_timeout(Duration::from_secs(3)).is_err());
        fs::remove_dir_all(dir).unwrap();
    }
}
