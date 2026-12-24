//! Desktop files and icons.
#[path = "pictures.rs"]
#[allow(dead_code)] // not every program looks into others
pub mod pictures;

use cairo::ImageSurface;
use std::{collections::{HashMap, HashSet}, env, fs, path::{Path, PathBuf}, process::Command};

#[derive(Clone, Debug, Default)]
pub struct App {
    pub id: String,
    pub name: String,
    pub icon: String,
    pub exec: Option<String>,
    /// Name and command of the actions in the desktop file, such as "New Private Window".
    pub actions: Vec<(String, String)>,
    pub file: PathBuf,
    /// Not meant for lists of apps.
    pub hidden: bool,
    /// The main category of the freedesktop menu, under the name the App Store has for it.
    pub category: &'static str,
    pub wm_class: String,
    /// It shows other programs, whose windows it can give a name of their own.
    pub terminal: bool,
}

pub fn data_home() -> PathBuf {
    env::var("XDG_DATA_HOME").ok().filter(|d| !d.is_empty()).map_or(PathBuf::from(env::var("HOME").unwrap_or_default()).join(".local/share"), PathBuf::from)
}

fn data_dirs() -> Vec<PathBuf> {
    let shared = env::var("XDG_DATA_DIRS").unwrap_or("/usr/local/share:/usr/share".into());
    std::iter::once(data_home()).chain(shared.split(':').filter(|d| !d.is_empty()).map(PathBuf::from)).collect()
}

fn parse(id: String, text: &str) -> App {
    let mut app = App { id, ..Default::default() };
    let mut terminal = false;
    let mut group = "";
    for line in text.lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[') {
            group = name.trim_end_matches(']');
            if group.starts_with("Desktop Action ") {
                app.actions.push(Default::default());
            }
            continue;
        }
        let Some((key, value)) = line.split_once('=').map(|(k, v)| (k.trim(), v.trim().to_string())) else { continue };
        match (group, key) {
            ("Desktop Entry", "Name") => app.name = value,
            ("Desktop Entry", "Icon") => app.icon = value,
            ("Desktop Entry", "Exec") => app.exec = Some(command(&value)),
            ("Desktop Entry", "StartupWMClass") => app.wm_class = value,
            ("Desktop Entry", "Categories") => (app.category, app.terminal) = (category(&value), value.split(';').any(|c| c == "TerminalEmulator")),
            ("Desktop Entry", "Terminal") => terminal = value == "true",
            ("Desktop Entry", "NoDisplay" | "Hidden") => app.hidden |= value == "true",
            (g, "Name") if g.starts_with("Desktop Action ") => app.actions.last_mut().into_iter().for_each(|a| a.0 = value.clone()),
            (g, "Exec") if g.starts_with("Desktop Action ") => app.actions.last_mut().into_iter().for_each(|a| a.1 = command(&value)),
            _ => {}
        }
    }
    app.actions.retain(|(name, exec)| !name.is_empty() && !exec.is_empty());
    if terminal {
        app.exec = app.exec.map(|e| format!("${{TERMINAL:-xterm}} -e {e}"));
    }
    app
}

fn category(all: &str) -> &'static str {
    // The more telling ones first: a browser is also "Network", a game may also be a "Utility".
    const NAMES: [(&str, &str); 15] = [
        ("Game", "Games"), ("Development", "Developer Tools"), ("InstantMessaging", "Social Networking"), ("Chat", "Social Networking"), ("Education", "Education"), ("Science", "Education"),
        ("Graphics", "Graphics & Design"), ("Music", "Music"), ("Video", "Entertainment"), ("AudioVideo", "Entertainment"), ("Office", "Productivity"), ("Network", "Productivity"),
        ("Settings", "Utilities"), ("System", "Utilities"), ("Utility", "Utilities"),
    ];
    NAMES.iter().find(|(c, _)| all.split(';').any(|a| a == *c)).map_or("Other", |n| n.1)
}

/// The Dock's tile for the view of all apps.
pub const BROWSER: &str = "liquidnix-apps";

/// %f, %U and so on stand for files to open: there are none. %% is a percent sign.
fn command(exec: &str) -> String {
    let mut command = String::new();
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            '%' => command.extend(chars.next().filter(|&c| c == '%')),
            c => command.push(c),
        }
    }
    command
}

pub fn load_apps() -> Vec<App> {
    let this = program().to_string_lossy().to_string();
    let mut apps = vec![App { id: BROWSER.into(), name: "Apps".into(), icon: "Apps".into(), exec: Some(format!("{} msg apps", shell_quote(&this))), hidden: true, ..Default::default() }];
    for dir in data_dirs() {
        let Ok(files) = fs::read_dir(dir.join("applications")) else { continue };
        for path in files.flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "desktop")) {
            let id = path.file_stem().unwrap_or_default().to_string_lossy().to_string();
            if !apps.iter().any(|a| a.id == id) && let Ok(text) = fs::read_to_string(&path) {
                apps.push(App { file: path, ..parse(id, &text) });
            }
        }
    }
    apps
}

/// What to ask about a window that no desktop file has a name for (games.rs). Only programs that see windows have it.
static UNKNOWN: std::sync::OnceLock<fn(&[App], &str) -> Option<App>> = std::sync::OnceLock::new();
#[allow(dead_code)]
pub fn unknown(look: fn(&[App], &str) -> Option<App>) {
    let _ = UNKNOWN.set(look);
}

/// The name of the program that an app starts: not that of a helper, which starts many.
fn starts(app: &App) -> Option<&str> {
    let exec = app.exec.as_deref().filter(|e| !e.contains("steam://") && !e.contains("${TERMINAL"))?;
    let exec = exec.trim_start();
    // A path in quotes may have spaces
    let first = match exec.strip_prefix('"') { Some(e) => e.split('"').next(), None => exec.split_whitespace().find(|w| *w != "env" && !w.contains('=')) }?;
    let name = first.rsplit('/').next()?;
    let name = name.strip_suffix(".AppImage").or_else(|| name.strip_suffix(".sh")).unwrap_or(name);
    const HELPERS: [&str; 17] = ["flatpak", "snap", "sh", "bash", "python", "python3", "java", "electron", "wine", "steam", "gtk-launch", "xdg-open", "uwsm", "setsid", "gio", "node", "gjs"];
    (!name.is_empty() && !HELPERS.contains(&name)).then_some(name)
}

/// "Gimp-2.10" and "gimp", "Google-chrome" and "Google Chrome": letters and digits only, without a version at the end. "Portal2" is not "Portal".
fn plain(s: &str) -> String {
    let s = s.rsplit_once(['-', '_', ' ']).filter(|(_, v)| !v.is_empty() && v.chars().all(|c| c.is_ascii_digit() || c == '.')).map_or(s, |r| r.0);
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

/// The app with this Wayland app id, X11 class or desktop file name; one that nothing is known of gets just its id.
pub fn find(apps: &[App], id: &str) -> App {
    listed(apps, id).or_else(|| UNKNOWN.get().filter(|_| !id.is_empty())?(apps, id)).unwrap_or_else(|| nameless(id))
}
/// The same only among the desktop files, for those that `find` asks about the rest: it would ask them again without an end.
pub fn listed(apps: &[App], id: &str) -> Option<App> {
    // A window of the Finder with a title bar of its own kind
    let id = if matches!(id, "liquidnix-finder-info" | "liquidnix-finder-look") { "liquidnix-finder" } else { id };
    let same = |s: &str| !s.is_empty() && s.eq_ignore_ascii_case(id);
    // org.kde.dolphin: the last part, if it says something
    let last = |s: &str| s.rsplit_once('.').map(|(_, l)| l.to_string()).filter(|l| l.len() > 2 && !["desktop", "app", "client", "bin", "exe", "main", "x86_64"].contains(&l.to_lowercase().as_str()));
    let short = last(id).filter(|_| id.matches('.').count() > 1);
    let bare = plain(id);
    // The surest first. An app that is meant to be seen comes before a helper with the same class, such as the one that only opens links
    let bare_entry = |a: &App| a.hidden && a.icon.is_empty(); // a helper that says nothing about itself
    let tests: [&dyn Fn(&App) -> bool; 10] = [
        &|a| a.id == id && !bare_entry(a),
        &|a| !a.hidden && same(&a.wm_class),
        &|a| same(&a.id) && !bare_entry(a),
        &|a| same(&a.wm_class) && !bare_entry(a),
        &|a| a.wm_class.is_empty() && last(&a.id).is_some_and(|l| same(&l)),
        &|a| !a.hidden && starts(a).is_some_and(same),
        &|a| short.as_deref().is_some_and(|s| a.id.eq_ignore_ascii_case(s) || (!a.hidden && (a.wm_class.eq_ignore_ascii_case(s) || starts(a).is_some_and(|n| n.eq_ignore_ascii_case(s))))),
        &|a| !a.hidden && bare.len() > 2 && [&a.id, &a.wm_class, if a.wm_class.is_empty() { &a.name } else { &a.id }].iter().any(|s| plain(s) == bare),
        &|a| !a.hidden && bare.len() > 2 && starts(a).is_some_and(|n| plain(n) == bare),
        &|a| same(&a.id) || same(&a.wm_class),
    ];
    if id.is_empty() { None } else { tests.iter().find_map(|t| apps.iter().find(|a| t(a))).cloned() }
}
/// An app that only its window tells of: org.foo.thing is "Thing".
pub fn nameless(id: &str) -> App {
    let name = if id.matches('.').count() > 1 { id.rsplit('.').next().unwrap_or(id) } else { id.strip_suffix(".exe").unwrap_or(id) };
    let name = name.chars().next().map_or(String::new(), |c| c.to_uppercase().chain(name.chars().skip(1)).collect());
    App { id: id.into(), name, icon: id.into(), ..Default::default() }
}

/// When the folders of desktop files last changed: something was installed or removed.
#[allow(dead_code)] // for programs that stay
pub fn stamp() -> Vec<Option<std::time::SystemTime>> {
    let made = glass_dir().join("index"); // and flat icons were converted
    data_dirs().into_iter().map(|d| d.join("applications")).chain([made]).map(|d| fs::metadata(d).and_then(|m| m.modified()).ok()).collect()
}

pub fn launch(app: &App) {
    if let Some(exec) = &app.exec {
        spawn(exec);
    }
}

fn state_dir() -> PathBuf {
    env::var("XDG_STATE_HOME").ok().filter(|d| !d.is_empty()).map_or(PathBuf::from(env::var("HOME").unwrap_or_default()).join(".local/state"), PathBuf::from)
}
fn launches() -> PathBuf {
    state_dir().join("liquidnix/launches")
}

/// "3 firefox" and "3 firefox.desktop", the second being what rofi keeps.
fn counts(text: &str) -> impl Iterator<Item = (u32, &str)> {
    text.lines().filter_map(|l| l.trim().split_once(' ')).filter_map(|(n, id)| Some((n.parse().ok()?, id.trim_end_matches(".desktop"))))
}

/// One more start of this app, for the suggestions.
pub fn count_launch(id: &str) {
    let file = launches();
    let old = fs::read_to_string(&file).unwrap_or_default();
    let mut all: Vec<(u32, &str)> = counts(&old).collect();
    match all.iter_mut().find(|a| a.1 == id) {
        Some(a) => a.0 += 1,
        None => all.push((1, id)),
    }
    let text: String = all.iter().map(|(n, id)| format!("{n} {id}\n")).collect();
    let new = file.with_extension("new");
    let result = fs::create_dir_all(file.parent().unwrap_or(Path::new("/"))).and_then(|_| fs::write(&new, text)).and_then(|_| fs::rename(&new, &file));
    if let Err(e) = result {
        eprintln!("liquidnix-shell: can't remember what was started: {e}");
    }
}

/// The apps that were started most, here or with rofi.
pub fn suggested(apps: &[App], most: usize) -> Vec<&App> {
    let rofi = env::var("XDG_CACHE_HOME").ok().filter(|d| !d.is_empty()).map_or(PathBuf::from(env::var("HOME").unwrap_or_default()).join(".cache"), PathBuf::from).join("rofi3.druncache");
    let texts = [launches(), rofi].map(|f| fs::read_to_string(f).unwrap_or_default());
    let mut sums: HashMap<&str, u32> = HashMap::new();
    texts.iter().flat_map(|t| counts(t)).for_each(|(n, id)| *sums.entry(id).or_default() += n);
    let mut found: Vec<(&App, u32)> = apps.iter().filter(|a| !a.hidden && a.exec.is_some()).filter_map(|a| Some((a, *sums.get(a.id.as_str())?))).collect();
    found.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
    found.into_iter().map(|f| f.0).take(most).collect()
}

/// New versions of everything, in a terminal: it asks, and for the password too.
pub const UPDATE: &str = "exec ${TERMINAL:-kitty} sh -c 'if command -v paru >/dev/null; then paru; elif command -v yay >/dev/null; then yay; else sudo pacman -Syu; fi; echo; echo Press Return to close; read -r _'";

/// The newest LiquidNix.
#[allow(dead_code)] // for Settings
pub const UPDATE_OURS: &str = "exec ${TERMINAL:-kitty} sh -c 'liquidnix update; echo; echo Press Return to close; read -r _'";

/// Runs a shell command on its own: it survives this program.
pub fn spawn(command: &str) {
    let result = Command::new("setsid").args(["-f", "sh", "-c", command]).stdout(std::process::Stdio::null()).status();
    if let Err(e) = result {
        eprintln!("liquidnix-shell: {command}: {e}");
    }
}

/// One of the Mac's sounds, for effects: without Apple's file there is silence.
pub fn play(name: &str) {
    if crate::settings::on("sound.effects") {
        sound(name);
    }
}
/// Whatever the setting for effects is.
pub fn sound(name: &str) {
    let file = crate::assets::path(Path::new("sounds").join(name));
    if file.is_file() {
        spawn(&format!("exec pw-play --media-role=Notification {}", shell_quote(&file.to_string_lossy())));
    }
}

/// The sounds that the Finder plays: things went to the Trash, it was emptied, a copy is finished. Its numbers 14, 13 and 1 in the Mac's table.
#[allow(dead_code)] // each program plays some of them
pub const TRASHED: &str = "move to trash.aif";
#[allow(dead_code)]
pub const EMPTIED: &str = "empty trash.aif";
#[allow(dead_code)]
pub const COPIED: &str = "Volume Mount.aif";

/// The sound for attention, which people choose.
#[allow(dead_code)]
pub fn alert() {
    let name = crate::settings::text("sound.alert");
    if name != "None" {
        sound(&format!("{name}.aiff"));
    }
}

/// Until December 2026 all of this was called macosui. What someone has set then is copied once, so that the old files stay as they were; names of our programs in
/// them are changed. Several programs may do this at the same moment.
pub fn take_over() {
    let state = state_dir();
    let config = config_dir();
    for (folder, name) in [(&config, "settings.json"), (&config, "dock"), (&config, "finder.json"), (&state, "launches")] {
        let (old, new) = (folder.join("macosui").join(name), folder.join("liquidnix").join(name));
        if new.exists() {
            continue;
        }
        let Ok(text) = fs::read_to_string(&old) else { continue };
        let part = new.with_file_name(format!(".{name}.{}", std::process::id()));
        let done = fs::create_dir_all(folder.join("liquidnix")).and_then(|_| fs::write(&part, new_names(&text))).and_then(|_| fs::hard_link(&part, &new));
        let _ = fs::remove_file(&part);
        if let Err(e) = done.or_else(|e| if new.exists() { Ok(()) } else { Err(e) }) {
            eprintln!("liquidnix: {} was not taken over: {e}", old.display());
        }
    }
}
/// Only programs: a path into ~/.local/share/macosui is still right.
fn new_names(text: &str) -> String {
    let mut text = text.replace("hyprctl macosui ", "hyprctl liquidnix ");
    for name in ["apps", "shell", "settings", "finder", "ask", "lock", "login", "about", "welcome"] {
        text = text.replace(&format!("macosui-{name}"), &format!("liquidnix-{name}"));
    }
    text
}

/// Where this program is. After an update the file of a running one is gone, and Linux says "/usr/bin/x (deleted)": then it is the new one in the same place.
pub fn program() -> PathBuf {
    env::current_exe().map_or("liquidnix-shell".into(), still_there)
}
fn still_there(path: PathBuf) -> PathBuf {
    match path.to_str().and_then(|p| p.strip_suffix(" (deleted)")) {
        Some(place) if !path.exists() => place.into(),
        _ => path,
    }
}

/// This program, for a shell.
pub fn own_program() -> String {
    shell_quote(&program().to_string_lossy())
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

pub fn config_dir() -> PathBuf {
    env::var("XDG_CONFIG_HOME").ok().filter(|d| !d.is_empty()).map_or(PathBuf::from(env::var("HOME").unwrap_or_default()).join(".config"), PathBuf::from)
}

/// The apps to keep in the Dock, once they were changed with the mouse.
pub fn pins() -> Option<Vec<String>> {
    let text = fs::read_to_string(config_dir().join("liquidnix/dock")).ok()?;
    Some(text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect())
}

pub fn save_pins(apps: &[String]) {
    let dir = config_dir().join("liquidnix");
    let text: String = apps.iter().map(|a| format!("{a}\n")).collect();
    // The new file replaces the old one in one step, so a crash can't leave half of it.
    let result = fs::create_dir_all(&dir).and_then(|_| fs::write(dir.join("dock.new"), text)).and_then(|_| fs::rename(dir.join("dock.new"), dir.join("dock")));
    if let Err(e) = result {
        eprintln!("liquidnix-shell: can't remember the Dock's apps: {e}");
    }
}

fn login_file(app: &App) -> PathBuf {
    config_dir().join("autostart").join(format!("{}.desktop", app.id))
}

/// XDG autostart, which systemd, uwsm and most sessions run.
pub fn at_login(app: &App) -> bool {
    login_file(app).exists()
}

pub fn set_at_login(app: &App, on: bool) {
    let file = login_file(app);
    let result = if on {
        fs::create_dir_all(config_dir().join("autostart")).and_then(|_| fs::copy(&app.file, &file).map(|_| ()))
    } else {
        fs::remove_file(&file)
    };
    if let Err(e) = result {
        eprintln!("liquidnix-shell: {}: {e}", file.display());
    }
}

/// Files this app opened lately, from the list that GTK and KDE apps share.
pub fn recent_files(app: &App, most: usize) -> Vec<PathBuf> {
    let list = data_home().join("recently-used.xbel");
    let program = |exec: &str| exec.split_whitespace().next().and_then(|p| p.rsplit('/').next()).unwrap_or_default().to_string();
    let Some(mine) = app.exec.as_deref().map(program) else { return vec![] };
    recent(&fs::read_to_string(list).unwrap_or_default(), &mine, most)
}

fn recent(xbel: &str, program: &str, most: usize) -> Vec<PathBuf> {
    let attribute = |text: &str, name: &str| text.split_once(&format!(" {name}=\"")).and_then(|(_, r)| r.split_once('"')).map(|(v, _)| v.to_string());
    let mut found: Vec<(String, PathBuf)> = vec![];
    for mark in xbel.split("<bookmark ").skip(1) {
        let mark = format!(" {mark}");
        let uses = mark.split("<bookmark:application ").skip(1).any(|a| {
            let exec = attribute(&format!(" {a}"), "exec").unwrap_or_default().replace("&apos;", "");
            exec.split_whitespace().next().and_then(|p| p.rsplit('/').next()) == Some(program)
        });
        let path = attribute(&mark, "href").and_then(|h| h.strip_prefix("file://").map(unescape));
        if let (true, Some(path)) = (uses, path) {
            found.push((attribute(&mark, "modified").unwrap_or_default(), path.into()));
        }
    }
    found.sort_by(|a, b| b.0.cmp(&a.0));
    found.into_iter().map(|(_, p)| p).filter(|p| cfg!(test) || p.is_file()).take(most).collect()
}

fn unescape(uri: &str) -> String {
    let (uri, mut out) = (uri.replace("&amp;", "&").replace("&apos;", "'"), vec![]);
    let mut bytes = uri.bytes();
    while let Some(b) = bytes.next() {
        let hex = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16)).unwrap_or(0) as u8;
        out.push(if b == b'%' { hex(bytes.next()) * 16 + hex(bytes.next()) } else { b });
    }
    String::from_utf8_lossy(&out).into()
}

/// Desktop file of the app that opens folders.
pub fn file_manager() -> String {
    let out = Command::new("xdg-mime").args(["query", "default", "inode/directory"]).output();
    out.map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".desktop").to_string()).unwrap_or_default()
}

/// The largest file for every icon name in one theme.
fn index(root: &Path, files: &mut HashMap<String, (u32, PathBuf)>, folder_size: u32, depth: u32) {
    let Ok(entries) = fs::read_dir(root) else { return };
    for path in entries.flatten().map(|e| e.path()) {
        let name = path.file_name().unwrap_or_default().to_string_lossy().to_string();
        if path.is_dir() {
            if depth < 4 && name != "symbolic" {
                let (base, factor) = name.split_once('@').map_or((name.as_str(), 1), |(b, f)| (b, f.trim_end_matches('x').parse().unwrap_or(1)));
                let size = if base == "scalable" { Some(1024) } else { base.split('x').next().and_then(|n| n.parse::<u32>().ok()).map(|n| n * factor) };
                index(&path, files, size.unwrap_or(folder_size), depth + 1);
            }
        } else if let Some((stem, "svg" | "png")) = name.rsplit_once('.') {
            let best = files.entry(stem.to_string()).or_insert((0, PathBuf::new()));
            if folder_size > best.0 {
                *best = (folder_size, path);
            }
        }
    }
}

/// An icon that another thread made: the sizes as width and pixels, and whether it fills its box.
pub type Warm = (String, Vec<(i32, Vec<u8>)>, bool);

pub struct Icons {
    themes: Themes,
    loaded: HashMap<String, Vec<ImageSurface>>,
    /// Icons without the empty margin that the Mac's have, 100 of 1024 on every side.
    full: HashSet<String>,
    /// Those that only have the sizes up to `limit`.
    small: HashSet<String>,
    /// Enough for `LARGEST` on the display with the most pixels a point so far.
    limit: i32,
}

const FULL: i32 = 256;
/// Points of an icon in the view of all apps, where a full set of every icon would take eight times the memory.
const LARGEST: f64 = 75.;

/// The width of one of the sizes of an icon, the largest first.
fn width(i: usize) -> i32 {
    (FULL as f64 * 0.5f64.powf(i as f64 / 4.)).round() as i32
}
/// The smallest of them that needn't be enlarged.
fn limit(scale: f64) -> i32 {
    (0..16).map(width).take_while(|w| *w as f64 >= LARGEST * scale).last().unwrap_or(FULL)
}

/// Where the icons of each theme are. Looking takes a while, so it can be done on another thread.
#[derive(Default)]
pub struct Themes {
    all: Vec<HashMap<String, (u32, PathBuf)>>,
    /// The flat ones that were put on macOS's tile, by the name in the desktop file.
    glass: HashMap<String, PathBuf>,
}

/// Where glass_icon.rs puts the icons it makes.
pub fn glass_dir() -> PathBuf {
    data_home().join("liquidnix/glass-icons")
}
/// The file for an icon, without its end: some are given by their whole path.
pub fn glass_name(icon: &str) -> String {
    icon.replace('%', "%25").replace('/', "%2F")
}
fn glass() -> HashMap<String, PathBuf> {
    if !crate::settings::on("icons.glass") {
        return HashMap::new();
    }
    let kept = crate::settings::text("icons.original");
    let files = fs::read_dir(glass_dir()).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|e| e == "png"));
    files.filter_map(|p| Some((p.file_stem()?.to_str()?.replace("%2F", "/").replace("%25", "%"), p))).filter(|(name, _)| !kept.lines().any(|k| k == name)).collect()
}

impl Icons {
    pub fn new(theme: Option<&str>) -> Self {
        Self::of(Self::look(theme))
    }
    pub fn of(themes: Themes) -> Self {
        Self { themes, loaded: HashMap::new(), full: HashSet::new(), small: HashSet::new(), limit: limit(1.) }
    }
    pub fn look(theme: Option<&str>) -> Themes {
        let mut roots: Vec<PathBuf> = vec![PathBuf::from(env::var("HOME").unwrap_or_default()).join(".icons")];
        roots.extend(data_dirs().into_iter().map(|d| d.join("icons")));
        roots.extend(crate::assets::all("icons")); // the Mac's own icons, if they were imported
        let themes = ["macos"].into_iter().chain(theme).chain(["hicolor", "Adwaita", "AdwaitaLegacy", "breeze"]).map(|theme| {
            let mut files = HashMap::new();
            roots.iter().for_each(|r| index(&r.join(theme), &mut files, 1, 0));
            files
        });
        Themes { all: themes.collect(), glass: glass() }
    }

    fn path(&self, name: &str) -> Option<PathBuf> {
        match (self.themes.glass.get(name), name.strip_prefix("original:")) {
            (Some(p), _) => Some(p.clone()),
            (_, name_) => self.original(name_.unwrap_or(name)),
        }
    }
    /// Without the ones that were made from it.
    pub fn original(&self, name: &str) -> Option<PathBuf> {
        if name.starts_with('/') {
            // A file that is gone may still be in a theme under its name
            let file = Path::new(name);
            return if file.is_file() { Some(name.into()) } else { self.original(&file.file_stem()?.to_string_lossy()) };
        }
        // Some say "nso.svg", which the rules don't allow
        let name = name.rsplit_once('.').filter(|(_, e)| ["png", "svg", "xpm"].contains(e)).map_or(name, |n| n.0);
        let own = self.themes.all.iter().skip(1).find_map(|t| t.get(name)).filter(|_| self.themes.all.first().and_then(|t| t.get(name)).is_some_and(|(_, p)| stands_in(name, p)));
        let theme = own.or_else(|| self.themes.all.iter().find_map(|t| t.get(name))).map(|(_, p)| p.clone());
        let theme = theme.or_else(|| self.themes.all.iter().find_map(|t| t.get("applications-other").map(|(_, p)| p.clone())).filter(|_| name == "Apps")); // without the Mac's icons
        theme.or_else(|| {
            let loose = data_dirs().into_iter().flat_map(|d| [d.join("pixmaps"), d.join("icons")]);
            loose.flat_map(|d| ["svg", "png", "xpm", "ico"].map(|e| d.join(format!("{name}.{e}")))).find(|p| p.is_file())
        })
    }

    /// An icon for the bar's tray, and whether it is only a shape, to be drawn in the colour of the text. None: there is no such icon.
    pub fn tray(&mut self, name: &str) -> Option<(Vec<ImageSurface>, bool)> {
        let shape = name.trim_end_matches(".svg").ends_with("-symbolic");
        let key = match self.original(name).or_else(|| symbolic(name)) {
            Some(p) => p.to_string_lossy().to_string(),
            None => name.rsplit_once('-').and_then(|(n, _)| self.original(n))?.to_string_lossy().to_string(), // as the rules for icon names have it
        };
        self.load([key.as_str()].into_iter());
        let sizes = self.get(&key).to_vec();
        (!sizes.is_empty()).then_some((sizes, shape))
    }

    /// Makes icons on another thread, one after the other, for a view that will need many: only the sizes up to `limit`.
    pub fn warm<'a>(&self, names: impl Iterator<Item = &'a str>, done: impl Fn(Warm) -> bool + Send + 'static) {
        let limit = self.limit;
        let mut seen = HashSet::new();
        let new: Vec<(String, PathBuf)> = names.filter(|n| !self.loaded.contains_key(*n) && seen.insert(n.to_string())).filter_map(|n| Some((n.to_string(), self.path(n).or_else(|| self.path("application-x-executable"))?))).collect();
        std::thread::spawn(move || {
            for (name, path) in new {
                let Some(mut sizes) = pictures::png(&path).and_then(|p| sizes(&p).ok()) else { continue };
                let full = sizes.iter_mut().find(|s| s.width() == 128).is_some_and(fills);
                sizes.retain(|s| s.width() <= limit);
                let raw = sizes.into_iter().filter_map(|mut s| Some((s.width(), s.data().ok()?.to_vec()))).collect();
                if !done((name, raw, full)) {
                    return;
                }
            }
        });
    }
    pub fn warmed(&mut self, (name, raw, full): Warm) {
        if self.loaded.contains_key(&name) || raw.first().is_none_or(|r| r.0 < self.limit) {
            return;
        }
        let sizes = raw.into_iter().filter_map(|(w, data)| ImageSurface::create_for_data(data, cairo::Format::ARgb32, w, w, w * 4).ok()).collect();
        self.loaded.insert(name.clone(), sizes);
        self.small.insert(name.clone());
        if full {
            self.full.insert(name);
        }
    }

    /// Other themes, or the same with new icons in them.
    #[allow(dead_code)]
    pub fn renew(&mut self, themes: Themes) {
        *self = Self { themes, limit: self.limit, ..Self::of(Themes::default()) };
    }
    /// The file of an icon.
    #[allow(dead_code)]
    pub fn file(&self, name: &str) -> Option<PathBuf> {
        self.path(name)
    }

    /// For a display with this scale: what is too small for it is loaded again when it is needed. True if there was a smaller limit.
    pub fn fit(&mut self, scale: f64) -> bool {
        let new = limit(scale);
        if new <= self.limit {
            return false;
        }
        self.limit = new;
        self.small.drain().for_each(|n| drop(self.loaded.remove(&n)));
        true
    }

    /// Loads several icons at the same time, for places where `limit` is enough.
    pub fn load_small<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let missing: Vec<&str> = names.filter(|n| !self.loaded.contains_key(*n)).collect();
        self.load(missing.into_iter());
    }

    /// Loads several icons at the same time.
    pub fn load<'a>(&mut self, names: impl Iterator<Item = &'a str>) {
        let mut new: Vec<&str> = names.filter(|n| !self.loaded.contains_key(*n) || self.small.contains(*n)).collect();
        new.sort();
        new.dedup();
        let paths: Vec<Option<PathBuf>> = new.iter().map(|n| self.path(n).or_else(|| self.path("application-x-executable"))).collect();
        let pngs: Vec<Option<Vec<u8>>> = std::thread::scope(|s| {
            let threads: Vec<_> = paths.iter().map(|p| s.spawn(|| pictures::png(p.as_ref()?))).collect();
            threads.into_iter().map(|t| t.join().ok().flatten()).collect()
        });
        for (name, png) in new.into_iter().zip(pngs) {
            let mut sizes = png.and_then(|p| sizes(&p).ok()).unwrap_or_default();
            if sizes.iter_mut().find(|s| s.width() == 128).is_some_and(fills) {
                self.full.insert(name.into());
            }
            if sizes.is_empty() {
                eprintln!("liquidnix-shell: no icon {name}");
            }
            self.small.remove(name);
            self.loaded.insert(name.into(), sizes);
        }
    }

    /// Whether the first theme, the Mac's own, has this one.
    #[allow(dead_code)] // for the Finder
    pub fn mac(&self, name: &str) -> bool {
        self.themes.all.first().is_some_and(|t| t.contains_key(name))
    }

    /// How much of its box the icon has to be drawn at to look as large as one of the Mac's.
    pub fn scale(&self, name: &str) -> f64 {
        if self.full.contains(name) { 824. / 1024. } else { 1. }
    }

    /// The icon from 256 px down to 19 px, each size 0.84 times the last: scaling between them is cheap and stays sharp.
    pub fn get(&self, name: &str) -> &[ImageSurface] {
        self.loaded.get(name).map_or(&[], |s| s)
    }
}

/// Apple's icons are also linked under names of Linux programs. For a kind of program ("utilities-terminal") the Mac's own is right, but kitty is not the Terminal: a program
/// that has an icon of its own keeps it, as any app on a Mac, and only one without gets the Mac's.
fn stands_in(name: &str, path: &Path) -> bool {
    const KINDS: [&str; 10] = ["accessories-", "applets-", "applications-", "internet-", "multimedia-", "office-", "preferences-", "system-", "utilities-", "liquidnix-"];
    path.components().any(|c| c.as_os_str() == "512x512") && path.parent().is_some_and(|p| p.ends_with("apps")) && !KINDS.iter().any(|k| name.starts_with(k))
}

/// Icons that are only shapes are in folders that `index` leaves out.
fn symbolic(name: &str) -> Option<PathBuf> {
    let file = format!("{name}.svg");
    let themes = data_dirs().into_iter().flat_map(|d| ["hicolor", "Adwaita"].map(|t| d.join("icons").join(t).join("symbolic")));
    themes.flat_map(|t| fs::read_dir(t).into_iter().flatten().flatten()).map(|e| e.path().join(&file)).find(|p| p.is_file())
}

fn sizes(png: &[u8]) -> Result<Vec<ImageSurface>, Box<dyn std::error::Error>> {
    let mut sizes = vec![resize(&ImageSurface::create_from_png(&mut &*png)?, FULL)?];
    for i in 1..16usize {
        sizes.push(resize(&sizes[i.saturating_sub(4)], width(i))?); // from the one twice as large
    }
    Ok(sizes)
}

/// Whether an icon of 128 px has anything solid in its outer 8 px.
fn fills(image: &mut ImageSurface) -> bool {
    let (w, stride) = (image.width() as usize, image.stride() as usize);
    let Ok(data) = image.data() else { return false };
    (0..w * w).any(|i| {
        let (x, y) = (i % w, i / w);
        (x.min(y) < 8 || x.max(y) >= w - 8) && data[y * stride + x * 4 + 3] > 128
    })
}

fn resize(image: &ImageSurface, size: i32) -> Result<ImageSurface, cairo::Error> {
    let out = ImageSurface::create(cairo::Format::ARgb32, size, size)?;
    let c = cairo::Context::new(&out)?;
    let scale = size as f64 / image.width().max(image.height()) as f64;
    c.translate((size as f64 - image.width() as f64 * scale) / 2., (size as f64 - image.height() as f64 * scale) / 2.);
    c.scale(scale, scale);
    c.set_source_surface(image, 0., 0.)?;
    c.source().set_filter(cairo::Filter::Best);
    c.paint()?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_names_in_settings() {
        assert_eq!(new_names("macosui-apps\nfirefox\n{\"w\": \"/home/me/.local/share/macosui/wallpapers/a.png\"}"), "liquidnix-apps\nfirefox\n{\"w\": \"/home/me/.local/share/macosui/wallpapers/a.png\"}");
    }

    #[test]
    fn own_place_after_an_update() {
        assert_eq!(still_there("/usr/bin/nothing-there (deleted)".into()), PathBuf::from("/usr/bin/nothing-there"));
        assert_eq!(still_there("/usr/bin/env".into()), PathBuf::from("/usr/bin/env"));
    }

    #[test]
    fn desktop_files() {
        let a = parse("org.x.Foo".into(), "[Desktop Entry]\nName=Foo\nExec=foo --p 100%% %U\nIcon=foo\n[Desktop Action a]\nName=New\nExec=foo -n %u\n");
        assert_eq!((a.name.as_str(), a.exec.as_deref()), ("Foo", Some("foo --p 100% ")));
        assert_eq!(a.actions, [("New".to_string(), "foo -n ".to_string())]);
        assert_eq!(find(&[a.clone()], "foo").id, "org.x.Foo");
        assert_eq!(find(&[a], "bar").id, "bar");
    }

    #[test]
    fn categories_and_counts() {
        assert_eq!(category("GTK;Network;WebBrowser;"), "Productivity");
        assert_eq!(category("Utility;Game;"), "Games");
        assert_eq!(category(""), "Other");
        assert_eq!(counts("3 firefox\n12 org.x.Foo.desktop\nx y\n").collect::<Vec<_>>(), [(3, "firefox"), (12, "org.x.Foo")]);
    }

    #[test]
    fn windows_and_their_apps() {
        let app = |id: &str, name: &str, class: &str, exec: &str, hidden: bool| App { id: id.into(), name: name.into(), wm_class: class.into(), exec: Some(exec.into()), hidden, ..App::default() };
        let all = [
            App { icon: "code".into(), ..app("com.microsoft.VSCode.UrlHandler", "VS Code - URL", "Code", "/usr/bin/code --open-url", true) }, app("com.microsoft.VSCode", "VS Code", "Code", "/usr/bin/code", false),
            app("org.gimp.GIMP", "GNU Image Manipulation Program", "", "gimp-3.0", false), app("google-chrome", "Google Chrome", "", "/usr/bin/google-chrome-stable", false),
            app("org.telegram.desktop", "Telegram", "", "Telegram --", false), app("wsm-macos-com.apple.calculator", "Calculator", "wsm.calculator", "wsm open", false),
            app("matrix", "", "", "matrix %u", true), App { icon: "m".into(), ..app("matrix-app", "Matrix", "Matrix", "/opt/m", false) }, app("game", "Game", "", "steam steam://rungameid/5", false), app("osu", "osu", "", "\"/home/me/My Apps/osu.AppImage\"", false), app("jet", "IDE", "jetbrains-idea", "env A=b /opt/idea/bin/idea.sh", false),
        ];
        let id = |class: &str| find(&all, class).id;
        for (class, app) in [("Code", "com.microsoft.VSCode"), ("code", "com.microsoft.VSCode"), ("Gimp-2.10", "org.gimp.GIMP"), ("gimp", "org.gimp.GIMP"), ("Google-chrome", "google-chrome"), ("telegram", "org.telegram.desktop"),
            ("org.telegram.desktop", "org.telegram.desktop"), ("osu", "osu"), ("idea", "jet"), ("osu2", "osu2"), ("matrix", "matrix-app"), ("steam", "steam"), ("calculator", "calculator"), ("com.x.desktop", "com.x.desktop"), ("", "")] {
            assert_eq!(id(class), app, "{class}");
        }
        assert_eq!((find(&all, "org.foo.thing").name, find(&all, "setup.exe").name), ("Thing".to_string(), "Setup".to_string()));
    }
    #[test]
    fn recent_list() {
        let one = |f: &str, day: u8, app: &str| format!("<bookmark href=\"file:///{f}\" modified=\"2026-01-0{day}\"><info><bookmark:application name=\"x\" exec=\"&apos;/usr/bin/{app} %u&apos;\" count=\"1\"/></info></bookmark>");
        let list = one("a%20b%C3%A9", 1, "foo") + &one("no", 3, "other") + &one("c", 2, "foo");
        assert_eq!(recent(&list, "foo", 5), [PathBuf::from("/c"), PathBuf::from("/a bé")]);
    }

    #[test]
    fn large_enough() {
        assert_eq!([1., 1.25, 1.5, 2., 3., 4.].map(limit), [76, 108, 128, 152, 256, 256]);
    }

    #[test]
    fn quoting() {
        assert_eq!(shell_quote("it's"), r"'it'\''s'");
    }
}
