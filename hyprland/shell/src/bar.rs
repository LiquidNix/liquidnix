//! The Mac-style Waybar themes (../waybar): their size, their colours, and the menus behind their titles and items. Waybar can't tell where a title is,
//! so its place is worked out from the same font and gaps that the theme uses. For the items of the other theme the plugin looks at the bar's picture.
use crate::{alert::Question, Action, State, app_menus::{self, Front, Title}, apps::{self, App}, disks, leave::{self, How}, draw::{self, Rect, rect}, hypr, menu::Item, menubar, settings, symbols, system, tray};
use std::{error::Error, fs, sync::{LazyLock, Mutex}};

/// The Mac's, for text of 13 points.
const HEIGHT: f64 = 30.;
const TEXT: f64 = 13.;
/// AppKit's: `-[NSMenuBarRepresentation _layoutEachTitle:withExtra:withBlock:]` 7ff8077fab86 puts the first title 20 from the
/// screen's edge and 20 between them, each as wide as its text rounded up. The logo is a letter of the menu bar's font at 20 points, 13.48 wide.
const BETWEEN: f64 = 20.;
const LOGO_WIDTH: f64 = 14.;
/// `-[NSMenuBarLocalDisplayWindow presentationSettings]` 7ff8080596c7: the pill is the title's view, which has half of the gap on each side, and 5 more.
const AROUND: f64 = BETWEEN / 2. + 5.;
const PILL: f64 = 24.;
/// SkyLight's BlurrySelectionPill, 7ff80951d104.
const RADIUS: f64 = 12.;

fn state_home() -> String {
    std::env::var("XDG_STATE_HOME").ok().filter(|d| !d.is_empty()).unwrap_or(std::env::var("HOME").unwrap_or_default() + "/.local/state")
}
/// The size that is set for HyDE's own bars.
static HYDE: LazyLock<Option<f64>> = LazyLock::new(|| {
    if cfg!(test) {
        return None;
    }
    let text = fs::read_to_string(state_home() + "/hyde/config").ok()?;
    text.lines().find_map(|l| l.trim().trim_start_matches("export ").strip_prefix("WAYBAR_SCALE=")?.trim_matches('"').parse().ok())
});
/// Size of the bar's text. Everything else in the bar grows with it.
pub fn text() -> f64 {
    let set = settings::number("bar.size");
    if set > 0. { set } else { HYDE.unwrap_or(TEXT) }.clamp(8., 32.)
}
fn scale() -> f64 {
    text() / TEXT
}
pub fn height() -> f64 {
    (HEIGHT * scale()).round()
}
pub fn radius() -> f64 {
    RADIUS * scale()
}

/// What item_menu knows.
pub const MENUS: [&str; 18] = ["battery", "logo", "power", "clipboard", "gpu", "wallpaper", "theme", "bar", "hyde", "volume", "mic", "network", "system", "keys", "updates", "clock", "workspaces", "window"];
pub const TITLES: [&str; 6] = ["logo", "app", "file", "edit", "view", "window"];

/// In the middle of a bar.
fn pill(x: f64, w: f64, top: f64, height: f64) -> Rect {
    let h = (PILL * scale()).round();
    rect(x, top + ((height - h) / 2.).floor(), w, h)
}

/// The pill of the item under the mouse, on that monitor. Its content is its view without the padding of 8 on both sides
/// (`-[NSStatusItem _updateAdjustedSelectedContentFrame:]` 7ff80796c790); that the pill goes as far around it as around a title is a conclusion.
pub fn item_place(monitor: &str, x: f64) -> Option<Rect> {
    let k = scale();
    let found = hypr::request(&format!("liquidnix item {monitor} {} {}", x as i32, (11. * k) as i32))?;
    let n: Vec<f64> = found.split_whitespace().filter_map(|v| v.parse().ok()).collect();
    let &[left, width, top, height] = &n[..] else { return None };
    Some(Rect { y: top + around(0., 0., height).y, ..around(left, width, height) })
}

/// The pill around a content of our own bar, which begins at the top.
pub fn around(x: f64, w: f64, height: f64) -> Rect {
    let around = (AROUND * scale()).round();
    pill(x - around, w + 2. * around, 0., height)
}

/// The lower edge of the bar on a display with this much room taken at the top.
pub fn below(reserved: f64) -> f64 {
    if menubar::on() { height() } else { reserved.max(height()) }
}

/// The pill of a tray icon, whose mark has 6 on both sides of it (../waybar).
pub fn tray_place(x: f64, w: f64) -> Rect {
    let k = scale();
    let (pad, around) = ((6. * k).round(), (AROUND * k).round());
    pill(x + pad - around, w - 2. * pad + 2. * around, 0., below(hypr::monitor(None).reserved_top))
}

/// The themes, as they are in the repository: for the Mac's size of text.
const THEMES: [(&str, &str, &str); 2] = [
    ("liquidnix-menubar", include_str!("../../waybar/liquidnix-menubar.css"), include_str!("../../waybar/liquidnix-menubar.jsonc")),
    ("liquidnix-native", include_str!("../../waybar/liquidnix-native.css"), include_str!("../../waybar/liquidnix-native.jsonc")),
];

/// A place's modules, as Waybar wants them.
fn modules(place: &str) -> String {
    let mut all: Vec<&str> = vec![];
    if place == "bar.left" && settings::on("bar.menus") {
        all.extend(["custom/logo", "custom/app", "custom/file", "custom/edit", "custom/view", "custom/window"]);
    }
    let names = settings::text(place);
    all.extend(names.split_whitespace().filter_map(|n| settings::items().find(|i| i.0 == n)).map(|i| i.2));
    format!("{all:?}")
}

/// Every number that comes after `before` and ahead of `after`, times `by`.
fn grow(text: &str, before: &str, after: &str, by: f64) -> String {
    let (mut out, mut rest) = (String::new(), text);
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let end = rest[at..].find(|c: char| !c.is_ascii_digit()).map_or(rest.len(), |e| at + e);
        out += &rest[..at];
        let ours = out.ends_with(before) && rest[end..].starts_with(after);
        out += &if ours { (rest[at..end].parse::<f64>().unwrap_or(0.) * by).round().to_string() } else { rest[at..end].into() };
        rest = &rest[end..];
    }
    out + rest
}

/// For printf of bash.
fn clock() -> String {
    format!("%({})T", clock_format())
}
/// For strftime. As macOS writes it: "Tue Dec 22  3:34 PM".
pub fn clock_format() -> String {
    let on = |k| settings::on(k);
    let day = [("clock.weekday", "%a"), ("clock.date", "%b %-e")].iter().filter(|(k, _)| on(k)).map(|p| p.1).collect::<Vec<_>>().join(" ");
    // The Mac's own clock has a narrow space there that doesn't break. The Waybar theme keeps the plain one.
    let (hour, half) = if on("clock.24h") { ("%H", "") } else if on("clock.ampm") { ("%-I", if menubar::on() { "\u{202f}%p" } else { " %p" }) } else { ("%-I", "") };
    let seconds = if on("clock.seconds") { ":%S" } else { "" };
    format!("{day}{}{hour}:%M{seconds}{half}", if day.is_empty() { "" } else { "  " })
}

/// Writes the themes for Waybar in the size that is set, with this program's path in their commands. Waybar reads a changed style by itself.
pub fn write_themes() -> Result<(), Box<dyn Error>> {
    let folder = apps::config_dir().join("waybar");
    let styles = folder.join("styles");
    fs::create_dir_all(folder.join("layouts"))?;
    symbols::export(&styles.join("liquidnix-symbols"), text())?;
    let ink = styles.join("liquidnix-ink.css");
    if !ink.exists() {
        fs::write(&ink, "")?;
    }
    let program = format!("\"{} ", crate::apps::program().display());
    let spacing = crate::font::spacing(text());
    for (name, css, layout) in THEMES {
        // Waybar only notices changes in an imported file that has its whole path. The native bar is as high as HyDE's own at the same size, measured at 10 and 15.
        let css = grow(css, "", "px", scale()).replace("liquidnix-ink.css", &ink.to_string_lossy()).replace("NATIVE_HEIGHT", &format!("{}px", (26. + 1.2 * text()).round()));
        let css = match spacing {
            Some(s) => css.replacen("font-family: ", &format!("letter-spacing: {s}px;\n    font-family: \".SF NS\", "), 1),
            None => css,
        };
        let layout = grow(&grow(layout, "\"icon-size\": ", "", scale()), "\"spacing\": ", "", scale()).replace("\"liquidnix-shell ", &program)
            .replace("\"LEFT\"", &modules("bar.left")).replace("\"CENTER\"", &modules("bar.center")).replace("\"RIGHT\"", &modules("bar.right"))
            .replace("%(%a %b %-e  %-I:%M %p)T", &clock()).replace("sleep 2;", if settings::on("clock.seconds") { "sleep .5;" } else { "sleep 2;" })
            .replace("\"TRAY_ORDER\"", &tray::orders()).replace("\"TRAY_HIDDEN\"", &tray::hidden());
        let layout = if settings::session() {
            let own: String = layout.lines().filter(|l| !l.trim_start().starts_with("\"include\"")).flat_map(|l| [l, "\n"]).collect();
            own.replace("\"custom/cliphist\": {", &format!("\"custom/cliphist\": {{\"on-click\": {program}msg item clipboard\", "))
        } else {
            layout
        };
        for (file, new) in [(styles.join(name).with_extension("css"), css), (folder.join("layouts").join(name).with_extension("jsonc"), layout)] {
            if fs::read_to_string(&file).is_ok_and(|old| old == new) {
                continue;
            }
            fs::write(file, new)?;
        }
    }
    Ok(())
}

/// After a change of settings: writes the themes again if they are installed, and lets HyDE load the layout if it is the one on the screen.
pub fn settings_changed() {
    let folder = apps::config_dir().join("waybar");
    if !folder.join("styles/liquidnix-ink.css").exists() {
        return;
    }
    let read = || THEMES.map(|t| fs::read_to_string(folder.join("layouts").join(t.0).with_extension("jsonc")).unwrap_or_default());
    let before = read();
    if let Err(e) = write_themes() {
        return eprintln!("liquidnix-shell: bar: {e}");
    }
    if menubar::on() {
        return; // HyDE's command would start Waybar. It reads the new files when it is started again.
    }
    if crate::settings::session() {
        if read() != before {
            apps::spawn("exec systemctl --user try-restart liquidnix-bar.service");
        }
        return;
    }
    let current = fs::read_to_string(state_home() + "/hyde/staterc").unwrap_or_default();
    for (i, layout) in read().iter().enumerate().filter(|(i, l)| before[*i] != **l) {
        let name = THEMES[i].0;
        if !layout.is_empty() && current.lines().any(|l| l.replace('"', "") == format!("WAYBAR_LAYOUT_NAME={name}")) {
            apps::spawn(&format!("PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell waybar --set {name}"));
        }
    }
}

/// Where Waybar has drawn the titles: app, size of the text, middle of each.
static SEEN: Mutex<(String, f64, Vec<f64>)> = Mutex::new((String::new(), 0., vec![]));

/// Looks at the bar before one of its menus opens. GTK lays text out a little differently from our own measure, and over all titles that adds up.
pub fn look(app: &str, monitor: &str) {
    if menubar::on() {
        return;
    }
    let k = scale();
    let found = hypr::request(&format!("liquidnix items {monitor} {}", (11. * k) as i32)).unwrap_or_default();
    let item = |l: &str| l.split_once(' ').and_then(|(x, w)| Some((x.parse::<f64>().ok()?, w.parse::<f64>().ok()?)));
    let items: Vec<(f64, f64)> = found.lines().map_while(item).take(TITLES.len()).collect();
    let mine = places_with(app, 0., &[]);
    let around = (BETWEEN * k).round() / 2. + 5. * k;
    // They are the titles only if they have their widths. The ink is up to 4 narrower than the text.
    let same = items.len() == mine.len() && items.iter().zip(&mine).all(|(i, m)| (m.w - 2. * around - i.1 - 1.).abs() < 5.);
    *SEEN.lock().unwrap() = (app.into(), text(), if same { items.iter().map(|(x, w)| x + w / 2.).collect() } else { vec![] });
}

/// Highlight behind each title in a bar of this height.
pub fn places(app: &str, bar: f64) -> Vec<Rect> {
    if menubar::on() {
        return places_with(app, bar, &[]);
    }
    let seen = SEEN.lock().unwrap();
    places_with(app, bar, if seen.0 == app && seen.1 == text() { &seen.2 } else { &[] })
}
fn places_with(app: &str, bar: f64, middles: &[f64]) -> Vec<Rect> {
    let k = scale();
    let (between, around) = ((BETWEEN * k).round(), (BETWEEN * k).round() / 2. + 5. * k);
    let mut x = between;
    let mut out = vec![];
    let mut place = |w: f64| {
        let left = middles.get(out.len()).map_or(x, |m| (m - w / 2.).round());
        out.push(pill(left - around, w + 2. * around, 0., bar));
        x += w + between;
    };
    place((LOGO_WIDTH * k).round());
    for (i, t) in [app, "File", "Edit", "View", "Window"].into_iter().enumerate() {
        place(draw::measure(t, text(), if i == 0 { "Bold" } else { "" }).ceil());
    }
    out
}

/// The titles of the app in front: the logo, its name, and its own menus or ours.
#[derive(Clone, Default)]
pub struct Titles {
    pub app: String,
    pub front: Front,
}

/// Where they are in a bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Laid {
    /// Without the logo: what is written, from where, and how wide.
    pub texts: Vec<(String, f64, f64)>,
    pub logo: f64,
    /// The highlight behind each, the logo first.
    pub places: Vec<Rect>,
}

impl Titles {
    pub fn new(list: &[App], front: Front) -> Self {
        Self { app: app_name(list, &front.class), front }
    }
    /// Each with the number of the app's own menu, or with that of ours. Every app has a Window menu on the Mac, before Help.
    fn menus(&self) -> Vec<(&str, Result<usize, usize>)> {
        let own = &self.front.titles;
        if own.is_empty() {
            return ["File", "Edit", "View", "Window"].into_iter().zip(2..).map(|(t, i)| (t, Err(i))).collect();
        }
        let mut all: Vec<_> = own.iter().enumerate().map(|(i, t)| (t.label.as_str(), Ok(i))).collect();
        if !own.iter().any(|t| t.label == "Window" || t.label == "Windows") {
            let at = all.iter().position(|t| t.0 == "Help").unwrap_or(all.len());
            all.insert(at, ("Window", Err(5)));
        }
        all
    }
    pub fn count(&self) -> usize {
        self.menus().len() + 2
    }
    /// The app's own menu with this title.
    pub fn own(&self, title: usize) -> Option<&Title> {
        self.front.titles.get(self.menus().get(title.checked_sub(2)?)?.1.ok()?)
    }
    pub fn name(&self, title: usize) -> Option<String> {
        match title {
            0 => Some(String::new()),
            1 => Some(self.app.clone()),
            _ => self.menus().get(title - 2).map(|m| m.0.to_string()),
        }
    }
    /// Our number (of TITLES) for a title that isn't the app's own.
    fn ours(&self, title: usize) -> usize {
        title.checked_sub(2).and_then(|i| self.menus().get(i)?.1.err()).unwrap_or(title)
    }

    /// `width` of the bar, of which `reserved` is not for titles.
    pub fn lay(&self, height: f64, width: f64, reserved: f64) -> Laid {
        let (k, size) = (scale(), text());
        let logo = (LOGO_WIDTH * k).round();
        let mut texts: Vec<(String, f64)> = std::iter::once(self.app.as_str()).chain(self.menus().into_iter().map(|m| m.0)).enumerate()
            .map(|(i, t)| (t.to_string(), draw::measure(t, size, if i == 0 { "Bold" } else { "" }).ceil())).collect();
        if !menubar::on() {
            let places = places(&self.app, height);
            let from = |p: &Rect| p.x + (BETWEEN * k).round() / 2. + 5. * k;
            return Laid { logo: from(&places[0]), texts: texts.into_iter().zip(&places[1..]).map(|((t, w), p)| (t, from(p), w)).collect(), places };
        }
        // -[NSMenuBarPresentationInstance … _attemptLayoutWithStatusBarWidth:initialTitleExtra:minTitleExtra:], 7ff8077fae26: closer together, step by step, down to 18
        // if three times the room of the items on the right shall stay free, then down to 14 if once
        let first = BETWEEN * k;
        let end = |gap: f64, all: &[(String, f64)]| first.round() + logo + all.iter().map(|t| t.1 + gap).sum::<f64>();
        let fits = |gap: f64, all: &[(String, f64)], times: f64| end(gap, all) + (gap / 2.).ceil() <= (width - reserved * times).floor();
        let found = |times: f64, least: i32, all: &[(String, f64)]| (least..=20).rev().map(|g| (g as f64 * k).round()).find(|&g| fits(g, all, times));
        let gap = found(3., 18, &texts).or_else(|| found(1., 14, &texts)).unwrap_or_else(|| {
            // _computeFittingTitleExtra:, 7ff8077f9efb: then the longest title after the app's name becomes shorter, by 10 each time
            let least = (14. * k).round();
            while !fits(least, &texts, 1.) {
                let Some(t) = texts.iter_mut().skip(1).filter(|t| t.1 > 24. * k).reduce(|a, b| if b.1 > a.1 { b } else { a }) else { break };
                t.1 -= (10. * k).round();
            }
            least
        });
        let around = gap / 2. + 5. * k;
        let mut x = first.round();
        let mut out = Laid { logo: x, texts: vec![], places: vec![pill(x - around, logo + 2. * around, 0., height)] };
        x += logo + gap;
        for (t, w) in texts {
            out.places.push(pill(x - around, w + 2. * around, 0., height));
            out.texts.push((t, x, w));
            x += w + gap;
        }
        out
    }
}

/// The title there. Its view has half of the gap on each side, so the pills of two neighbours overlap, but not they. The logo's reaches the edge.
/// Hyprland says -1 for a moment when a mouse comes or goes.
pub fn title_at(places: &[Rect], x: f64) -> Option<usize> {
    let more = 5. * scale();
    places.iter().enumerate().position(|(i, p)| x >= (if i == 0 { 0. } else { p.x + more }) && x < p.x + p.w - more)
}

/// Locks the session. Should macOS's lock screen not be able to, or die while it is locked, the system's one takes over.
/// LiquidNix Settings, which is next to this program.
pub fn settings_command(pane: &str) -> String {
    let own = Some(crate::apps::program().with_file_name("liquidnix-settings")).filter(|p| p.is_file());
    own.map_or("exec liquidnix-settings".into(), |p| format!("exec '{}' {pane}", p.display()))
}
pub fn lock_command() -> String {
    let system = if hyde_there() { "PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell lockscreen.sh || pidof hyprlock || exec hyprlock" } else { "pidof hyprlock || exec hyprlock" };
    let own = Some(crate::apps::program().with_file_name("liquidnix-lock")).filter(|p| p.is_file());
    match own {
        Some(p) if crate::settings::text("lock.screen") == "macos" => format!("pidof liquidnix-lock || '{}' || {{ {system}; }}", p.display()),
        _ => system.into(),
    }
}

/// The window server gives the menu bar light text on a dark wallpaper and dark text on a light one, for each display. The plugin measures that; here it
/// becomes a small CSS file that the theme imports. Waybar reads it again when it changes. Returns the plugin's answer.
pub fn ink() -> String {
    let answer = hypr::request("liquidnix ink").unwrap_or_default();
    write_ink(&answer);
    answer
}
fn write_ink(answer: &str) {
    let folder = apps::config_dir().join("waybar/styles");
    let file = folder.join("liquidnix-ink.css");
    let Ok(before) = std::fs::read_to_string(&file) else { return }; // the theme is not there
    let mut css = String::from("/* Written by `liquidnix-shell panels`: monitors whose wallpaper is light behind the menu bar. */\n");
    for line in answer.lines() {
        let Some((monitor, "dark")) = line.rsplit_once(' ') else { continue };
        if !monitor.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            continue;
        }
        css += &format!("window#waybar.{monitor} * {{ color: #000000; }}\n");
        for line in THEMES.iter().flat_map(|t| t.1.lines()).filter(|l| l.contains(".png\")") && l.contains('{')) {
            let Some((ids, rest)) = line.split_once('{') else { continue };
            let Some(picture) = rest.split("liquidnix-symbols/").nth(1).and_then(|p| p.split(".png").next()) else { continue };
            let ids: Vec<_> = ids.split(',').map(|id| format!("window#waybar.{monitor} {}", id.trim())).collect();
            css += &format!("{} {{ background-image: url(\"liquidnix-symbols/{picture}-dark.png\"); }}\n", ids.join(", "));
        }
    }
    if css != before && let Err(e) = std::fs::write(&file, css) {
        eprintln!("liquidnix-shell: {}: {e}", file.display());
    }
}

/// The name shown in the bar for a window class. Without a window it is the desktop.
pub fn app_name(list: &[App], class: &str) -> String {
    if class.is_empty() { "Desktop".into() } else { apps::find(list, class).name }
}

fn run(label: &str, command: &str) -> Item {
    Item::new(label, Action::Shell(command.into()))
}
/// The titles are loginwindow's own where macOS asks the same. It also does it by itself after 60 seconds, which is left out here: it would end apps
/// with unsaved work while nobody is there.
fn ask(label: &str, title: &str, command: &str) -> Item {
    let question = Question::new("edit-clear-all", title, "", label.trim_end_matches('…'), Action::Shell(command.into()));
    Item::new(label, Action::Ask(Box::new(question)))
}
/// Its commands are on this computer, and this isn't our own session.
pub fn hyde_there() -> bool {
    static THERE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    !settings::session() && *THERE.get_or_init(|| {
        let own = std::env::home_dir().map(|h| h.join(".local/bin")).into_iter();
        own.chain(std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default())).any(|d| d.join("hyde-shell").is_file())
    })
}
/// (name, command after `hyde-shell`)
fn hyde(all: &[(&str, &str)]) -> Vec<Item> {
    all.iter().map(|(name, command)| if name.is_empty() { Item::line() } else { run(name, &format!("PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell {command}")) }).collect()
}

/// The last things that were copied; a click copies one again.
fn clipboard() -> Vec<Item> {
    let list = system::output("cliphist", &["-preview-width", "60", "list"]).unwrap_or_default();
    let mut items = clips(&list);
    if items.is_empty() {
        return vec![Item::heading("Nothing Copied Yet")];
    }
    items.extend([Item::line(), ask("Clear History…", "Are you sure you want to clear the whole clipboard history?", "exec cliphist wipe")]);
    items
}
/// A line is a number, a tab and the start of what was copied.
fn clips(list: &str) -> Vec<Item> {
    let all = list.lines().filter_map(|l| l.split_once('\t')).filter(|(id, _)| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()));
    all.take(15).map(|(id, text)| run(if text.starts_with("[[ binary data") { "Picture" } else { text }, &format!("cliphist decode {id} | wl-copy"))).collect()
}

pub fn networks() -> Vec<Item> {
    let mut items: Vec<Item> = vec![Item::heading("Wi-Fi")];
    for (name, on) in system::networks().into_iter().take(12) {
        let command = ask_command("wifi", &name);
        items.push(Item::new(name, Action::Shell(command)).checked(on));
    }
    items.extend([Item::line(), run("Wi-Fi Settings…", &settings_command("wifi"))]);
    items
}
/// The Bluetooth devices, and under them those that can be paired, which are looked for while the menu is open.
pub fn bluetooth() -> Vec<Item> {
    let mut items = vec![Item::heading("Bluetooth")];
    let (known, near) = system::bluetooth_devices();
    for (address, name, on) in known {
        // One that isn't paired any more on its side has to be paired again, so it is liquidnix-ask that connects, too
        let command = if on { format!("bluetoothctl disconnect {}", apps::shell_quote(&address)) } else { ask_command("pair", &address) };
        items.push(Item::new(name, Action::Shell(command)).checked(on));
    }
    if !near.is_empty() {
        items.extend([Item::line(), Item::heading("Nearby Devices")]);
        items.extend(near.into_iter().take(10).map(|(address, name)| Item::new(name, Action::Shell(ask_command("pair", &address)))));
    }
    items.extend([Item::line(), run("Bluetooth Settings…", &settings_command("bluetooth"))]);
    items
}
/// The class of liquidnix-ask's windows.
const ASK: &str = "liquidnix-ask";
/// Windows that ask for something belong to no app, as on the Mac: they aren't in the Dock or the switcher, and the bar keeps the app before.
pub fn asks(class: &str) -> bool {
    [ASK, "hyprpolkitagent"].contains(&class)
}
/// Another of our programs, which is next to this one.
pub fn own_command(program: &str, words: &str) -> String {
    let own = Some(crate::apps::program().with_file_name(program)).filter(|p| p.is_file());
    format!("exec {} {words}", own.map_or(program.into(), |p| apps::shell_quote(&p.display().to_string())))
}
/// The window that joins or pairs, and asks for a password or a code if it needs one.
pub fn ask_command(what: &str, which: &str) -> String {
    own_command(ASK, &format!("{what} {}", apps::shell_quote(which)))
}

/// `kind`: sink or source.
pub fn sound_devices(kind: &str) -> Vec<Item> {
    let list = system::output("pactl", &["-f", "json", "list", &format!("{kind}s")]).unwrap_or_default();
    let now = system::output("pactl", &[&format!("get-default-{kind}")]).unwrap_or_default();
    let mut items = vec![Item::heading(if kind == "sink" { "Output" } else { "Input" })];
    items.extend(system::sinks(&list).into_iter().filter(|(name, _)| !name.ends_with(".monitor")).map(|(name, text)| {
        let checked = name == now;
        Item::new(text, Action::Shell(format!("pactl set-default-{kind} {}", apps::shell_quote(&name)))).checked(checked)
    }));
    items
}

impl State {
    /// The menu of an item in the native bar. They have what HyDE's own menus and other mouse buttons do there.
    pub fn item_menu(&self, name: &str) -> Vec<Item> {
        match name {
            "logo" => self.bar_menu(0, ""),
            "power" => vec![
                run("Lock Screen", &lock_command()),
                run("Sleep", "exec systemctl suspend"),
                run("Hibernate", "exec systemctl hibernate"),
                Item::line(),
                leave::item(How::Restart),
                leave::item(How::Firmware),
                leave::item(How::ShutDown),
                Item::line(),
                leave::item(How::LogOut),
            ],
            "clipboard" if settings::session() => clipboard(),
            "clipboard" => {
                let mut items = hyde(&[("History", "cliphist --copy"), ("Favorites", "cliphist --favorites"), ("", ""), ("Manage Favorites…", "cliphist --manage-fav"), ("Delete from History…", "cliphist --delete")]);
                items.push(ask("Clear History…", "Are you sure you want to clear the whole clipboard history?", "PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell cliphist --wipe"));
                items
            }
            "gpu" => hyde(&[("Show Next GPU", "gpuinfo --toggle"), ("Look for GPUs Again", "gpuinfo --reset")]),
            "wallpaper" => hyde(&[("Next Wallpaper", "wallpaper --next --global"), ("Previous Wallpaper", "wallpaper --previous --global"), ("Random Wallpaper", "wallpaper --random --global"), ("", ""), ("Choose Wallpaper…", "wallpaper --select --global")]),
            "theme" => hyde(&[("Next Theme", "theme.switch -n"), ("Previous Theme", "theme.switch -p"), ("", ""), ("Choose Theme…", "theme.select"), ("More Themes…", "app -T -- hydectl theme import")]),
            "bar" => hyde(&[
                ("Next Layout", "waybar --update --next"), ("Previous Layout", "waybar --update --prev"), ("", ""), ("Choose Layout…", "waybar --select-layout"),
                ("Choose Style…", "waybar --select-style"), ("", ""), ("Quick Apps", "quickapps"), ("Restart Bar", "waybar -ubg"),
            ]),
            "hyde" => {
                let sunset = |all: &[(&str, &str)]| all.iter().map(|(n, a)| run(n, &format!("PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell hyprsunset {a} -P waybar:19"))).collect::<Vec<_>>();
                let mut items = vec![Item::sub("Wallpaper", self.item_menu("wallpaper")), Item::sub("Theme", self.item_menu("theme"))];
                // The rows of "bar" change Waybar, and start it if it isn't there
                items.push(if menubar::on() { hyde(&[("Quick Apps", "quickapps")]).remove(0) } else { Item::sub("Bar", self.item_menu("bar")) });
                items.extend(hyde(&[("", ""), ("Choose Animations…", "animations --select"), ("Choose Window Layout…", "layouts --select; pkill -RTMIN+19 waybar"), ("Choose Workflow…", "workflows --select; pkill -RTMIN+19 waybar"),
                    ("Choose Lock Screen…", "lockscreen --select"), ("Choose Shader…", "shaders --select; pkill -RTMIN+19 waybar"), ("", "")]));
                items.extend(sunset(&[("Night Light", "-t")]));
                items.push(Item::sub("Colour Temperature", sunset(&[("Default", "--cm temp -s identity"), ("Warm Candle", "--cm temp -s 3000"), ("Soft Warm", "--cm temp -s 4000"), ("Neutral White", "--cm temp -s 5000"),
                    ("Daylight", "--cm temp -s 6500"), ("Cool White", "--cm temp -s 7500"), ("Bright Blue", "--cm temp -s 9000"), ("Arctic Blue", "--cm temp -s 10000")])));
                items.push(Item::sub("Dimming", (2..=10).rev().map(|v| run(&format!("{} %", v * 10), &format!("PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell hyprsunset --cm gamma -s {} -P waybar:19", v * 10))).collect()));
                items.extend(hyde(&[("", ""), ("Keyboard Shortcuts", "keybinds_hint")]));
                items.push(run("About HyDE", "exec xdg-open https://hydeproject.pages.dev"));
                items
            }
            "volume" => {
                let mut items = sound_devices("sink");
                items.extend([Item::line(), run("Mute or Unmute", &system::sound_command(false, system::Sound::Mute)), run("Sound Settings…", &settings_command("sound"))]);
                items
            }
            "mic" => {
                let mut items = sound_devices("source");
                items.extend([Item::line(), run("Mute or Unmute", &system::sound_command(true, system::Sound::Mute)), run("Sound Settings…", &settings_command("sound:input"))]);
                items
            }
            "network" => networks(),
            "battery" => match self.bars.live.battery {
                Some(b) => vec![Item::off(format!("Battery: {} %", b.percent)), Item::off(if b.plugged { "Power Source: Power Adapter" } else { "Power Source: Battery" })],
                None => vec![],
            },
            "system" => vec![run("Open System Monitor", if hyde_there() { "PATH=\"$PATH:$HOME/.local/bin\"; hyde-shell system.monitor || ${TERMINAL:-kitty} btop" } else { "for p in missioncenter gnome-system-monitor plasma-systemmonitor; do command -v $p > /dev/null && exec $p; done; exec ${TERMINAL:-kitty} btop" }), Item::new("Force Quit…", Action::ForceQuit)],
            "keys" if settings::session() => vec![run("Keyboard Shortcuts…", &settings_command("shortcuts"))],
            "keys" => hyde(&[("Keyboard Shortcuts", "keybinds_hint")]),
            "updates" if hyde_there() => hyde(&[("Update Now…", "system.update up")]),
            "updates" => vec![run("Update Now…", apps::UPDATE)],
            "privacy" => {
                let mut items: Vec<Item> = self.bars.live.sensors.iter().map(|(s, app)| Item::off(format!("{}: {app}", s.name()))).collect();
                items.extend([Item::line(), run("Sound Settings…", &settings_command("sound:input"))]);
                items
            }
            "clock" => vec![Item::new("Notification Center", Action::Message("notifications".into())), run("Copy Date and Time", "date '+%F %R' | wl-copy")],
            "workspaces" => {
                let now = hypr::workspace(&hypr::json("activeworkspace"));
                let all = hypr::json("workspaces");
                let mut all: Vec<(String, String)> = all.as_array().into_iter().flatten().filter_map(|w| Some((hypr::workspace(w)?, w["name"].as_str()?.into()))).collect();
                let number = |id: &str| id.parse::<i64>().ok();
                all.sort_by_key(|w| number(&w.0).unwrap_or(i64::MAX));
                let next = (1..).find(|i| !all.iter().any(|w| number(&w.0) == Some(*i))).unwrap_or(1);
                let go = |to: &str| Action::Dispatch(format!("focus({{ workspace = {to:?} }})"));
                let mut items = vec![run("Mission Control", "hyprctl liquidnix mission-control"), Item::line()];
                items.extend(all.iter().map(|(to, name)| Item::new(if number(to).is_some() { format!("Desktop {to}") } else { name.clone() }, go(to)).checked(Some(to) == now.as_ref())));
                items.extend([Item::line(), Item::new("New Desktop", go(&next.to_string()))]);
                items
            }
            "window" => {
                let class = self.front_class();
                let mut items = self.bar_menu(5, &class);
                items.splice(0..0, [Item::new("Minimise", Action::Shell("hyprctl liquidnix minimize".into())), Item::new("Close", Action::Dispatch("window.close()".into())), Item::line()]);
                if class.is_empty() { vec![Item::off("No Window")] } else { items }
            }
            _ => vec![],
        }
    }

    pub fn title_menu(&self, title: usize, titles: &Titles) -> Vec<Item> {
        match titles.own(title) {
            Some(t) => {
                app_menus::opens(t);
                if t.rows.is_empty() { vec![Item::off("Empty")] } else { t.rows.clone() }
            }
            None => self.bar_menu(titles.ours(title), &titles.front.class),
        }
    }

    pub fn bar_menu(&self, title: usize, class: &str) -> Vec<Item> {
        let app = apps::find(&self.apps, class);
        let none = class.is_empty();
        let window = |label: &str, call: &str| if none { Item::off(label) } else { Item::new(label, Action::Dispatch(call.into())) };
        let terminal = ["kitty", "foot", "alacritty", "ghostty", "wezterm", "konsole", "terminal"].iter().any(|t| class.to_lowercase().contains(t));
        let edit = |label: &str, key: &str, in_terminal: bool| {
            if none || terminal && !in_terminal {
                return Item::off(label);
            }
            let mods = if terminal { "CTRL SHIFT" } else { "CTRL" };
            let call = format!("send_shortcut({{ mods = \"{mods}\", key = \"{key}\", window = \"activewindow\" }})");
            Item::new(label, Action::Dispatch(call)).key(&format!("{}{key}", if crate::settings::on("keys.apps") { "Meta+" } else if terminal { "⌃⇧" } else { "⌃" }))
        };
        match TITLES[title] {
            "logo" => vec![
                run("About This Computer", &settings_command("--about")),
                Item::line(),
                run("System Settings…", &settings_command("")),
                run("Sound Settings…", &settings_command("sound")),
                run("Network Settings…", &settings_command("network")),
                run("Bluetooth Settings…", &settings_command("bluetooth")),
                Item::line(),
                Item::new("Force Quit…", Action::ForceQuit),
                Item::line(),
                run("Sleep", "exec systemctl suspend"),
                leave::item(How::Restart),
                leave::item(How::ShutDown),
                Item::line(),
                run("Lock Screen", &lock_command()),
                leave::item(How::LogOut),
            ],
            "app" if none => vec![Item::new("Search…", Action::Spotlight)],
            "app" => vec![
                Item::new(format!("Hide {}", app.name), Action::Hide(app.id.clone())),
                Item::new("Hide Others", Action::HideOthers(app.id.clone())),
                Item::new("Show All", Action::Unhide),
                Item::line(),
                Item::new(format!("Quit {}", app.name), Action::Quit(app.id.clone())),
            ],
            "file" => {
                let mut items = vec![];
                if !none && app.exec.is_some() {
                    items.push(Item::new("New Window", Action::Shell(app.exec.clone().unwrap_or_default())));
                    items.extend(app.actions.iter().take(8).map(|(n, e)| Item::new(n, Action::Shell(e.clone()))));
                    items.push(Item::line());
                }
                items.push(window("Close Window", "window.close()"));
                let files = ["dolphin", "nautilus", "thunar", "nemo", "pcmanfm", "finder"].iter().any(|t| class.to_lowercase().contains(t));
                let disks = if none || files { disks::items() } else { vec![] };
                if !disks.is_empty() {
                    items.push(Item::line());
                    items.extend(disks);
                }
                items
            }
            "edit" => vec![
                edit("Undo", "Z", false),
                Item::line(),
                edit("Cut", "X", false),
                edit("Copy", "C", true),
                edit("Paste", "V", true),
                edit("Select All", "A", false),
                Item::line(),
                edit("Find…", "F", true),
            ],
            "view" => vec![window("Enter Full Screen", "window.fullscreen({ mode = \"fullscreen\" })")],
            _ => {
                let mut items = vec![
                    window("Zoom", "window.fullscreen({ mode = \"maximized\" })"),
                    window("Float", "window.float({ action = \"toggle\" })"),
                    window("Centre", "window.center()"),
                    Item::line(),
                ];
                let mine: Vec<_> = self.windows.iter().filter(|w| !none && w.app == app.id).collect();
                if mine.is_empty() {
                    items.push(Item::off("No Windows"));
                }
                items.extend(mine.iter().map(|w| Item::new(if w.title.is_empty() { &app.name } else { &w.title }, Action::Window(w.handle.clone())).checked(w.active)));
                items
            }
        }
    }

    /// Class of the focused window.
    pub fn front_class(&self) -> String {
        hypr::json("activewindow")["class"].as_str().unwrap_or_default().to_string()
    }
    pub fn titles_now(&self) -> Titles {
        if menubar::on() { self.bars.titles.clone() } else { Titles::new(&self.apps, Front { class: self.front_class(), ..Default::default() }) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_crowded_bar() {
        crate::settings::force("bar.own", serde_json::json!(true));
        let named = |n: usize| Titles { app: "App".into(), front: Front { titles: (0..n).map(|i| Title::plain(&format!("Title {i}"))).collect(), ..Default::default() } };
        let t = named(8);
        assert_eq!(t.count(), 11); // with our Window
        let gap = |l: &Laid| l.texts[2].1 - l.texts[1].1 - l.texts[1].2;
        let end = |l: &Laid| l.texts.last().map_or(0., |t| t.1 + t.2);
        let wide = t.lay(30., 1920., 100.);
        let (all, n) = (end(&wide), 10.);
        assert_eq!((wide.logo, wide.texts[0].1, gap(&wide)), (20., 54., 20.));
        assert_eq!(gap(&t.lay(30., all + 10. + 300., 100.)), 20.); // just enough for three times 100
        assert_eq!(gap(&t.lay(30., all + 9. + 300., 100.)), 19.);
        assert_eq!(gap(&t.lay(30., all - 2. * n + 9. + 300., 100.)), 18.);
        assert_eq!(gap(&t.lay(30., all - 2. * n + 8. + 300., 100.)), 20.); // 17 isn't tried: three times 100 are too much, and once 100 has room for 20
        assert_eq!(gap(&t.lay(30., all - 6. * n + 7. + 100., 100.)), 14.);
        let tight = t.lay(30., all - 6. * n - 50. + 7. + 100., 100.);
        assert!(gap(&tight) == 14. && end(&tight) + 7. <= all - 6. * n - 50. + 7. && tight.texts[0].2 == wide.texts[0].2);
    }

    #[test]
    fn the_title_below_the_pointer() {
        let p = super::places("Finder", 30.);
        assert_eq!([-1., 0., 43., 44., p[1].x + p[1].w - 5., 900.].map(|x| super::title_at(&p, x)), [None, Some(0), Some(0), Some(1), Some(2), None]);
    }

    #[test]
    fn first_titles_where_macos_has_them() {
        let p = super::places("Finder", 30.);
        assert_eq!((p[0].x, p[0].w, p[1].x + super::AROUND), (5., 44., 54.));
        assert!(p.windows(2).all(|w| w[1].x == w[0].x + w[0].w - 10.));
    }
}
