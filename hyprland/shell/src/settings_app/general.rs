//! What the pages inside General, Users & Groups, Printers and the keyboard's input sources read and change.
use super::system::{Service, all, call, proxy, said, text};
use crate::apps;
use std::{collections::BTreeSet, os::unix::fs::MetadataExt, path::{Path, PathBuf}, process::Command};
use zbus::{blocking::{Connection, Proxy}, zvariant::OwnedObjectPath};

/// The first line of what a program says, in English, or all of it.
fn output(program: &str, args: &[&str], locale: &str) -> Option<String> {
    let out = Command::new(program).args(args).env("LC_ALL", locale).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim_end().to_string())
}

// ---- Date & Time ----

const TIME: Service = ("org.freedesktop.timedate1", "/org/freedesktop/timedate1", "org.freedesktop.timedate1");

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Clock {
    pub zone: String,
    /// From the network, and whether there is a program for that.
    pub itself: bool,
    pub can: bool,
    /// Now, as it is typed, and as it is read.
    pub now: String,
    pub said: String,
}
pub fn clock() -> Option<Clock> {
    let a = all(&Connection::system().ok()?, TIME)?;
    let yes = |k: &str| a.get(k).is_some_and(|v| v.downcast_ref::<bool>().unwrap_or(false));
    Some(Clock { zone: text(&a, "Timezone"), itself: yes("NTP"), can: yes("CanNTP"), now: output("date", &["+%Y-%m-%d %H:%M"], "C").unwrap_or_default(), said: output("date", &[if crate::settings::on("clock.24h") { "+%B %-d, %Y at %H:%M" } else { "+%B %-d, %Y at %-I:%M %p" }], "C").unwrap_or_default() })
}
pub fn set_automatic(on: bool) -> Result<(), String> {
    call(&proxy(&Connection::system().map_err(said)?, TIME)?, "SetNTP", &(on, true))
}
pub fn set_zone(zone: &str) -> Result<(), String> {
    call(&proxy(&Connection::system().map_err(said)?, TIME)?, "SetTimezone", &(zone, true))
}
pub fn set_time(typed: &str) -> Result<(), String> {
    let wrong = || format!("“{typed}” is not a date and time like 2026-12-31 18:30.");
    // Only this form: `date` would also take "tomorrow"
    if typed.trim().len() != 16 || typed.trim().bytes().zip(*b"0000-00-00 00:00").any(|(a, b)| if b == b'0' { !a.is_ascii_digit() } else { a != b }) {
        return Err(wrong());
    }
    let when: i64 = output("date", &["-d", typed.trim(), "+%s"], "C").and_then(|s| s.parse().ok()).ok_or_else(wrong)?;
    call(&proxy(&Connection::system().map_err(said)?, TIME)?, "SetTime", &(when * 1_000_000, false, true))
}
/// "Europe/Paris" and so on, without the old names.
pub fn zones() -> Vec<String> {
    let file = std::fs::read_to_string("/usr/share/zoneinfo/tzdata.zi").unwrap_or_default();
    let mut list: Vec<String> = file.lines().filter_map(|l| l.strip_prefix("Z ")?.split(' ').next()).filter(|z| z.contains('/') && !z.starts_with("Etc/")).map(Into::into).collect();
    // Places that keep another one's time are links there, but the list of places has them
    let table = std::fs::read_to_string("/usr/share/zoneinfo/zone1970.tab").unwrap_or_default() + &std::fs::read_to_string("/usr/share/zoneinfo/zone.tab").unwrap_or_default();
    list.extend(table.lines().filter(|l| !l.starts_with('#')).filter_map(|l| l.split('\t').nth(2)).map(Into::into));
    list.sort();
    list.dedup();
    list
}

// ---- Language & Region ----

const LOCALE: Service = ("org.freedesktop.locale1", "/org/freedesktop/locale1", "org.freedesktop.locale1");
/// What a region decides, as the Mac's does.
const REGION: [&str; 7] = ["LC_TIME", "LC_NUMERIC", "LC_MONETARY", "LC_MEASUREMENT", "LC_PAPER", "LC_ADDRESS", "LC_TELEPHONE"];

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Language {
    /// Those the computer has: their names, the language's and the region's.
    pub has: Vec<(String, String, String)>,
    pub language: String,
    pub region: String,
    /// A date, a time, a number and an amount as the region writes them.
    pub samples: Vec<(&'static str, String)>,
}
fn plain(locale: &str) -> String {
    locale.to_lowercase().replace('-', "")
}
fn locales() -> Vec<String> {
    let bus = Connection::system().ok();
    bus.and_then(|b| all(&b, LOCALE)).and_then(|a| a.get("Locale")?.try_clone().ok()?.try_into().ok()).unwrap_or_default()
}
fn part<'a>(all: &'a [String], key: &str) -> Option<&'a str> {
    all.iter().find_map(|l| l.strip_prefix(key)?.strip_prefix('='))
}
pub fn language() -> Option<Language> {
    let now = locales();
    let list = output("locale", &["-a"], "C")?;
    let has: Vec<_> = list.lines().filter(|l| plain(l).ends_with("utf8") && !l.starts_with("C.")).filter_map(|l| {
        let names = output("locale", &["language", "territory"], l)?;
        let (language, region) = names.split_once('\n')?;
        Some((l.to_string(), language.to_string(), region.to_string()))
    }).collect();
    let known = |l: &str| has.iter().find(|h| plain(&h.0) == plain(l)).map_or(l.to_string(), |h| h.0.clone());
    let language = known(part(&now, "LANG").unwrap_or("C.UTF-8"));
    let region = known(part(&now, "LC_TIME").unwrap_or(&language));
    let say = |program: &str, args: &[&str]| output(program, args, &region).unwrap_or_default();
    let samples = vec![
        ("Date format", say("date", &["-d", "2026-08-19 16:34", "+%x"])),
        ("Time format", say("date", &["-d", "2026-08-19 16:34", "+%X"])),
        ("Number format", say("/usr/bin/printf", &["%'.2f", &say("/usr/bin/printf", &["1234567%s89", &say("locale", &["decimal_point"])])])),
        ("Currency", say("locale", &["int_curr_symbol"])),
        ("Measurement system", if say("locale", &["measurement"]) == "2" { "US".into() } else { "Metric".into() }),
    ];
    Some(Language { has, language, region, samples: samples.into_iter().filter(|s| !s.1.is_empty()).collect() })
}
/// The language, or with `region` only how things are written. The rest of what is set stays.
pub fn set_locale(name: &str, region: bool) -> Result<(), String> {
    let new = changed(locales(), name, region);
    call(&proxy(&Connection::system().map_err(said)?, LOCALE)?, "SetLocale", &(new, true))
}
fn changed(mut all: Vec<String>, name: &str, region: bool) -> Vec<String> {
    let old = part(&all, "LANG").unwrap_or("C.UTF-8").to_string();
    let mut put = |key: &str, value: &str| {
        all.retain(|l| !l.starts_with(&format!("{key}=")));
        all.push(format!("{key}={value}"));
    };
    if region {
        REGION.iter().for_each(|k| put(k, name));
    } else {
        put("LANG", name);
        // The region stays when the language changes
        REGION.iter().filter(|_| old != name).for_each(|k| if part(&all, k).is_none() { all.push(format!("{k}={old}")) });
    }
    all
}

// ---- Login Items ----

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Login {
    pub id: String,
    pub name: String,
    pub icon: String,
    /// What it is, or the program it starts.
    pub about: String,
    /// The user's own, in their folder. The others come with programs.
    pub own: bool,
    pub on: bool,
}
fn autostart() -> PathBuf {
    apps::config_dir().join("autostart")
}
/// The value of a key in the file's main part.
fn entry<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().skip_while(|l| l.trim() != "[Desktop Entry]").skip(1).take_while(|l| !l.starts_with('[')).find_map(|l| l.strip_prefix(key)?.trim_start().strip_prefix('=').map(str::trim))
}
pub fn login() -> Vec<Login> {
    let (own, shared) = (autostart(), std::env::var("XDG_CONFIG_DIRS").unwrap_or("/etc/xdg".into()));
    let mut out: Vec<Login> = vec![];
    for (dir, mine) in std::iter::once((own, true)).chain(shared.split(':').map(|d| (Path::new(d).join("autostart"), false))) {
        let mut files: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")).collect();
        files.sort();
        for file in files {
            let id = file.file_stem().unwrap_or_default().to_string_lossy().to_string();
            let Ok(text) = std::fs::read_to_string(&file) else { continue };
            if let Some(o) = out.iter_mut().find(|o| o.id == id) {
                // The user's file only switches this one off, or changes it
                o.own = false;
                continue;
            }
            let for_us = |k: &str| entry(&text, k).map(|l| l.split(';').any(|d| d == "Hyprland" || d == "LiquidNix"));
            // For another desktop, or our menu bar does it: session/not-here.conf
            if for_us("OnlyShowIn") == Some(false) || for_us("NotShowIn") == Some(true) || (crate::settings::session() && ["nm-applet", "blueman"].contains(&id.as_str())) {
                continue;
            }
            out.push(Login { id: id.clone(), name: entry(&text, "Name").unwrap_or(&id).into(), icon: entry(&text, "Icon").unwrap_or_default().into(), about: entry(&text, "Comment").or(entry(&text, "Exec").and_then(|e| e.split_whitespace().next()?.rsplit('/').next())).unwrap_or_default().into(), own: mine, on: entry(&text, "Hidden") != Some("true") });
        }
    }
    out.sort_by_key(|l| l.name.to_lowercase());
    out
}
/// "Hidden=true" in the user's own file is how the standard switches one off, so the program's file is never touched.
pub fn switch_login(id: &str, on: bool) -> Result<(), String> {
    let (dir, name) = (autostart(), format!("{id}.desktop"));
    let file = dir.join(&name);
    let shared = std::env::var("XDG_CONFIG_DIRS").unwrap_or("/etc/xdg".into());
    let from = std::iter::once(file.clone()).chain(shared.split(':').map(|d| Path::new(d).join("autostart").join(&name))).find_map(|f| std::fs::read_to_string(f).ok()).ok_or("The item is not there any more.")?;
    std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&file, hidden(&from, !on))).map_err(|e| e.to_string())
}
fn hidden(text: &str, yes: bool) -> String {
    let mut out = String::new();
    let mut main = false;
    for l in text.lines() {
        if l.starts_with('[') {
            main = l.trim() == "[Desktop Entry]";
        }
        if main && l.split('=').next().is_some_and(|k| k.trim() == "Hidden") {
            continue;
        }
        out += l;
        out.push('\n');
        if yes && l.trim() == "[Desktop Entry]" {
            out += "Hidden=true\n";
        }
    }
    out
}
/// To the Trash, so a file that someone wrote by hand isn't lost.
pub fn remove_login(id: &str) -> Result<(), String> {
    let file = autostart().join(format!("{id}.desktop"));
    super::connect::run("gio", &["trash", &file.to_string_lossy()])
}
pub fn add_login(id: &str) -> Result<(), String> {
    let app = apps::load_apps().into_iter().find(|a| a.id == id).ok_or("The app is not there any more.")?;
    apps::set_at_login(&app, true);
    if apps::at_login(&app) { Ok(()) } else { Err("The item could not be added.".into()) }
}

// ---- Storage ----

/// A disk: its name, size, what is free, and what fills it, the largest first and the rest at the end.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Volume {
    pub name: String,
    pub size: u64,
    pub free: u64,
    pub parts: Vec<(&'static str, u64)>,
}
fn space(path: &Path) -> Option<(String, u64, u64)> {
    let text = output("df", &["-B1", "--output=source,size,avail", &path.to_string_lossy()], "C")?;
    let mut words = text.lines().nth(1)?.split_whitespace();
    // Subvolumes of btrfs are one disk
    Some((words.next()?.split('[').next()?.to_string(), words.next()?.parse().ok()?, words.next()?.parse().ok()?))
}
/// What the files in it take on the disk. Links are not followed, and a file with several names counts once.
fn filled(path: &Path, seen: &mut BTreeSet<(u64, u64)>) -> u64 {
    let Ok(m) = path.symlink_metadata() else { return 0 };
    let mut sum = if m.nlink() > 1 && !m.is_dir() && !seen.insert((m.dev(), m.ino())) { 0 } else { m.blocks() * 512 };
    if m.is_dir() {
        sum += std::fs::read_dir(path).into_iter().flatten().flatten().map(|e| filled(&e.path(), seen)).sum::<u64>();
    }
    sum
}
pub fn storage() -> Vec<Volume> {
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let (h, root) = (|p: &str| home.join(p), |p: &str| PathBuf::from(p));
    let parts: Vec<(&'static str, Vec<PathBuf>)> = vec![
        ("Applications", vec![root("/usr"), root("/opt"), root("/var/lib/flatpak"), h(".local/share/flatpak"), h(".var/app"), h(".local/share/Steam")]),
        ("Documents", vec![h("Documents"), h("Desktop"), h("Downloads")]),
        ("Photos", vec![h("Pictures")]),
        ("Music", vec![h("Music")]),
        ("Movies", vec![h("Videos")]),
        ("Trash", vec![h(".local/share/Trash")]),
        ("Caches", vec![h(".cache"), root("/var/cache")]),
    ];
    let mut volumes: Vec<(String, Volume)> = vec![];
    for (path, name) in [(root("/"), "System"), (home.clone(), "Home")] {
        if let Some((source, size, free)) = space(&path) && !volumes.iter().any(|v| v.0 == source) {
            volumes.push((source, Volume { name: name.into(), size, free, parts: vec![] }));
        }
    }
    let made: Vec<Vec<(String, &'static str, u64)>> = std::thread::scope(|s| {
        let all: Vec<_> = parts.iter().map(|(name, paths)| s.spawn(move || {
            let mut seen = BTreeSet::new();
            paths.iter().filter(|p| p.exists()).filter_map(|p| Some((space(p)?.0, *name, filled(p, &mut seen)))).collect()
        })).collect();
        all.into_iter().filter_map(|t| t.join().ok()).collect()
    });
    for (source, name, bytes) in made.into_iter().flatten() {
        if let Some((_, v)) = volumes.iter_mut().find(|v| v.0 == source) {
            match v.parts.iter_mut().find(|p| p.0 == name) {
                Some(p) => p.1 += bytes,
                None => v.parts.push((name, bytes)),
            }
        }
    }
    volumes.into_iter().map(|(_, mut v)| {
        let named: u64 = v.parts.iter().map(|p| p.1).sum();
        v.parts.sort_by_key(|p| std::cmp::Reverse(p.1));
        v.parts.push(("System Data", (v.size - v.free.min(v.size)).saturating_sub(named)));
        v.parts.retain(|p| p.1 > 0);
        v
    }).collect()
}
/// As the Mac counts: a thousand to the next.
pub fn bytes(n: u64) -> String {
    let n = n as f64;
    match n {
        n if n >= 1e12 => format!("{:.2} TB", n / 1e12),
        n if n >= 1e9 => format!("{:.1} GB", n / 1e9),
        n if n >= 1e6 => format!("{:.0} MB", n / 1e6),
        n => format!("{:.0} KB", n / 1e3),
    }
}

// ---- Software Update ----

/// The LiquidNix on this computer and the newest one, if they could be told. None: it isn't installed as a package.
pub fn ours() -> Option<(String, Option<String>)> {
    let out = Command::new("liquidnix").arg("versions").output().ok().filter(|o| o.status.success())?;
    let text = String::from_utf8(out.stdout).ok()?;
    let mut w = text.split_whitespace().map(String::from);
    let have = w.next()?;
    Some((have, w.next()))
}

/// Name, old and new version of each. An error: what went wrong.
pub fn updates() -> Result<Vec<(String, String, String)>, String> {
    // It looks in a copy of the lists, so nothing of the system changes
    let out = Command::new("checkupdates").arg("--nocolor").output().map_err(|_| "“checkupdates” from pacman-contrib is not installed.".to_string())?;
    match out.status.code() {
        Some(0) => Ok(String::from_utf8_lossy(&out.stdout).lines().filter_map(|l| {
            let mut w = l.split_whitespace();
            Some((w.next()?.to_string(), w.next()?.to_string(), w.nth(1)?.to_string()))
        }).collect()),
        Some(2) => Ok(vec![]),
        _ => Err("The list of updates could not be read. Check the connection to the internet.".into()),
    }
}

// ---- Users & Groups ----

const ACCOUNTS: &str = "org.freedesktop.Accounts";

#[derive(Clone, Debug, Default, PartialEq)]
pub struct User {
    pub id: u64,
    pub path: String,
    pub login: String,
    pub name: String,
    /// The file and its time, as another picture gets the same name.
    pub picture: String,
    pub admin: bool,
    /// The one who is looking.
    pub me: bool,
}
pub fn users() -> Option<Vec<User>> {
    let bus = Connection::system().ok()?;
    let paths: Vec<OwnedObjectPath> = Proxy::new(&bus, ACCOUNTS, "/org/freedesktop/Accounts", ACCOUNTS).ok()?.call("ListCachedUsers", &()).ok()?;
    let me = std::fs::metadata("/proc/self").map_or(0, |m| m.uid()) as u64;
    let mut list: Vec<User> = paths.iter().filter_map(|p| {
        let a = all(&bus, (ACCOUNTS, p.as_str(), "org.freedesktop.Accounts.User"))?;
        let id = a.get("Uid")?.downcast_ref::<u64>().ok()?;
        let (login, name) = (text(&a, "UserName"), text(&a, "RealName"));
        Some(User { id, path: p.to_string(), name: if name.is_empty() { login.clone() } else { name }, login, picture: Some(text(&a, "IconFile")).and_then(|f| Some(format!("{f}\t{}", std::fs::metadata(&f).ok().filter(|m| m.is_file())?.mtime()))).unwrap_or_default(), admin: a.get("AccountType").and_then(|v| v.downcast_ref::<i32>().ok()) == Some(1), me: id == me })
    }).collect();
    list.sort_by_key(|u| (!u.me, u.id));
    Some(list)
}
#[derive(Clone, Debug, PartialEq)]
pub enum UserChange {
    Name(String),
    Picture(String),
    Admin(bool),
}
/// Never shown, also not in messages about errors.
#[derive(Clone, Default, PartialEq)]
pub struct Secret(pub String);
impl std::fmt::Debug for Secret {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.write_str("…")
    }
}
/// What was typed for a new user so far.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NewUser {
    pub admin: bool,
    pub name: String,
    pub login: String,
    pub password: Secret,
    pub again: Secret,
}
pub static NEW_USER: std::sync::Mutex<NewUser> = std::sync::Mutex::new(NewUser { admin: false, name: String::new(), login: String::new(), password: Secret(String::new()), again: Secret(String::new()) });

/// "Anna de Vries": annadevries, as the Mac makes it. Only what every Linux program takes.
pub fn login_for(name: &str) -> String {
    let plain = |c: char| match c { 'à'..='å' => 'a', 'ç' => 'c', 'è'..='ë' => 'e', 'ì'..='ï' => 'i', 'ñ' => 'n', 'ò'..='ö' | 'ø' => 'o', 'ù'..='ü' => 'u', 'ý' | 'ÿ' => 'y', c => c };
    let all: String = name.to_lowercase().chars().map(plain).filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-').collect();
    all.trim_start_matches(|c: char| !c.is_ascii_lowercase()).chars().take(31).collect()
}
impl NewUser {
    /// Why it can't be made yet.
    pub fn wrong(&self) -> Option<&'static str> {
        if self.login.is_empty() {
            Some("A user name is needed.")
        } else if login_for(&self.login) != self.login {
            Some("A user name has small letters, digits, “-” and “_”, begins with a letter, and is at most 31 long.")
        } else if self.password.0.is_empty() {
            Some("A password is needed. Without one nobody can log in.")
        } else if self.password != self.again {
            Some("The two passwords are not the same.")
        } else {
            None
        }
    }
}
#[link(name = "crypt")]
unsafe extern "C" {
    fn crypt_gensalt(prefix: *const std::ffi::c_char, count: std::ffi::c_ulong, random: *const std::ffi::c_char, size: std::ffi::c_int) -> *mut std::ffi::c_char;
    fn crypt(phrase: *const std::ffi::c_char, setting: *const std::ffi::c_char) -> *mut std::ffi::c_char;
}
/// As `passwd` stores it, by the way that libxcrypt thinks best. AccountsService takes nothing else.
fn hashed(password: &str) -> Option<String> {
    static ONE: std::sync::Mutex<()> = std::sync::Mutex::new(()); // both give back memory of their own
    let _one = ONE.lock().ok()?;
    let password = std::ffi::CString::new(password).ok()?;
    let text = |p: *mut std::ffi::c_char| (!p.is_null()).then(|| unsafe { std::ffi::CStr::from_ptr(p) }.to_owned());
    let salt = text(unsafe { crypt_gensalt(std::ptr::null(), 0, std::ptr::null(), 0) })?;
    // A failure begins with a star
    text(unsafe { crypt(password.as_ptr(), salt.as_ptr()) })?.into_string().ok().filter(|h| h.len() > 12 && !h.starts_with('*'))
}
pub fn add_user(new: &NewUser) -> Result<(), String> {
    if let Some(wrong) = new.wrong() {
        return Err(wrong.into());
    }
    let hash = hashed(&new.password.0).ok_or("The password could not be used.")?;
    let bus = Connection::system().map_err(said)?;
    let accounts = Proxy::new(&bus, ACCOUNTS, "/org/freedesktop/Accounts", ACCOUNTS).map_err(said)?;
    let name = if new.name.trim().is_empty() { &new.login } else { new.name.trim() };
    let path: OwnedObjectPath = super::system::asking(&accounts, "CreateUser", &(&new.login, name, new.admin as i32))?;
    let user = Proxy::new(&bus, ACCOUNTS, path, "org.freedesktop.Accounts.User").map_err(said)?;
    call(&user, "SetPassword", &(hash, "")).map_err(|e| format!("{name} was added, but has no password and can’t log in yet: {e}"))
}
/// The home folder stays.
pub fn delete_user(id: u64) -> Result<(), String> {
    let all = users().unwrap_or_default();
    match all.iter().find(|u| u.id == id) {
        Some(u) if u.me => return Err("You can’t delete yourself.".into()),
        Some(u) if u.admin && all.iter().filter(|u| u.admin).count() < 2 => return Err("This computer needs at least one administrator.".into()),
        None => return Err("This user is not there any more.".into()),
        _ => {}
    }
    let bus = Connection::system().map_err(said)?;
    call(&Proxy::new(&bus, ACCOUNTS, "/org/freedesktop/Accounts", ACCOUNTS).map_err(said)?, "DeleteUser", &(id as i64, false))
}
pub fn change_user(path: &str, change: UserChange) -> Result<(), String> {
    let bus = Connection::system().map_err(said)?;
    let user = Proxy::new(&bus, ACCOUNTS, path, "org.freedesktop.Accounts.User").map_err(said)?;
    match change {
        UserChange::Name(n) => call(&user, "SetRealName", &n.trim()),
        UserChange::Picture(f) => call(&user, "SetIconFile", &f),
        // Without anyone who may change the computer there is no way back
        UserChange::Admin(false) if users().unwrap_or_default().iter().filter(|u| u.admin).count() < 2 => Err("This computer needs at least one administrator.".into()),
        UserChange::Admin(on) => call(&user, "SetAccountType", &(on as i32)),
    }
}

// ---- Printers ----

/// Its name in CUPS, what it does now, and whether it is the default.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Printer {
    pub name: String,
    pub state: String,
    pub first: bool,
}
/// None: there is no CUPS.
pub fn printers() -> Option<Vec<Printer>> {
    let out = Command::new("lpstat").args(["-p", "-d"]).env("LC_ALL", "C").output().ok()?;
    Some(printers_from(&String::from_utf8_lossy(&out.stdout)))
}
fn printers_from(text: &str) -> Vec<Printer> {
    let first = text.lines().find_map(|l| l.strip_prefix("system default destination: ")).unwrap_or_default();
    text.lines().filter_map(|l| {
        let (name, rest) = l.strip_prefix("printer ")?.split_once(' ')?;
        let state = if rest.starts_with("is idle") { "Idle" } else if rest.starts_with("now printing") { "Printing" } else { "Paused" };
        Some(Printer { name: name.into(), state: state.into(), first: name == first })
    }).collect()
}

// ---- Keyboard layouts ----

/// "fr" and "fr(bepo)" with their names: what xkb knows. The second is the layout that a variant belongs to.
pub fn layouts() -> &'static [(String, String)] {
    static ALL: std::sync::OnceLock<Vec<(String, String)>> = std::sync::OnceLock::new();
    ALL.get_or_init(|| layouts_from(&std::fs::read_to_string("/usr/share/X11/xkb/rules/evdev.lst").unwrap_or_default()))
}
fn layouts_from(text: &str) -> Vec<(String, String)> {
    let (mut out, mut part) = (vec![], "");
    for l in text.lines() {
        if let Some(p) = l.strip_prefix("! ") {
            part = p.trim();
        } else if let Some((id, name)) = l.trim_start().split_once(' ') {
            let name = name.trim_start();
            match part {
                "layout" if id != "custom" => out.push((id.to_string(), name.to_string())),
                "variant" => out.extend(name.split_once(": ").map(|(of, n)| (format!("{of}({id})"), n.to_string()))),
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| a.1.cmp(&b.1));
    out
}
pub fn layout_name(id: &str) -> String {
    layouts().iter().find(|l| l.0 == id).map_or(id.into(), |l| l.1.clone())
}
/// From Hyprland's two lists, "us,fr" and ",bepo".
pub fn sources(layouts: &str, variants: &str) -> Vec<String> {
    let mut v = variants.split(',');
    layouts.split(',').map(str::trim).filter(|l| !l.is_empty()).map(|l| match v.next().map(str::trim) {
        Some(v) if !v.is_empty() => format!("{l}({v})"),
        _ => l.to_string(),
    }).collect()
}
/// And back.
pub fn halves(all: &[String]) -> (String, String) {
    let parts: Vec<(&str, &str)> = all.iter().map(|s| s.split_once('(').map_or((s.as_str(), ""), |(l, v)| (l, v.trim_end_matches(')')))).collect();
    (parts.iter().map(|p| p.0).collect::<Vec<_>>().join(","), parts.iter().map(|p| p.1).collect::<Vec<_>>().join(","))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_users() {
        assert_eq!((login_for("Anna de Vries"), login_for("José 2"), login_for("42 Zoë"), login_for("李")), ("annadevries".into(), "jose2".into(), "zoe".into(), String::new()));
        let mut new = NewUser { login: "anna".into(), password: Secret("a b".into()), ..Default::default() };
        assert!(new.wrong().is_some_and(|w| w.contains("same")));
        new.again = Secret("a b".into());
        assert_eq!(new.wrong(), None);
        assert!(!format!("{new:?}").contains("a b"));
        for bad in ["Anna", "4a", "a b", "a:b", "-a", ""] {
            assert!(NewUser { login: bad.into(), ..new.clone() }.wrong().is_some(), "{bad}");
        }
        let (one, two) = (hashed("a b").unwrap(), hashed("a b").unwrap());
        assert!(one != two && one.starts_with('$'));
        let again = unsafe { std::ffi::CStr::from_ptr(crypt(c"a b".as_ptr(), std::ffi::CString::new(one.clone()).unwrap().as_ptr())) };
        assert_eq!(again.to_str(), Ok(&one[..]));
    }
    fn list(all: &[&str]) -> Vec<String> {
        all.iter().map(|s| s.to_string()).collect()
    }
    #[test]
    fn language_and_region_are_apart() {
        let new = changed(list(&["LANG=en_US.UTF-8", "LC_COLLATE=C"]), "fr_FR.UTF-8", false);
        assert!(new.contains(&"LANG=fr_FR.UTF-8".into()) && new.contains(&"LC_TIME=en_US.UTF-8".into()) && new.contains(&"LC_COLLATE=C".into()), "{new:?}");
        let new = changed(new, "nl_NL.UTF-8", true);
        assert!(new.contains(&"LANG=fr_FR.UTF-8".into()) && new.contains(&"LC_TIME=nl_NL.UTF-8".into()) && !new.contains(&"LC_TIME=en_US.UTF-8".into()));
    }
    #[test]
    fn a_login_item_is_switched_off_and_on() {
        let text = "# mine\n[Desktop Entry]\nName=A\nHidden=false\n[Desktop Action x]\nHidden=true\n";
        let off = hidden(text, true);
        assert_eq!((entry(&off, "Hidden"), entry(&off, "Name")), (Some("true"), Some("A")));
        assert_eq!(hidden(&off, false), "# mine\n[Desktop Entry]\nName=A\n[Desktop Action x]\nHidden=true\n");
    }
    #[test]
    fn printers_are_read() {
        let made = printers_from("printer Office is idle.  enabled since Mon\n\tReady\nprinter Home disabled since Tue -\n\treason unknown\nsystem default destination: Office\n");
        assert_eq!(made.iter().map(|p| (p.name.as_str(), p.state.as_str(), p.first)).collect::<Vec<_>>(), [("Office", "Idle", true), ("Home", "Paused", false)]);
    }
    #[test]
    fn layouts_with_variants() {
        let all = layouts_from("! model\n  pc105           Generic\n! layout\n  us              English (US)\n  fr              French\n! variant\n  bepo            fr: French (BEPO)\n");
        assert_eq!(all.iter().map(|l| l.0.as_str()).collect::<Vec<_>>(), ["us", "fr", "fr(bepo)"]);
        let s = sources("us,fr", ",bepo");
        assert_eq!(s, ["us", "fr(bepo)"]);
        assert_eq!(halves(&s), ("us,fr".into(), ",bepo".into()));
        assert_eq!(sources("us, fr", ""), ["us", "fr"]);
    }
    #[test]
    fn sizes() {
        assert_eq!((bytes(1_500_000_000_000), bytes(23_440_000_000), bytes(5_600_000)), ("1.50 TB".into(), "23.4 GB".into(), "6 MB".into()));
    }
}
