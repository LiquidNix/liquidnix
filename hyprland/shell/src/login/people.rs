//! Who can log in, into what, and how it looked the last time.
use crate::scene::Picture;
use serde_json::{Value, json};
use std::{collections::HashMap, ffi::{CStr, c_char}, fs, io::Read, os::unix::fs::{MetadataExt, OpenOptionsExt}, path::{Path, PathBuf}};

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub login: String,
    pub name: String,
    pub id: u32,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The file's name without its ending, which is what XDG_SESSION_DESKTOP wants.
    pub id: String,
    pub name: String,
    pub command: String,
    pub desktops: String,
}

#[repr(C)]
struct Entry {
    login: *const c_char,
    password: *const c_char,
    id: u32,
    group: u32,
    about: *const c_char,
    home: *const c_char,
    shell: *const c_char,
}
unsafe extern "C" {
    fn setpwent();
    fn getpwent() -> *const Entry;
    fn endpwent();
}

/// UID_MIN and UID_MAX of login.defs.
fn range(defs: &str) -> (u32, u32) {
    let of = |key: &str| defs.lines().find_map(|l| l.trim().strip_prefix(key)?.split_whitespace().next()?.parse().ok());
    (of("UID_MIN ").or(of("UID_MIN\t")).unwrap_or(1000), of("UID_MAX ").or(of("UID_MAX\t")).unwrap_or(60000))
}

/// The people of this computer, by name, as the C library knows them (that includes systemd-homed).
pub fn people() -> Vec<Person> {
    if let Ok(list) = std::env::var("LIQUIDNIX_LOGIN_PEOPLE") {
        return list.split(';').filter_map(|p| p.split_once('=')).map(|(l, n)| Person { login: l.into(), name: n.into(), id: 0 }).collect(); // tests
    }
    let (low, high) = range(&fs::read_to_string("/etc/login.defs").unwrap_or_default());
    let mut out = vec![];
    // SAFETY: this runs once, before there are threads; every text is copied before the next call.
    unsafe {
        let text = |p: *const c_char| if p.is_null() { String::new() } else { CStr::from_ptr(p).to_string_lossy().to_string() };
        setpwent();
        while let Some(e) = getpwent().as_ref() {
            let (login, shell) = (text(e.login), text(e.shell));
            if (low..=high).contains(&e.id) && !shell.ends_with("/nologin") && !shell.ends_with("/false") {
                let name = text(e.about).split(',').next().unwrap_or_default().trim().to_string();
                out.push(Person { name: if name.is_empty() { login.clone() } else { name }, login, id: e.id });
            }
        }
        endpwent();
    }
    out.sort_by_key(|p| p.name.to_lowercase());
    out.dedup_by(|a, b| a.login == b.login);
    out
}

/// One value of a desktop file's main group.
fn value<'a>(file: &'a str, key: &str) -> Option<&'a str> {
    let main = file.lines().map(str::trim).skip_while(|l| *l != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('['));
    main.filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim())
}
fn session(id: &str, file: &str, exists: impl Fn(&str) -> bool) -> Option<Session> {
    if ["Hidden", "NoDisplay"].iter().any(|k| value(file, k) == Some("true")) || value(file, "TryExec").is_some_and(|t| !exists(t)) {
        return None;
    }
    // No session file needs a field code; %% is a percent sign
    let mut command = String::new();
    let mut letters = value(file, "Exec")?.chars();
    while let Some(c) = letters.next() {
        match c {
            '%' => if letters.next() == Some('%') { command.push('%') },
            c => command.push(c),
        }
    }
    let desktops = value(file, "DesktopNames").unwrap_or(id).split(';').filter(|d| !d.is_empty()).collect::<Vec<_>>().join(":");
    (!command.trim().is_empty()).then(|| Session { id: id.into(), name: value(file, "Name").unwrap_or(id).into(), command: command.trim().into(), desktops })
}
fn exists(program: &str) -> bool {
    if program.contains('/') { Path::new(program).is_file() } else { ["/usr/local/bin", "/usr/bin", "/bin"].iter().any(|d| Path::new(d).join(program).is_file()) }
}
/// Ours first, then by name. Only Wayland: an X11 session needs a server that nothing here starts.
pub fn sessions() -> Vec<Session> {
    let folders = std::env::var("LIQUIDNIX_LOGIN_SESSIONS").unwrap_or("/usr/local/share/wayland-sessions:/usr/share/wayland-sessions".into());
    let mut out: Vec<Session> = vec![];
    for f in folders.split(':').filter_map(|d| fs::read_dir(d).ok()).flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")) {
        let id = f.file_stem().unwrap_or_default().to_string_lossy().to_string();
        if !out.iter().any(|s| s.id == id) && let Some(s) = fs::read_to_string(&f).ok().and_then(|t| session(&id, &t, exists)) {
            out.push(s);
        }
    }
    out.sort_by_key(|s| (s.id != "liquidnix", s.name.to_lowercase()));
    out
}
impl Session {
    pub fn env(&self) -> Vec<String> {
        vec![format!("XDG_CURRENT_DESKTOP={}", self.desktops), format!("XDG_SESSION_DESKTOP={}", self.id), "XDG_SESSION_TYPE=wayland".into()]
    }
}

// ---- what is remembered ----

fn memory() -> PathBuf {
    PathBuf::from(std::env::var("LIQUIDNIX_LOGIN_STATE").unwrap_or("/var/lib/liquidnix/greeter".into())).join("last.json")
}
/// Who was the last one, and what each of them had chosen.
pub struct Last {
    pub who: String,
    sessions: Value,
}
impl Last {
    pub fn read() -> Self {
        let v: Value = fs::read_to_string(memory()).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        Self { who: v["who"].as_str().unwrap_or_default().into(), sessions: v["sessions"].clone() }
    }
    pub fn session(&self, who: &str) -> Option<&str> {
        self.sessions[who].as_str()
    }
    /// Only after a login that worked.
    pub fn write(&mut self, who: &str, session: &str) -> std::io::Result<()> {
        self.who = who.into();
        if !self.sessions.is_object() {
            self.sessions = json!({});
        }
        self.sessions[who] = json!(session);
        let (file, new) = (memory(), memory().with_extension("new"));
        fs::write(&new, json!({"who": self.who, "sessions": self.sessions}).to_string())?;
        fs::rename(new, file)
    }
}

// ---- what people have published (../publish.rs writes it) ----

/// A file in someone's own folder. Everyone can make such folders, so only one that belongs to that person counts, and nothing in it is trusted: no links, no
/// large files, and pictures only as plain pixels, since a program that decodes strangers' pictures should not be the one that is told passwords.
fn published(person: &Person, name: &str, most: u64) -> Option<Vec<u8>> {
    const NOFOLLOW: i32 = 0o400000;
    const NONBLOCK: i32 = 0o4000; // a pipe must not stop us
    let folder = PathBuf::from(std::env::var("LIQUIDNIX_LOGIN_LOOKS").unwrap_or("/var/lib/liquidnix/login".into())).join(&person.login);
    let about = fs::symlink_metadata(&folder).ok()?;
    let mine = |uid: u32| uid == person.id || std::env::var_os("LIQUIDNIX_LOGIN_PEOPLE").is_some();
    if person.login.contains('/') || !about.is_dir() || !mine(about.uid()) {
        return None;
    }
    let file = fs::OpenOptions::new().read(true).custom_flags(NOFOLLOW | NONBLOCK).open(folder.join(name)).ok()?;
    let about = file.metadata().ok()?;
    if !about.is_file() || !mine(about.uid()) || about.len() > most {
        return None;
    }
    let mut out = vec![];
    file.take(most).read_to_end(&mut out).ok()?;
    Some(out)
}
/// "LNX1", width and height as u32 of the smallest byte first, then red, green and blue.
fn pixels(bytes: &[u8]) -> Option<(usize, usize, &[u8])> {
    let head = bytes.get(..12)?;
    let number = |i: usize| u32::from_le_bytes(head[i..i + 4].try_into().unwrap()) as usize;
    let (w, h) = (number(4), number(8));
    (&head[..4] == b"LNX1" && (1..=8192).contains(&w) && (1..=8192).contains(&h) && bytes.len() == 12 + w * h * 3).then(|| (w, h, &bytes[12..]))
}
pub fn picture(person: &Person, name: &str, w: usize, h: usize) -> Option<Picture> {
    let bytes = published(person, name, 12 + 8192 * 8192 * 3)?;
    let (iw, ih, px) = pixels(&bytes)?;
    Some(crate::scene::fill(iw, ih, w, h, |x, y| [0, 1, 2].map(|i| px[(y * iw + x) * 3 + i] as f32 / 255.)))
}
/// Settings of the lock screen that also count here.
pub fn wishes(person: &Person) -> HashMap<String, Value> {
    published(person, "look.json", 1 << 16).and_then(|t| serde_json::from_slice(&t).ok()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_counts() {
        assert_eq!(range("# UID_MIN 5\nUID_MIN\t\t\t 1000\nUID_MAX   2000\nSYS_UID_MIN 100\n"), (1000, 2000));
        assert_eq!(range(""), (1000, 60000));
    }
    #[test]
    fn session_files() {
        let file = "[Desktop Entry]\nName=LiquidNix\nExec=start --with \"a b\" %U 100%%\nDesktopNames=LiquidNix;Hyprland;\nTryExec=start\n[Other]\nName=no\n";
        let s = session("liquidnix", file, |p| p == "start").unwrap();
        assert_eq!((s.name.as_str(), s.command.as_str()), ("LiquidNix", "start --with \"a b\"  100%"));
        assert_eq!(s.env(), ["XDG_CURRENT_DESKTOP=LiquidNix:Hyprland", "XDG_SESSION_DESKTOP=liquidnix", "XDG_SESSION_TYPE=wayland"]);
        assert_eq!(session("x", file, |_| false), None);
        assert_eq!(session("x", "[Desktop Entry]\nExec=a\nHidden=true\n", |_| true), None);
        assert_eq!(session("sway", "[Desktop Entry]\nExec=sway\n", |_| true).unwrap().desktops, "sway");
    }
    #[test]
    fn only_whole_pictures() {
        let make = |w: u32, h: u32, n: usize| [b"LNX1".to_vec(), w.to_le_bytes().to_vec(), h.to_le_bytes().to_vec(), vec![9; n]].concat();
        assert!(pixels(&make(2, 2, 12)).is_some());
        assert!([make(2, 2, 11), make(2, 2, 13), make(0, 2, 0), make(u32::MAX, u32::MAX, 3), b"LNX".to_vec()].iter().all(|b| pixels(b).is_none()));
    }
}
