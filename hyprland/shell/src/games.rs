//! What a window is when no desktop file has its name. Steam calls the windows of its games steam_app_NUMBER, Windows programs are called like their .exe, and others
//! have a name that is written nowhere: then their process says more.
use crate::{apps::{self, App, pictures::{self, Program}}, hypr};
use std::{collections::HashMap, env, fs, path::{Path, PathBuf}, sync::Mutex, time::{Duration, Instant}};

pub const PREFIX: &str = "steam_app_";

/// What was found once stays: it is asked for with every picture of the Dock. Nothing found stays for a while, as a window may be listed later than it is seen.
static KNOWN: Mutex<Option<HashMap<String, Result<App, Instant>>>> = Mutex::new(None);
const AGAIN: Duration = Duration::from_secs(2);

/// To be called at the start, and when the list of apps is read again.
pub fn begin(list: &mut [App]) {
    *KNOWN.lock().unwrap() = Some(HashMap::new());
    apps::unknown(look);
    // Steam gives a shortcut its own icon where it has none for the game
    for a in list.iter_mut() {
        if let Some(n) = number(a) && (a.icon.is_empty() || a.icon == "steam") && let Some(icon) = Steam::new().and_then(|s| s.icon(n)) {
            a.icon = icon;
        }
    }
}

fn look(list: &[App], class: &str) -> Option<App> {
    let known = KNOWN.lock().unwrap().as_ref().and_then(|k| k.get(class).cloned());
    match known {
        Some(Ok(a)) => return Some(a),
        Some(Err(when)) if when.elapsed() < AGAIN => return None,
        _ => {}
    }
    let found = class.strip_prefix(PREFIX).and_then(|n| n.parse().ok()).filter(|n| *n != 0).and_then(|n| game(list, n)).or_else(|| by_process(list, class));
    KNOWN.lock().unwrap().get_or_insert_default().insert(class.into(), found.clone().ok_or_else(Instant::now));
    found
}

/// Look again at once for one that wasn't found.
#[allow(dead_code)]
pub fn retry(class: &str) {
    KNOWN.lock().unwrap().get_or_insert_default().retain(|k, v| k != class || v.is_ok());
}

/// The game that a desktop file starts.
fn number(a: &App) -> Option<u32> {
    let exec = a.exec.as_deref()?;
    let rest = exec.split_once("rungameid/").or_else(|| exec.split_once("-applaunch "))?.1;
    rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

fn game(list: &[App], n: u32) -> Option<App> {
    if let Some(a) = list.iter().find(|a| !a.hidden && number(a) == Some(n)) {
        return Some(a.clone());
    }
    let steam = Steam::new()?;
    let (name, other) = steam.name(n)?;
    // One that was added by hand has a longer number for this
    let long = if other { (n as u64) << 32 | 0x200_0000 } else { n as u64 };
    let run = if steam.0.to_string_lossy().contains("/.var/app/") { "flatpak run com.valvesoftware.Steam" } else { "steam" };
    let id = format!("{PREFIX}{n}");
    Some(App { icon: steam.icon(n).unwrap_or_else(|| "applications-games".into()), id, name, exec: Some(format!("{run} steam://rungameid/{long}")), category: "Games", hidden: true, ..App::default() })
}

// ---- from the process ----

fn variable(pid: u32, name: &str) -> Option<String> {
    let all = fs::read(format!("/proc/{pid}/environ")).ok()?;
    all.split(|b| *b == 0).find_map(|v| String::from_utf8_lossy(v).strip_prefix(name)?.strip_prefix('=').map(String::from)).filter(|v| !v.is_empty())
}

fn by_process(list: &[App], class: &str) -> Option<App> {
    let pid = hypr::clients().into_iter().find(|c| c.class == class).map(|c| c.pid).filter(|p| *p != 0)?;
    let here = |what: &str| fs::read_link(format!("/proc/{pid}/{what}")).unwrap_or_default();
    let line = String::from_utf8_lossy(&fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default()).to_string();
    let windows = line.split('\0').find(|w| w.to_lowercase().ends_with(".exe")).map(|w| place(pid, w));
    // The number is also in what a game starts, such as a browser: only what lies in Steam's folders is the game
    let steams = [here("exe"), here("cwd")].iter().chain(&windows).any(|p| p.to_string_lossy().contains("/steamapps/"));
    if steams && let Some(a) = variable(pid, "SteamAppId").and_then(|n| n.parse().ok()).filter(|n| *n != 0).and_then(|n| game(list, n)) {
        return Some(a);
    }
    let shown = |a: &&App| a.exec.is_some() && !a.hidden;
    if let Some(w) = windows {
        let file = w.file_name()?.to_string_lossy().to_lowercase();
        if let Some(a) = list.iter().filter(shown).find(|a| a.exec.as_deref().is_some_and(|e| e.to_lowercase().replace("\\ ", " ").contains(&file))) {
            return Some(a.clone());
        }
        let program = Program::open(&w);
        let name = program.as_ref().and_then(|p| p.name()).unwrap_or_else(|| w.file_stem().unwrap_or_default().to_string_lossy().to_string());
        let icon = if program.is_some_and(|p| p.icon().is_some()) { w.to_string_lossy().to_string() } else { "application-x-executable".into() };
        return Some(App { id: class.into(), name, icon, ..App::default() });
    }
    // Whoever starts a program from a desktop file says which one, but its children inherit that
    if variable(pid, "GIO_LAUNCHED_DESKTOP_FILE_PID").is_some_and(|p| p == pid.to_string()) && let Some(file) = variable(pid, "GIO_LAUNCHED_DESKTOP_FILE") && let Some(a) = list.iter().find(|a| a.file == Path::new(&file)) {
        return Some(a.clone());
    }
    if let Some(image) = variable(pid, "APPIMAGE").filter(|_| here("exe").starts_with("/tmp")) && let Some(a) = list.iter().filter(shown).find(|a| a.exec.as_deref().is_some_and(|e| e.contains(&image))) {
        return Some(a.clone());
    }
    app(list, pid, "", &HashMap::new()).and_then(|(id, _)| list.iter().find(|a| a.id == id)).map(|a| {
        // `kitty --class btop` is meant to be something of its own, only without an icon
        if a.terminal { App { icon: a.icon.clone(), ..apps::nameless(class) } } else { a.clone() }
    })
}

/// The file behind a path of Windows, C:\Games\x.exe: Wine has a link for each letter.
fn place(pid: u32, path: &str) -> PathBuf {
    let slashes = path.replace('\\', "/");
    let Some((letter, rest)) = slashes.split_once(":/") else {
        return if slashes.starts_with('/') { slashes.into() } else { fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default().join(slashes) };
    };
    let prefix = variable(pid, "WINEPREFIX").map_or_else(|| home().join(".wine"), PathBuf::from);
    let straight = prefix.join("dosdevices").join(format!("{}:", letter.to_lowercase())).join(rest);
    if straight.is_file() {
        return straight;
    }
    // Steam's S: is a library, and Wine doesn't care for large and small letters. The program itself is among what the process has in memory
    let name = rest.rsplit('/').next().unwrap_or_default().to_lowercase();
    let maps = fs::read_to_string(format!("/proc/{pid}/maps")).unwrap_or_default();
    let mapped = maps.lines().filter_map(|l| Some(&l[l.find('/')?..])).find(|p| p.to_lowercase().ends_with(&format!("/{name}")));
    mapped.map_or(straight, PathBuf::from)
}

// ---- what a process may be called ----

fn link(pid: u32, what: &str) -> String {
    fs::read_link(format!("/proc/{pid}/{what}")).map_or(String::new(), |p| p.to_string_lossy().trim_end_matches(" (deleted)").to_string())
}
fn base(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}
/// "app-flatpak-org.x.App-1234.scope" in the name of its control group.
fn flatpak(cgroup: &str) -> Option<String> {
    let scope = cgroup.trim().rsplit('/').find_map(|p| p.strip_prefix("app-flatpak-"))?;
    Some(scope.trim_end_matches(".scope").rsplit_once('-')?.0.to_string())
}

/// What a process may be called, the surest first.
fn names(pid: u32, id: &str) -> Vec<String> {
    let line = fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
    let words: Vec<String> = line.split(|b| *b == 0).map(|w| String::from_utf8_lossy(w).to_string()).collect();
    let program = link(pid, "exe");
    let mut all = vec![];
    // Programs that run others: the folder of the app says more, /usr/lib/vesktop/app.asar.
    if ["electron", "python", "java", "node", "gjs", "bash", "sh", "wine"].iter().any(|r| base(&program).starts_with(r)) {
        if let Some(path) = words.iter().skip(1).find(|w| w.contains('/') && !w.starts_with('-')) {
            all.extend([base(path).split('.').next().unwrap_or_default().to_string(), path.rsplit('/').nth(1).unwrap_or_default().to_string()]);
        }
    } else {
        all.push(base(&program).to_string());
    }
    all.extend([words.first().map_or(String::new(), |w| base(w).to_string()), id.to_string()]);
    all.retain(|n| !n.is_empty() && !["lib", "bin", "app", "share", "main", "index"].contains(&n.as_str()));
    all
}

/// The app that a process belongs to. None: a helper that is not meant to be seen, such as the network icon.
pub fn app(list: &[App], pid: u32, id: &str, windows: &HashMap<u32, String>) -> Option<(String, Option<String>)> {
    let flat = flatpak(&fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default());
    let known = |a: &App| a.exec.is_some() && !a.hidden;
    let by_name = |n: &String| apps::listed(list, n).filter(known).or_else(|| list.iter().find(|a| known(a) && a.exec.as_deref().is_some_and(|e| base(e.split_whitespace().next().unwrap_or_default()) == n)).cloned());
    let found = flat.as_ref().and_then(by_name).or_else(|| windows.get(&pid).and_then(|class| apps::listed(list, class)).filter(known)).or_else(|| names(pid, id).iter().find_map(by_name));
    found.map(|a| (a.id, flat))
}

// ---- Steam ----

fn home() -> PathBuf {
    env::var("HOME").unwrap_or_default().into()
}

/// Steam's own folder.
struct Steam(PathBuf);

/// The value after a name in Valve's text files: `"name"  "Portal \"2\""`.
fn value(line: &str, key: &str) -> Option<String> {
    let rest = line.trim().strip_prefix('"')?.strip_prefix(key)?.strip_prefix('"')?.trim().strip_prefix('"')?;
    Some(rest.strip_suffix('"')?.replace("\\\"", "\"").replace("\\\\", "\\"))
}

impl Steam {
    fn new() -> Option<Self> {
        let data = env::var("XDG_DATA_HOME").ok().filter(|d| !d.is_empty()).map_or(home().join(".local/share"), PathBuf::from);
        let all = [data.join("Steam"), home().join(".steam/steam"), home().join(".var/app/com.valvesoftware.Steam/.local/share/Steam"), home().join("snap/steam/common/.local/share/Steam")];
        all.into_iter().find(|p| p.join("steamapps").is_dir()).map(Self)
    }
    fn libraries(&self) -> Vec<PathBuf> {
        let text = fs::read_to_string(self.0.join("steamapps/libraryfolders.vdf")).unwrap_or_default();
        let more = text.lines().filter_map(|l| value(l, "path")).map(PathBuf::from);
        std::iter::once(self.0.clone()).chain(more).map(|p| p.join("steamapps")).collect()
    }
    /// Name and folder of an installed game.
    fn installed(&self, n: u32) -> Option<(String, PathBuf)> {
        self.libraries().into_iter().find_map(|l| {
            let text = fs::read_to_string(l.join(format!("appmanifest_{n}.acf"))).ok()?;
            let get = |k: &str| text.lines().find_map(|t| value(t, k));
            Some((get("name")?, l.join("common").join(get("installdir")?)))
        })
    }
    /// Its name, and whether it isn't from Steam but was added by hand.
    fn name(&self, n: u32) -> Option<(String, bool)> {
        let own = self.installed(n).map(|g| g.0).or_else(|| self.info(n)?.text("name"));
        own.map(|s| (s, false)).or_else(|| Some((self.added(n)?.text("appname")?, true)))
    }
    /// What Steam's own list knows of a game: appcache/appinfo.vdf, a head for each one with its length, then names and values.
    fn info(&self, n: u32) -> Option<Values> {
        let d = fs::read(self.0.join("appcache/appinfo.vdf")).ok()?;
        let word = |at: usize| Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?));
        let (version, mut at) = (word(0)? & 0xff, 8);
        let mut names = vec![];
        if version >= 0x29 {
            let table = (word(8)? as u64 | (word(12)? as u64) << 32) as usize;
            names = d.get(table + 4..)?.split(|b| *b == 0).collect();
            at = 16;
        }
        let head = if version >= 0x28 { 60 } else { 40 };
        while let (Some(id @ 1..), Some(len)) = (word(at), word(at + 4)) {
            if id == n {
                return Values::read(d.get(at + 8 + head..at + 8 + len as usize)?, &names);
            }
            at += 8 + len as usize;
        }
        None
    }
    fn added(&self, n: u32) -> Option<Values> {
        fs::read_dir(self.0.join("userdata")).ok()?.flatten().find_map(|u| {
            let all = Values::read(&fs::read(u.path().join("config/shortcuts.vdf")).ok()?, &[])?;
            // shortcuts / 0 / appid
            let which = all.0.iter().find(|(k, v)| k.ends_with("/appid") && *v == n.to_string())?.0.trim_end_matches("appid").to_string();
            Some(Values(all.0.into_iter().filter_map(|(k, v)| Some((k.strip_prefix(&which)?.to_string(), v))).collect()))
        })
    }
    /// The best picture of a game: its Windows program often has a large icon, Steam's own is only 32 wide.
    fn icon(&self, n: u32) -> Option<String> {
        let mut all: Vec<PathBuf> = vec![];
        for size in [256, 192, 128, 96, 64, 48, 32] {
            let folder = apps::data_home().join(format!("icons/hicolor/{size}x{size}/apps"));
            all.push(folder.join(format!("{PREFIX}{n}.png").replace("app", "icon")));
        }
        if let Some(i) = self.info(n) {
            let named = |k: &str| i.text(k).filter(|h| !h.is_empty());
            all.extend(named("clienticon").map(|h| self.0.join(format!("steam/games/{h}.ico"))));
            if let Some((_, folder)) = self.installed(n) {
                let programs = i.0.iter().filter(|(k, v)| k.contains("/launch/") && k.ends_with("/executable") && v.to_lowercase().ends_with(".exe"));
                all.extend(programs.map(|(_, v)| folder.join(v.replace('\\', "/"))));
                // Where Unity keeps it on Linux
                all.extend(fs::read_dir(&folder).into_iter().flatten().flatten().map(|f| f.path().join("Resources/UnityPlayer.png")));
            }
            all.extend(named("icon").map(|h| self.0.join(format!("appcache/librarycache/{n}/{h}.jpg"))));
        }
        if let Some(a) = self.added(n) {
            all.extend([a.text("icon"), a.text("exe")].into_iter().flatten().map(|p| PathBuf::from(p.trim_matches('"'))));
        }
        let (mut best, mut most) = (None, 0);
        for p in all.into_iter().filter(|p| p.is_file()) {
            let w = pictures::width(&p);
            if w > most {
                (best, most) = (Some(p), w);
            }
        }
        best.map(|p| p.to_string_lossy().to_string())
    }
}

/// Valve's binary form, flat: "appinfo/common/name", and its value. Names are compared in small letters, as Steam does.
struct Values(Vec<(String, String)>);
impl Values {
    /// `names`: newer files have a table of them, and numbers in their place.
    fn read(d: &[u8], names: &[&[u8]]) -> Option<Self> {
        let (mut at, mut path, mut out) = (0, vec![], vec![]);
        fn text<'a>(d: &'a [u8], at: &mut usize) -> Option<&'a [u8]> {
            let end = *at + d.get(*at..)?.iter().position(|b| *b == 0)?;
            let t = &d[*at..end];
            *at = end + 1;
            Some(t)
        }
        while let Some(kind) = d.get(at).copied() {
            at += 1;
            if kind == 8 {
                if path.pop().is_none() {
                    break;
                }
                continue;
            }
            let name = if names.is_empty() { text(d, &mut at)? } else {
                at += 4;
                names.get(u32::from_le_bytes(d.get(at - 4..at)?.try_into().ok()?) as usize)?
            };
            let name = String::from_utf8_lossy(name).to_lowercase();
            let value = match kind {
                0 => {
                    path.push(name);
                    continue;
                }
                1 => String::from_utf8_lossy(text(d, &mut at)?).to_string(),
                2..=4 | 6 => { at += 4; u32::from_le_bytes(d.get(at - 4..at)?.try_into().ok()?).to_string() }
                7 | 10 => { at += 8; u64::from_le_bytes(d.get(at - 8..at)?.try_into().ok()?).to_string() }
                _ => return None,
            };
            out.push((path.iter().chain([&name]).fold(String::new(), |all, p| if all.is_empty() { p.clone() } else { all + "/" + p }), value));
        }
        Some(Self(out))
    }
    /// The value with this name, that of a game's "common" part before others.
    fn text(&self, key: &str) -> Option<String> {
        let common = format!("appinfo/common/{key}");
        self.0.iter().find(|(k, _)| *k == common || k == key).map(|v| v.1.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flatpaks() {
        assert_eq!(flatpak("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-com.x.Some_App-12345.scope\n").as_deref(), Some("com.x.Some_App"));
        assert_eq!(flatpak("0::/user.slice/session-2.scope"), None);
    }
    #[test]
    fn valves_files() {
        assert_eq!(value("\t\"name\"\t\t\"Portal \\\"2\\\"\"", "name"), Some("Portal \"2\"".into()));
        assert_eq!(value("\t\"path\"\t\t\"/mnt/Program Files (x86)/Steam\"", "path"), Some("/mnt/Program Files (x86)/Steam".into()));
        let d = b"\0shortcuts\0\x000\0\x02appid\0\x07\0\0\x80\x01AppName\0My game\0\x08\x08\x08";
        let v = Values::read(d, &[]).unwrap();
        assert_eq!(v.0, [("shortcuts/0/appid".to_string(), "2147483655".to_string()), ("shortcuts/0/appname".into(), "My game".into())]);
        (0..d.len()).for_each(|n| drop(Values::read(&d[..n], &[])));
        let a = |exec: &str| number(&App { exec: Some(exec.into()), ..App::default() });
        assert_eq!((a("steam steam://rungameid/1623730"), a("steam -applaunch 620 -novid"), a("steam")), (Some(1623730), Some(620), None));
    }
}
