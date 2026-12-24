//! What each pane shows, in System Settings' order and words. A row is here only if it does something.
use super::screens::Screen;
use super::system::{Job, System};
use crate::{hypr, options, settings::{self, Kind}, shortcuts};
use serde_json::{Value, json};

pub struct Pane {
    /// Its icon, too.
    pub id: &'static str,
    pub title: &'static str,
}
pub const PANES: &[&[Pane]] = &[
    &[Pane { id: "wifi", title: "Wi-Fi" }, Pane { id: "bluetooth", title: "Bluetooth" }, Pane { id: "network", title: "Network" }],
    &[Pane { id: "notifications", title: "Notifications" }, Pane { id: "sound", title: "Sound" }, Pane { id: "focus", title: "Focus" }],
    &[Pane { id: "general", title: "General" }, Pane { id: "appearance", title: "Appearance" }, Pane { id: "accessibility", title: "Accessibility" }, Pane { id: "bar", title: "Menu Bar" }, Pane { id: "spotlight", title: "Spotlight" }],
    &[Pane { id: "dock", title: "Desktop & Dock" }, Pane { id: "displays", title: "Displays" }, Pane { id: "wallpaper", title: "Wallpaper" }, Pane { id: "battery", title: "Battery" }],
    &[Pane { id: "lock", title: "Lock Screen" }, Pane { id: "users", title: "Users & Groups" }],
    &[Pane { id: "keyboard", title: "Keyboard" }, Pane { id: "shortcuts", title: "Keyboard Shortcuts" }, Pane { id: "mouse", title: "Mouse" }, Pane { id: "trackpad", title: "Trackpad" }, Pane { id: "printers", title: "Printers & Scanners" }],
];

/// Pages inside another one, with the one they are in. Those of General are in the order of GeneralSettings.appex.
pub const INNER: &[(&str, Pane)] = &[
    ("general", Pane { id: "about", title: "About" }),
    ("general", Pane { id: "updates", title: "Software Update" }),
    ("general", Pane { id: "storage", title: "Storage" }),
    ("general", Pane { id: "date", title: "Date & Time" }),
    ("general", Pane { id: "language", title: "Language & Region" }),
    ("general", Pane { id: "login", title: "Login Items & Extensions" }),
];

/// The page of the sidebar that this one belongs to.
pub fn top(id: &str) -> &str {
    let outer = id.split(':').next().unwrap_or(id);
    INNER.iter().find(|(_, p)| p.id == outer).map_or(outer, |(to, _)| to)
}
/// The pages inside this one.
pub fn inner(id: &str) -> impl Iterator<Item = &'static str> {
    INNER.iter().filter(move |i| i.0 == id).map(|i| i.1.id)
}
pub fn exists(id: &str) -> bool {
    PANES.iter().flat_map(|g| g.iter()).chain(INNER.iter().map(|i| &i.1)).any(|p| p.id == id.split(':').next().unwrap_or(id))
}
pub fn title(id: &str, now: &System) -> String {
    match id.split_once(':') {
        Some(("wifi", "")) => return "Advanced".into(),
        Some(("appearance", _)) => return "App Icons".into(),
        Some(("displays", "arrange")) => return "Arrange Displays".into(),
        Some(("date", place)) => return if place == "zone" { "Time Zone".into() } else { place.trim_start_matches("zone:").replace('_', " ") },
        Some(("login", "add")) => return "Open at Login".into(),
        Some(("shortcuts", _)) => return "Your Hyprland Shortcuts".into(),
        Some(("keyboard", "add")) => return "Add Input Source".into(),
        Some(("keyboard", _)) => return "Input Sources".into(),
        Some(("users", "new")) => return "New User".into(),
        Some(("users", id)) => return now.users.iter().flatten().find(|u| u.id.to_string() == id).map_or("Users & Groups".into(), |u| u.name.clone()),
        Some(("displays", "night")) => return "Night Shift".into(),
        Some(("displays", _)) => return "Displays".into(),
        Some(("notifications" | "wifi", name)) => return name.into(),
        Some(("bluetooth", address)) => return now.bluetooth.iter().flat_map(|b| &b.gadgets).find(|g| g.address == address).map_or("Bluetooth".into(), |g| g.name.clone()),
        Some(("network", device)) => return now.links.iter().flatten().find(|l| l.device == device).map_or(device.into(), card_name),
        _ => {}
    }
    let id = match id.split(':').next().unwrap_or(id) {
        "battery" if now.battery.is_none() => return "Energy".into(),
        id => id,
    };
    PANES.iter().flat_map(|g| g.iter()).chain(INNER.iter().map(|i| &i.1)).find(|p| p.id == id).map_or(String::new(), |p| p.title.into())
}

/// What a control does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// One after the other.
    Both(Vec<Act>),
    /// Settings of our own.
    Set(Vec<(&'static str, Value)>),
    /// Another page.
    Open(String),
    /// The other half of this one: nothing to go back to.
    Swap(String),
    /// First a question.
    Ask(Box<Question>),
    /// Something about the computer (system.rs).
    Do(Job),
    /// Typed for a new user, who is made later.
    NewUser(Box<super::general::NewUser>),
    /// Makes that one.
    AddUser,
}

/// NSAlert as a sheet. Without something to do it only tells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Question {
    pub title: String,
    pub text: String,
    pub yes: String,
    pub act: Option<Act>,
    /// Something is lost: red.
    pub lossy: bool,
    /// What the second button says and does, in the place of "Cancel".
    pub no: Option<(String, Act)>,
    /// Then it goes away by itself. The text says how long that is.
    pub ends: Option<std::time::Instant>,
}

/// A label and the value it stands for.
pub type Choices = Vec<(String, Value)>;

/// Of a table: what stands in both columns, an icon if they have some, and what a click does.
#[derive(Clone)]
pub struct Line {
    pub name: String,
    pub kind: String,
    pub icon: Option<String>,
    pub act: Act,
}

#[derive(Clone)]
pub enum Control {
    Switch(&'static str),
    /// Off is the value of a second setting: "Magnification", whose slider begins with Off.
    Slider { key: &'static str, low: f64, high: f64, ends: (&'static str, &'static str), marks: usize },
    Popup(&'static str, Choices),
    /// Light and Dark with Apple's pictures.
    Pictures(&'static str, Vec<(&'static str, &'static str, Value)>),
    Accent,
    /// Where an item of the bar is: its name and place.
    Place(&'static str, Option<&'static str>),
    /// An app in the tray.
    Tray(String),
    /// Its id. A click on the box turns it on or off, two on the keys wait for new ones.
    Shortcut(&'static str),
    /// One of the configuration from before: its keys, whether it is on, and what a click on the box does.
    Before(String, bool, Act),
    /// Takes these settings back.
    Reset(&'static [&'static str]),
    /// Words that can't be changed.
    Fact(String),
    /// Another page, with words before the arrow.
    Link(String, String),
    /// A switch for something that isn't a setting of ours: whether it is on, and what a click does.
    Turn(bool, Act),
    /// A pop-up of the same kind: what each does, and which one counts now.
    Choice(Vec<(String, Act)>, Option<usize>),
    /// At the right end of the row.
    Buttons(Vec<(String, Act)>),
    /// A text, sent when it is finished: its name here, what it is now, whether it is secret.
    Entry(&'static str, String, bool, std::rc::Rc<dyn Fn(String) -> Act>),
    /// Pictures side by side: the file, and what a click does. The ring is around the one that counts.
    Tiles(Vec<(String, Act)>, Option<usize>),
    /// Something of the computer that slides from 0 to 1: its name here, what is at its ends, what it is now and what a new value does.
    Level(&'static str, Ends, f64, std::rc::Rc<dyn Fn(f64) -> Act>),
    /// A checkbox with the row's title.
    Check(bool, Act),
    /// One of a list: a check mark at the end of its row.
    Pick(bool, Act),
    /// A network, a device or a card, with what can be done with it.
    Thing(Thing),
    /// The displays as they stand: which one is chosen, and whether they can be dragged. The third says what a click on one does.
    Screens(Vec<Screen>, usize, bool),
    /// Up to five sizes of everything: which picture of the Mac's, what each does, and the one it is, and the one it would be by itself.
    Sizes(Vec<(usize, Act)>, Option<usize>, Option<usize>),
    /// Halves of a page, side by side.
    Segments(Vec<(String, Act)>, usize),
    /// Two columns, with their titles, and which one is chosen.
    Table((&'static str, &'static str), Vec<Line>, Option<usize>),
    /// + and − at the end of a table.
    PlusMinus(Option<Act>, Option<Act>),
    /// What fills a disk: the parts with their sizes, of how much.
    Gauge(Vec<(&'static str, u64)>, u64),
    /// The same icon in two ways: the names of the pictures, what a click on each does, and which one counts.
    Pair([(String, Act); 2], usize),
    /// A picture in the middle, with a large name and a small line below it.
    Hero(String, String),
}
/// Wi-Fi.appex, 0x1000136f0 and 0x100018380; Bluetooth.appex has the same: a mark before the name, what is known about it at the end, a button while the mouse is
/// over it, and a small round one.
#[derive(Clone, Default)]
pub struct Thing {
    /// With a dot, green or red, under the name.
    pub status: Option<(bool, String)>,
    pub locked: bool,
    /// Of 3.
    pub waves: Option<u8>,
    pub button: Option<(String, Act)>,
    /// It is always there.
    pub shown: bool,
    /// The round button's menu.
    pub menu: Vec<(String, Act)>,
    /// Or a round "i".
    pub info: Option<Act>,
    /// Or an arrow: the whole row opens this.
    pub open: Option<Act>,
}
#[derive(Clone, Copy, PartialEq)]
pub enum Ends {
    Speakers,
    Words(&'static str, &'static str),
}
#[derive(Clone)]
pub struct Row {
    pub title: String,
    pub below: String,
    /// A picture before the title: its file in our data folder without the end, and its size.
    pub icon: Option<(String, f64)>,
    pub control: Control,
}
#[derive(Default)]
pub struct Section {
    pub title: String,
    pub about: String,
    /// Without a card.
    pub bare: bool,
    /// A picture at the left of the card, which is narrower then.
    pub side: Option<String>,
    pub rows: Vec<Row>,
    pub footer: String,
}

fn row(title: &str, control: Control) -> Row {
    Row { title: title.into(), below: String::new(), icon: None, control }
}
fn switch(title: &str, key: &'static str) -> Row {
    row(title, Control::Switch(key))
}
fn popup(title: &str, key: &'static str, choices: &[(&str, Value)]) -> Row {
    row(title, Control::Popup(key, choices.iter().map(|(l, v)| (l.to_string(), v.clone())).collect()))
}
fn slider(title: &str, key: &'static str, (low, high): (f64, f64), ends: (&'static str, &'static str), marks: usize) -> Row {
    row(title, Control::Slider { key, low, high, ends, marks })
}

/// The value that counts now: ours, or what Hyprland's configuration says.
pub fn value(key: &str) -> Value {
    let v = settings::get(key);
    match settings::kind(key) {
        Some(Kind::Hypr(options)) if v.is_null() => match options::current(options.split(' ').next().unwrap_or_default()) {
            Some(Value::String(gaps)) if key == "window.margins" => json!(gaps.split(' ').any(|n| n != "0")),
            Some(way) if key == "mouse.focus" => json!(way.as_i64() == Some(1)),
            v => v.unwrap_or(Value::Null),
        },
        _ => v,
    }
}

pub const PLACES: [(&str, &str); 3] = [("bar.left", "Left"), ("bar.center", "Center"), ("bar.right", "Right")];

fn monitors() -> Choices {
    let mut all = vec![("Where the Pointer Is at the Start".to_string(), json!("")), ("All Displays".into(), json!("all"))];
    for m in hypr::json("monitors").as_array().into_iter().flatten() {
        let name = m["name"].as_str().unwrap_or_default();
        all.push((format!("{name} ({} × {})", m["width"], m["height"]), json!(name)));
    }
    all
}
fn words(key: &str) -> Vec<String> {
    settings::text(key).split_whitespace().map(Into::into).collect()
}
pub fn lines(key: &str) -> Vec<String> {
    settings::text(key).lines().filter(|l| !l.is_empty()).map(Into::into).collect()
}

pub fn has_trackpad() -> bool {
    hypr::json("devices")["mice"].as_array().into_iter().flatten().any(|m| m["name"].as_str().is_some_and(|n| n.contains("touchpad") || n.contains("trackpad")))
}

const MOUSE: &[&str] = &["mouse.speed", "mouse.natural", "mouse.scroll", "mouse.left_handed", "mouse.focus"];
const TRACKPAD: &[&str] = &["trackpad.tap", "trackpad.natural", "trackpad.scroll", "trackpad.two_fingers"];
const KEYBOARD: &[&str] = &["keyboard.rate", "keyboard.delay", "keyboard.layouts", "keyboard.variants", "keyboard.switch"];

pub fn sections(id: &str, now: &System) -> Vec<Section> {
    let reset = |keys| Section { rows: vec![row("Use What My Hyprland Configuration Says", Control::Reset(keys))], ..Default::default() };
    match id.split(':').next().unwrap_or(id) {
        "appearance" if id == "appearance:icons" => icons(now),
        "appearance" => vec![Section {
            rows: vec![
                row("Appearance", Control::Pictures("look.dark", vec![("Light", "AppearanceLight", json!(false)), ("Dark", "AppearanceDark", json!(true))])),
            ],
            ..Default::default()
        }, Section { title: "Theme".into(), rows: vec![row("Color", Control::Accent)], ..Default::default() }, Section {
            rows: vec![row("App Icons", Control::Link("appearance:icons".into(), if settings::on("icons.glass") { "Liquid Glass" } else { "Original" }.into()))],
            ..Default::default()
        }],
        "accessibility" => vec![Section {
            title: "Display".into(),
            rows: vec![popup("Reduce transparency", "look.glass", &[("Off", json!(true)), ("On", json!(false))])],
            footer: "The Dock, menus and panels get solid backgrounds instead of glass.".into(),
            ..Default::default()
        }],
        "bar" => {
            let mut all = vec![
                Section {
                    rows: vec![switch("Show the menus of the app", "bar.menus"), slider("Text size", "bar.size", (0., 24.), ("Automatic", "Large"), 0)],
                    footer: "Automatic takes the size that HyDE's own bar has.".into(),
                    ..Default::default()
                },
                Section {
                    title: "Clock".into(),
                    rows: vec![switch("Show date", "clock.date"), switch("Show the day of the week", "clock.weekday"), switch("Show AM/PM", "clock.ampm"), switch("24-hour time", "clock.24h"), switch("Display the time with seconds", "clock.seconds")],
                    ..Default::default()
                },
            ];
            if settings::on("bar.own") {
                all[0].rows.insert(1, switch("Use the menus that apps hand over", "bar.app-menus"));
                all[0].footer = "These apps hide their own menu bar then. A change is for apps that are opened afterwards.".into();
            }
            let mut seen = vec![];
            for (key, title) in PLACES {
                let rows = words(key).into_iter().filter_map(|n| settings::items().find(|i| i.0 == n)).map(|i| {
                    seen.push(i.0);
                    row(i.1, Control::Place(i.0, Some(key)))
                }).collect();
                all.push(Section { title: title.into(), about: if key == "bar.left" { "Drag an item to change its place.".into() } else { String::new() }, rows, ..Default::default() });
            }
            let rows: Vec<Row> = settings::items().filter(|i| !seen.contains(&i.0)).map(|i| row(i.1, Control::Place(i.0, None))).collect();
            if !rows.is_empty() {
                all.push(Section { title: "Not in the Menu Bar".into(), rows, ..Default::default() });
            }
            let trays: Vec<Row> = lines("tray.order").into_iter().map(|id| row(&readable(&id), Control::Tray(id))).collect();
            if !trays.is_empty() {
                all.push(Section { title: "Allow in the Menu Bar".into(), about: "Apps that have put an item there. Drag one to change its place.".into(), rows: trays, ..Default::default() });
            }
            all
        }
        "dock" => vec![
            Section {
                title: "Dock".into(),
                rows: vec![
                    slider("Size", "dock.size", (16., 128.), ("Small", "Large"), 0),
                    switch("Magnification", "dock.magnification"),
                    slider("Magnification size", "dock.magnified", (16., 128.), ("Small", "Large"), 0),
                    popup("Dock position on screen", "dock.position", &[("Left", json!("left")), ("Bottom", json!("bottom")), ("Right", json!("right"))]),
                    row("Show the Dock on", Control::Popup("dock.monitors", monitors())),
                    popup("Minimized window animation", "window.genie", &[("Genie Effect", json!(true)), ("Scale Effect", json!(false))]),
                    switch("Automatically hide and show the Dock", "dock.hide"),
                    switch("Animate opening applications", "dock.bounce"),
                    switch("Show indicators for open applications", "dock.dots"),
                ],
                ..Default::default()
            },
            Section {
                title: "Windows".into(),
                rows: [
                    settings::session().then(|| switch("New windows float", "windows.float")),
                    Some(popup("Window title bar double-click action", "window.double_click", &[("Zoom", json!("zoom")), ("Minimize", json!("minimize")), ("No Action", json!("none"))])),
                    Some(switch("Title bars", "window.titlebars")),
                    Some(switch("Tiled windows have margins", "window.margins")),
                ].into_iter().flatten().collect(),
                ..Default::default()
            },
            reset(&["window.genie", "window.double_click", "window.titlebars", "window.margins", "windows.float"]),
        ],
        "wallpaper" => wallpaper(id.split_once(':').map_or("", |i| i.1), now),
        "battery" => battery(now),
        "sound" => sound(now, id == "sound:input"),
        "displays" => displays(now, id.split_once(':').map_or("", |i| i.1)),
        "wifi" => wifi(now, id.split_once(':').map(|i| i.1)),
        "bluetooth" => bluetooth(now, id.split_once(':').map(|i| i.1)),
        "network" => network(now, id.split_once(':').map(|i| i.1)),
        "spotlight" => vec![Section {
            title: "Search results".into(),
            about: "Spotlight only shows results of the kinds that are on.".into(),
            rows: vec![switch("Actions", "spotlight.actions"), switch("Files", "spotlight.files"), switch("Search the Web", "spotlight.web")],
            ..Default::default()
        }, Section {
            rows: vec![Row { below: "What you have copied shows up in the results, private things too.".into(), ..switch("Results from Clipboard", "spotlight.clipboard") }],
            ..Default::default()
        }],
        "focus" => vec![Section {
            rows: vec![Row { below: "Notifications stay silent and wait in Notification Center. Urgent ones still appear.".into(), icon: Some(("settings/focus".into(), 20.)), ..switch("Do Not Disturb", "focus.on") }],
            ..Default::default()
        }],
        "notifications" => notifications(id.split_once(':').map(|i| i.1)),
        "lock" if settings::session() || settings::text("lock.screen") == "macos" => {
            let mut all = vec![];
            if settings::session() {
                let screens = [("Turn display off on battery when inactive", "energy.screen_battery"), ("Turn display off on power adapter when inactive", "energy.screen_mains")];
                all.push(Section { rows: screens.into_iter().filter(|s| now.battery.is_some() || s.1 == "energy.screen_mains").map(|(t, k)| {
                    times(if now.battery.is_some() { t } else { "Turn display off when inactive" }, k, "For ", &OFF.map(|m| (m, m * 60.)), 0.)
                }).collect(), ..Default::default() });
            }
            let mut rows = vec![];
            if settings::session() {
                rows.push(times("Require password after display is turned off", "lock.after", "After ", &ASK.map(|s| (s, s)), -1.));
                if let Control::Popup(_, all) = &mut rows[0].control {
                    all.insert(0, ("Immediately".into(), json!(0.)));
                }
            }
            rows.push(popup("Show large clock", "lock.clock", &[("On Lock Screen", json!(true)), ("Never", json!(false))]));
            rows.push(switch("Show user name and photo", "lock.user"));
            rows.push(row("Message when locked", Control::Entry("message", settings::text("lock.message"), false, std::rc::Rc::new(|t| Act::Set(vec![("lock.message", json!(t.trim()))])))));
            all.push(Section { rows, ..Default::default() });
            all.push(Section {
                rows: vec![popup("Lock screen", "lock.screen", &[("The System's", json!("system")), ("macOS", json!("macos"))])],
                footer: "The system's lock screen takes over if ours can't start.".into(),
                ..Default::default()
            });
            all
        }
        "lock" => vec![Section {
            rows: vec![popup("Lock screen", "lock.screen", &[("The System's", json!("system")), ("macOS", json!("macos"))])],
            footer: "The system's lock screen takes over if ours can't start.".into(),
            ..Default::default()
        }],
        "keyboard" if id.contains(':') => inputs(id.split_once(':').map_or("", |i| i.1)),
        "keyboard" => vec![
            Section { rows: vec![slider("Key repeat rate", "keyboard.rate", (5., 60.), ("Slow", "Fast"), 0), slider("Delay until repeat", "keyboard.delay", (1000., 150.), ("Long", "Short"), 0)], ..Default::default() },
            Section { title: "Text Input".into(), rows: vec![row("Input Sources", Control::Link("keyboard:".into(), super::general::sources(&given("keyboard.layouts", "input:kb_layout"), &given("keyboard.variants", "input:kb_variant")).iter().map(|l| super::general::layout_name(l)).collect::<Vec<_>>().join(", ")))], ..Default::default() },
            reset(KEYBOARD),
        ],
        "shortcuts" if id.contains(':') => before(),
        "shortcuts" => {
            let mut rows = vec![
                switch("Use these shortcuts", "keys.on"),
                Row { below: "Meta+C, V, X, Z, A, S and others, as Control does".into(), ..switch("Use Meta in apps", "keys.apps") },
            ];
            let kept = settings::on("keys.previous");
            if shortcuts::before_file().is_some() {
                rows.push(Row { below: "Those of ~/.config/hypr/hyprland.lua, beside these".into(), ..switch("Keep my Hyprland shortcuts", "keys.previous") });
                if kept {
                    let all = shortcuts::before().1;
                    rows.push(row("Your Hyprland shortcuts", Control::Link("shortcuts:before".into(), format!("{} of {} on", all.iter().filter(|b| b.on).count(), all.len()))));
                }
            }
            let mut all = vec![
                Section {
                    rows,
                    footer: if shortcuts::ready() { "While on, they replace the same keys of your Hyprland configuration." } else { "They need the newest version of our plugin, which is not running." }.into(),
                    ..Default::default()
                },
            ];
            for (n, (title, list)) in shortcuts::GROUPS.iter().enumerate() {
                let rows = list.iter().map(|s| Row {
                    below: shortcuts::twin(s.id).map_or(String::new(), |t| format!("Also used by “{t}”")),
                    ..row(s.title, Control::Shortcut(s.id))
                }).collect();
                if n == 0 {
                    let off = |ids: String| Act::Set(vec![("keys.off", json!(ids))]);
                    let mut buttons = vec![("Turn All On".to_string(), off(String::new())), ("Turn All Off".into(), off(shortcuts::all().map(|s| s.id).collect::<Vec<_>>().join("\n")))];
                    if kept {
                        buttons.push(("Only Unused Keys".into(), off(shortcuts::only_free(&shortcuts::before().1))));
                    }
                    all.push(Section { rows: vec![row("", Control::Buttons(buttons))], bare: true, ..Default::default() });
                }
                all.push(Section { title: title.to_string(), about: if n == 0 { "To change a shortcut, double click the key combination, and then type the new keys.".into() } else { String::new() }, rows, footer: if *title == "Windows" { "Control+Option and the mouse moves a window, the right button resizes it." } else { "" }.into(), ..Default::default() });
            }
            all.push(Section { rows: vec![row("Restore Defaults", Control::Reset(&["keys.set", "keys.off"]))], ..Default::default() });
            all
        }
        "mouse" => vec![
            Section {
                rows: vec![
                    slider("Tracking speed", "mouse.speed", (-1., 1.), ("Slow", "Fast"), 10),
                    switch("Natural scrolling", "mouse.natural"),
                    slider("Scrolling speed", "mouse.scroll", (0.2, 3.), ("Slow", "Fast"), 8),
                    popup("Primary button", "mouse.left_handed", &[("Left", json!(false)), ("Right", json!(true))]),
                ],
                ..Default::default()
            },
            Section {
                rows: vec![Row { below: "The window below the pointer gets the keyboard, without a click".into(), ..switch("Focus follows the mouse", "mouse.focus") }],
                footer: "The menu bar then also changes to that window’s app on the way up to it.".into(),
                ..Default::default()
            },
            reset(MOUSE),
        ],
        "trackpad" => vec![
            Section {
                rows: vec![
                    switch("Tap to click", "trackpad.tap"),
                    popup("Secondary click", "trackpad.two_fingers", &[("Click with Two Fingers", json!(true)), ("Click in Bottom Right Corner", json!(false))]),
                    switch("Natural scrolling", "trackpad.natural"),
                    slider("Scrolling speed", "trackpad.scroll", (0.2, 3.), ("Slow", "Fast"), 8),
                ],
                ..Default::default()
            },
            reset(TRACKPAD),
        ],
        "general" => vec![Section { rows: INNER.iter().filter(|i| i.0 == "general").map(|(_, p)| Row { icon: Some((format!("settings/{}", p.id), 20.)), ..row(p.title, Control::Link(p.id.into(), String::new())) }).collect(), ..Default::default() }],
        "about" => about(now),
        "updates" => updates(now),
        "storage" => storage(now),
        "date" => date(now, id.split_once(':').map_or("", |i| i.1)),
        "language" => language(now),
        "login" => login(now, id.split_once(':').map_or("", |i| i.1)),
        "users" => users(now, id.split_once(':').map(|i| i.1)),
        "printers" => printers(now),
        _ => vec![],
    }
}

/// AboutExtension, 0x100028550: its parts in their order. What a computer doesn't tell has no row.
fn about(now: &System) -> Vec<Section> {
    let c = &now.computer;
    let fact = |title: &str, words: &str| (!words.is_empty()).then(|| row(title, Control::Fact(words.into())));
    let name = now.host.as_ref().map(|h| row("Name", Control::Entry("host", h.clone(), false, std::rc::Rc::new(|t| Act::Do(Job::HostName(t))))));
    let mut all = vec![
        Section { bare: true, rows: vec![Row { icon: Some((format!("dialogs/{}", if c.laptop { "macbookpro" } else { "imac" }), 128.)), ..row(&c.name, Control::Hero(c.name.clone(), String::new())) }], ..Default::default() },
        Section { rows: name.into_iter().chain([fact("Processor", &c.processor), fact("Graphics", &c.graphics), fact("Graphics driver", &c.driver), fact("Memory", &c.memory)].into_iter().flatten()).collect(), ..Default::default() },
        Section { title: "System".into(), rows: [fact(&c.system, " ")].into_iter().flatten().chain(c.versions.lines().filter_map(|l| l.split_once(' ')).filter_map(|(n, v)| fact(n, &format!("Version {v}")))).collect(), ..Default::default() },
        Section { title: "Displays".into(), rows: now.displays.iter().filter_map(|d| fact(&d.0, &d.1)).collect(), ..Default::default() },
    ];
    if let Some((name, free, size)) = &now.disk {
        all.push(Section { title: "Storage".into(), rows: vec![row(name, Control::Fact(format!("{} available of {}", bytes(*free), bytes(*size))))], ..Default::default() });
    }
    all.retain(|s| !s.rows.is_empty());
    all
}

/// LockScreen.appex, its table at 0x3a870: minutes until the display is off, and at 0x3a8f0 seconds until the password is asked for.
const OFF: [f64; 12] = [1., 2., 3., 5., 10., 20., 30., 60., 90., 120., 150., 180.];
const ASK: [f64; 7] = [5., 60., 300., 900., 3600., 14400., 28800.];

/// A pop-up with times: what is written, and how many seconds that is. The last choice is never.
fn times(title: &str, key: &'static str, before: &str, all: &[(f64, f64)], never: f64) -> Row {
    let mut choices: Choices = all.iter().map(|(v, s)| (format!("{before}{}", time(*s)), json!(v))).collect();
    choices.push(("Never".into(), json!(never)));
    let now = settings::number(key);
    if now != never && now != 0. && !all.iter().any(|a| a.0 == now) {
        let unit = all[0].1 / all[0].0;
        choices.insert(0, (format!("{before}{} (custom)", time(now * unit)), json!(now)));
    }
    row(title, Control::Popup(key, choices))
}
/// "1 hour, 30 minutes"
pub fn time(seconds: f64) -> String {
    let s = seconds as u64;
    let parts = [(s / 3600, "hour"), (s % 3600 / 60, "minute"), (s % 60, "second")];
    parts.iter().filter(|p| p.0 > 0).map(|(n, u)| format!("{n} {u}{}", if *n == 1 { "" } else { "s" })).collect::<Vec<_>>().join(", ")
}

/// Which picture stands behind everything, for one monitor or all.
fn wallpaper(monitor: &str, now: &System) -> Vec<Section> {
    let own = |m: &str| lines("wallpaper.monitors").into_iter().find_map(|l| l.split_once('=').filter(|(n, _)| *n == m).map(|(_, p)| p.to_string()));
    let shown = own(monitor).unwrap_or_else(|| settings::text("wallpaper.picture"));
    let shown = if shown.is_empty() { now.wallpaper.clone() } else { shown };
    let set = |file: &str| match monitor {
        "" => vec![("wallpaper.picture", json!(file)), ("wallpaper.monitors", json!(""))],
        m => {
            let mut all: Vec<String> = lines("wallpaper.monitors").into_iter().filter(|l| l.split_once('=').is_none_or(|(n, _)| n != m)).collect();
            all.push(format!("{m}={file}"));
            vec![("wallpaper.monitors", json!(all.join("\n")))]
        }
    };
    let mut rows = vec![popup("Picture", "wallpaper.fit", &[("Fill Screen", json!("fill")), ("Fit to Screen", json!("fit")), ("Stretch to Fill Screen", json!("stretch")), ("Center", json!("center"))])];
    if now.monitors.len() > 1 {
        let mut all = vec![("All Displays".to_string(), Act::Open("wallpaper".into()))];
        all.extend(now.monitors.iter().map(|m| (m.clone(), Act::Open(format!("wallpaper:{m}")))));
        let at = now.monitors.iter().position(|m| m == monitor).map_or(0, |i| i + 1);
        rows.insert(0, row("Display", Control::Choice(all, Some(at))));
    }
    if shown.is_empty() {
        return vec![Section { rows, ..Default::default() }];
    }
    let mut all = vec![
        Section { side: Some(shown.clone()), rows, ..Default::default() },
        Section { bare: true, rows: vec![row("", Control::Buttons(vec![("Add Photo…".into(), Act::Do(Job::AddPicture(monitor.into())))]))], ..Default::default() },
    ];
    let own = lines("wallpaper.added");
    for (title, files) in [("Your Photos", &own), ("Dynamic Wallpapers", &now.pictures.0), ("Pictures", &now.pictures.1)] {
        let files: Vec<&String> = files.iter().filter(|f| now.thumbs.get(*f).is_none_or(Option::is_some)).collect();
        if files.is_empty() {
            continue;
        }
        let at = files.iter().position(|f| **f == shown);
        let mut rows = vec![row("", Control::Tiles(files.iter().map(|f| (f.to_string(), Act::Set(set(f)))).collect(), at))];
        if title == "Your Photos" && let Some(i) = at {
            let left: Vec<&String> = own.iter().filter(|f| *f != files[i]).collect();
            let mut change = set("");
            change.push(("wallpaper.added", json!(left.into_iter().cloned().collect::<Vec<_>>().join("\n"))));
            rows.push(row("", Control::Buttons(vec![("Remove".into(), Act::Set(change))])));
        }
        all.push(Section { title: title.into(), bare: true, rows, ..Default::default() });
    }
    all
}

/// Battery, or Energy without one.
fn battery(now: &System) -> Vec<Section> {
    let mut all = vec![];
    if let Some(b) = &now.battery {
        let mut rows = vec![row("Battery Level", Control::Fact(format!("{}%", b.level))), row("Status", Control::Fact(b.state.into()))];
        if let Some(h) = b.health {
            rows.push(row("Maximum Capacity", Control::Fact(format!("{h}%"))));
        }
        all.push(Section { rows, footer: "How much the battery still holds, compared with a new one. The less it is, the sooner it has to be charged again.".into(), ..Default::default() });
        if b.health.is_none() {
            all[0].footer.clear();
        }
    }
    if let Some((mode, modes)) = &now.power {
        let names = [("power-saver", "Low Power"), ("balanced", "Automatic"), ("performance", "High Power")];
        let choices: Vec<_> = names.iter().filter(|n| modes.iter().any(|m| m == n.0)).map(|(id, t)| (t.to_string(), Act::Do(Job::PowerMode(id)))).collect();
        let at = names.iter().filter(|n| modes.iter().any(|m| m == n.0)).position(|n| n.0 == mode);
        let below = match mode.as_str() {
            "power-saver" => "Uses less energy, and the fans stay quieter.",
            "performance" => "All the power there is, for heavy work. The fans can get louder.",
            _ => "As much power as is needed at the moment, and no more.",
        };
        all.push(Section { rows: vec![row("Energy Mode", Control::Choice(choices, at))], footer: below.into(), ..Default::default() });
    }
    if settings::session() {
        let sleeps = [("Sleep on battery when inactive", "energy.sleep_battery"), ("Sleep on power adapter when inactive", "energy.sleep_mains")];
        all.push(Section {
            rows: sleeps.into_iter().filter(|s| now.battery.is_some() || s.1 == "energy.sleep_mains").map(|(t, k)| times(if now.battery.is_some() { t } else { "Sleep when inactive" }, k, "After ", &OFF.map(|m| (m, m * 60.)), 0.)).collect(),
            footer: "The computer never sleeps before its display. When the display goes off is in Lock Screen.".into(),
            ..Default::default()
        });
    }
    if now.battery.is_some() && settings::on("bar.own") {
        all.push(Section { rows: vec![switch("Show percentage in the menu bar", "bar.battery-percent")], ..Default::default() });
    }
    if all.is_empty() {
        all.push(Section { rows: vec![row("Energy", Control::Fact("Your own desktop decides this".into()))], ..Default::default() });
    }
    all
}

/// SoftwareUpdateSettings.appex.
fn updates(now: &System) -> Vec<Section> {
    let mut all: Vec<Section> = vec![];
    if let Some((have, new)) = &now.ours {
        let text = match new {
            // By their numbers: 0.10.0 comes after 0.9.0
            Some(n) if numbers(n) > numbers(have) => format!("Version {n} is available"),
            Some(_) => "Up to date".into(),
            None => "Unable to check for a newer version".into(),
        };
        let mut rows = vec![Row { icon: Some(("settings/updates".into(), 32.)), below: text, ..row(&format!("LiquidNix {have}"), Control::Fact(String::new())) }];
        rows.push(Row { below: "Once a day. Nothing is installed without you.".into(), ..switch("Tell me about new versions", "updates.check") });
        all.push(Section { rows, ..Default::default() });
        if new.as_ref().is_some_and(|n| numbers(n) > numbers(have)) {
            all.push(Section { rows: vec![row("", Control::Buttons(vec![("Update LiquidNix".into(), Act::Do(Job::Run(crate::apps::UPDATE_OURS.into())))]))], bare: true, ..Default::default() });
        }
    }
    all.extend(system_updates(now));
    all
}
fn numbers(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}
fn system_updates(now: &System) -> Vec<Section> {
    let named = |c: &super::about::Computer| if c.system.is_empty() { "The system".to_string() } else { c.system.clone() };
    match &now.updates {
        None => told("Checking for updates…", ""),
        Some(Err(e)) => vec![Section { rows: vec![Row { below: e.clone(), ..row("Unable to check for updates", Control::Fact(String::new())) }], ..Default::default() }],
        Some(Ok(all)) if all.is_empty() => vec![Section { rows: vec![Row { icon: Some(("settings/updates".into(), 32.)), below: named(&now.computer), ..row("Your computer is up to date", Control::Fact(String::new())) }], ..Default::default() }],
        Some(Ok(all)) => vec![
            Section { rows: vec![Row { icon: Some(("settings/updates".into(), 32.)), below: format!("{} update{} available", all.len(), if all.len() == 1 { "" } else { "s" }), ..row(&named(&now.computer), Control::Fact(String::new())) }], ..Default::default() },
            Section { rows: vec![row("", Control::Buttons(vec![("Update Now".into(), Act::Do(Job::Run(crate::apps::UPDATE.into())))]))], bare: true, ..Default::default() },
            Section { title: "Updates".into(), rows: all.iter().map(|(n, old, new)| row(n, Control::Fact(format!("{old} → {new}")))).collect(), ..Default::default() },
        ],
    }
}
/// Storage.appex, with the gauge of StorageUI.
fn storage(now: &System) -> Vec<Section> {
    use super::general::bytes;
    let Some(all) = &now.storage else { return told("Calculating…", "") };
    all.iter().flat_map(|v| {
        let first = Section {
            rows: vec![row(&v.name, Control::Fact(format!("{} of {} used", bytes(v.size - v.free.min(v.size)), bytes(v.size)))), row("", Control::Gauge(v.parts.clone(), v.size))],
            footer: format!("{} available", bytes(v.free)), ..Default::default()
        };
        [first, Section { rows: v.parts.iter().map(|(n, b)| row(n, Control::Fact(bytes(*b)))).collect(), ..Default::default() }]
    }).collect()
}
/// DateAndTime.appex, 0x10000f010.
fn date(now: &System, which: &str) -> Vec<Section> {
    let Some(c) = &now.clock else { return told("Date and time", "") };
    let city = |z: &str| z.rsplit('/').next().unwrap_or(z).replace('_', " ");
    if let Some(place) = which.strip_prefix("zone") {
        let zones = super::general::zones();
        let place = place.trim_start_matches(':');
        let rows = if place.is_empty() {
            let mut parts: Vec<&str> = zones.iter().filter_map(|z| z.split('/').next()).collect();
            parts.dedup();
            parts.into_iter().map(|p| row(p, Control::Link(format!("date:zone:{p}"), if c.zone.starts_with(&format!("{p}/")) { city(&c.zone) } else { String::new() }))).collect()
        } else {
            zones.iter().filter(|z| z.starts_with(&format!("{place}/"))).map(|z| row(&z[place.len() + 1..].replace('_', " ").replace('/', ", "), Control::Pick(*z == c.zone, Act::Do(Job::Zone(z.clone()))))).collect()
        };
        return vec![Section { rows, ..Default::default() }];
    }
    let mut first = vec![];
    if c.can {
        first.push(row("Set time and date automatically", Control::Turn(c.itself, Act::Do(Job::TimeItself(!c.itself)))));
    }
    first.push(row("Date and time", if c.itself { Control::Fact(c.said.clone()) } else { Control::Entry("time", c.now.clone(), false, std::rc::Rc::new(|t| Act::Do(Job::Time(t)))) }));
    vec![
        Section { rows: first, ..Default::default() },
        Section { rows: vec![switch("24-hour time", "clock.24h")], ..Default::default() },
        Section { rows: vec![row("Time zone", Control::Fact(c.zone.clone())), row("Closest city", Control::Link("date:zone".into(), city(&c.zone)))], ..Default::default() },
    ]
}
/// Localization.appex, 0x10000c610: the languages, then region and formats, then how they look.
fn language(now: &System) -> Vec<Section> {
    let Some(l) = &now.language else { return told("Preferred Languages", "") };
    let several = |name: &str| l.has.iter().filter(|h| h.1 == name).count() > 1;
    let rows = l.has.iter().map(|(id, name, region)| {
        let title = if several(name) { format!("{name} ({region})") } else { name.clone() };
        let act = Act::Ask(Box::new(Question {
            title: format!("Would you like to use {title} as your primary language?"), text: "Applications use the new language after you log out and in again.".into(), yes: format!("Use {title}"), act: Some(Act::Do(Job::Locale(id.clone(), false))), ..Default::default()
        }));
        row(&title, Control::Pick(*id == l.language, act))
    }).collect();
    let mut regions: Vec<_> = l.has.iter().map(|(id, _, region)| (region.clone(), Act::Do(Job::Locale(id.clone(), true)), id)).collect();
    regions.sort_by(|a, b| a.0.cmp(&b.0));
    let at = regions.iter().position(|r| *r.2 == l.region);
    vec![
        Section { title: "Preferred Languages".into(), rows, footer: "These are the languages that are installed. Others are chosen in /etc/locale.gen.".into(), ..Default::default() },
        Section { rows: std::iter::once(row("Region", Control::Choice(regions.into_iter().map(|r| (r.0, r.1)).collect(), at))).chain(l.samples.iter().map(|(n, t)| row(n, Control::Fact(t.clone())))).collect(), ..Default::default() },
    ]
}
/// LoginItems.appex, 0x100012fa0.
fn login(now: &System, which: &str) -> Vec<Section> {
    if which == "add" {
        return vec![Section { rows: now.apps.iter().filter(|a| !now.login.iter().any(|l| l.id == a.2)).map(|(name, icon, id)| Row { icon: Some((format!("app:{icon}"), 32.)), ..row(name, Control::Thing(Thing { button: Some(("Add".into(), Act::Both(vec![Act::Do(Job::AddLogin(id.clone())), Act::Open(format!("login:{id}"))]))), ..Default::default() })) }).collect(), ..Default::default() }];
    }
    let (own, others): (Vec<_>, Vec<_>) = now.login.iter().partition(|l| l.own && l.on);
    let lines = own.iter().map(|l| Line { name: l.name.clone(), kind: "Application".into(), icon: Some(l.icon.clone()), act: Act::Swap(format!("login:{}", l.id)) }).collect();
    let at = own.iter().position(|l| l.id == which);
    let mut all = vec![Section {
        title: "Open at Login".into(), about: "These open by themselves when you log in.".into(),
        rows: vec![row("", Control::Table(("Item", "Kind"), lines, at)), row("", Control::PlusMinus(Some(Act::Open("login:add".into())), at.map(|i| Act::Do(Job::RemoveLogin(own[i].id.clone())))))], ..Default::default()
    }];
    if !others.is_empty() {
        all.push(Section {
            title: "App Background Activity".into(), about: "Programs that came with the system or with apps, and start when you log in.".into(),
            rows: others.iter().map(|l| Row { icon: Some((format!("app:{}", l.icon), 32.)), below: l.about.clone(), ..row(&l.name, Control::Turn(l.on, Act::Do(Job::SwitchLogin(l.id.clone(), !l.on)))) }).collect(), ..Default::default()
        });
    }
    all
}
/// UsersGroups.appex.
fn users(now: &System, which: Option<&str>) -> Vec<Section> {
    use super::general::UserChange;
    let Some(all) = &now.users else { return told("Users & Groups", "AccountsService was not found") };
    if which == Some("new") {
        return new_user();
    }
    let face = |u: &super::general::User, size: f64| Some((format!("face:{}", u.picture), size));
    let Some(u) = which.and_then(|w| all.iter().find(|u| u.id.to_string() == w)) else {
        return vec![Section { rows: all.iter().map(|u| Row { icon: face(u, 32.), below: if u.admin { "Admin" } else { "Standard" }.into(), ..row(&u.name, Control::Thing(Thing { info: Some(Act::Open(format!("users:{}", u.id))), ..Default::default() })) }).collect(), ..Default::default() },
            Section { rows: vec![row("", Control::Buttons(vec![("Add User…".into(), Act::Both(vec![Act::NewUser(Default::default()), Act::Open("users:new".into())]))]))], bare: true, ..Default::default() }];
    };
    let path = u.path.clone();
    let mut change = Act::Do(Job::User(u.path.clone(), UserChange::Admin(!u.admin)));
    if u.me && u.admin {
        change = Act::Ask(Box::new(Question { title: "Stop administering this computer?".into(), text: "You will not be able to change it any more without the password of another administrator.".into(), yes: "Stop".into(), act: Some(change), lossy: true, ..Default::default() }));
    }
    let mut buttons = vec![("Change Picture…".to_string(), Act::Do(Job::UserPicture(u.path.clone())))];
    if u.me {
        buttons.push(("Change Password…".into(), Act::Do(Job::Run("exec ${TERMINAL:-kitty} sh -c 'passwd; echo; echo Press Return to close; read -r _'".into()))));
    } else {
        let title = format!("Delete the user account “{}”?", u.name);
        let text = "The home folder stays where it is. An administrator can delete it later.".into();
        let gone = Act::Both(vec![Act::Do(Job::DeleteUser(u.id)), Act::Open("users".into())]);
        buttons.push(("Delete User…".into(), Act::Ask(Box::new(Question { title, text, yes: "Delete User".into(), act: Some(gone), lossy: true, ..Default::default() }))));
    }
    vec![
        Section { rows: vec![
            Row { icon: face(u, 32.), below: if u.admin { "Admin" } else { "Standard" }.into(), ..row(&u.name, Control::Fact(String::new())) },
            row("Full name", Control::Entry("fullname", u.name.clone(), false, std::rc::Rc::new(move |t| Act::Do(Job::User(path.clone(), UserChange::Name(t)))))),
            row("User name", Control::Fact(u.login.clone())), row("User ID", Control::Fact(u.id.to_string())),
        ], ..Default::default() },
        Section { rows: vec![row("Allow this user to administer this computer", Control::Turn(u.admin, change))], ..Default::default() },
        Section { rows: vec![row("", Control::Buttons(buttons))], bare: true, ..Default::default() },
    ]
}
/// The Mac's window for this is not in UsersGroups.appex. What it asks for is known, the order and the look are those of our other pages.
fn new_user() -> Vec<Section> {
    use super::general::{NEW_USER, NewUser, Secret, login_for};
    let now = NEW_USER.lock().unwrap().clone();
    let kind = |title: &str, admin: bool| (title.to_string(), Act::NewUser(Box::new(NewUser { admin, ..now.clone() })));
    let entry = |id: &'static str, title: &str, words: &str, secret: bool, put: fn(&mut NewUser, String)| {
        // What was typed in the other fields since counts too
        row(title, Control::Entry(id, words.into(), secret, std::rc::Rc::new(move |t| { let mut new = NEW_USER.lock().unwrap().clone(); put(&mut new, t); Act::NewUser(Box::new(new)) })))
    };
    vec![
        Section { rows: vec![row("New user", Control::Choice(vec![kind("Administrator", true), kind("Standard", false)], Some(!now.admin as usize)))], ..Default::default() },
        Section { rows: vec![
            entry("new-name", "Full name", &now.name, false, |n, t| { if n.login == login_for(&n.name) { n.login = login_for(&t); } n.name = t; }),
            entry("new-login", "User name", &now.login, false, |n, t| n.login = t.trim().into()),
            entry("new-password", "Password", &now.password.0, true, |n, t| n.password = Secret(t)),
            entry("new-again", "Verify", &now.again.0, true, |n, t| n.again = Secret(t)),
        ], ..Default::default() },
        Section { rows: vec![row("", Control::Buttons(vec![("Create User".into(), Act::AddUser)]))], bare: true, ..Default::default() },
    ]
}
/// PrinterScannerSettings.appex.
fn printers(now: &System) -> Vec<Section> {
    let Some(all) = &now.printers else { return told("Printers", "CUPS was not found") };
    let add = Section { rows: vec![row("", Control::Buttons(vec![("Add Printer, Scanner, or Fax…".into(), Act::Do(Job::Run("command -v system-config-printer >/dev/null && exec system-config-printer; exec xdg-open http://localhost:631/admin".into())))]))], bare: true, ..Default::default() };
    if all.is_empty() {
        return vec![told("No Printers", "").remove(0), add];
    }
    let choices = all.iter().map(|p| (p.name.replace('_', " "), Act::Do(Job::FirstPrinter(p.name.clone())))).collect();
    vec![
        Section { rows: vec![row("Default printer", Control::Choice(choices, all.iter().position(|p| p.first)))], ..Default::default() },
        Section { title: "Printers".into(), rows: all.iter().map(|p| Row { icon: Some(("app:printer".into(), 32.)), below: p.state.clone(), ..row(&p.name.replace('_', " "), Control::Fact(String::new())) }).collect(), ..Default::default() },
        add,
    ]
}
/// A setting of ours, or what Hyprland has if it is not set.
pub fn given(key: &str, option: &str) -> String {
    let own = settings::text(key);
    if own.is_empty() { crate::options::current(option).and_then(|v| v.as_str().map(Into::into)).unwrap_or_default() } else { own }
}
/// KeyboardSettings.appex, "Input Sources": the list, and the languages to add. `which` is the chosen one.
fn inputs(which: &str) -> Vec<Section> {
    use super::general::{halves, layout_name, layouts, sources};
    let now = sources(&given("keyboard.layouts", "input:kb_layout"), &given("keyboard.variants", "input:kb_variant"));
    let put = |all: Vec<String>| {
        let (l, v) = halves(&all);
        Act::Set(vec![("keyboard.layouts", json!(l)), ("keyboard.variants", json!(v))])
    };
    if which == "add" {
        // X11 keymaps hold four
        return vec![Section { rows: layouts().iter().filter(|l| !now.contains(&l.0)).map(|(id, name)| row(name, Control::Thing(Thing { button: Some(("Add".into(), Act::Both(vec![put(now.iter().cloned().chain([id.clone()]).collect()), Act::Open(format!("keyboard:{id}"))]))), ..Default::default() }))).collect(), ..Default::default() }];
    }
    let at = now.iter().position(|l| l == which);
    let lines = now.iter().map(|l| Line { name: layout_name(l), kind: l.clone(), icon: None, act: Act::Swap(format!("keyboard:{l}")) }).collect();
    let less = at.filter(|_| now.len() > 1).map(|i| put(now.iter().enumerate().filter(|(j, _)| *j != i).map(|l| l.1.clone()).collect()));
    let mut all = vec![Section { rows: vec![row("", Control::Table(("Input Source", "Layout"), lines, at)), row("", Control::PlusMinus((now.len() < 4).then(|| Act::Open("keyboard:add".into())), less))], ..Default::default() }];
    if now.len() > 1 {
        all.push(Section { rows: vec![popup("Next input source", "keyboard.switch", &[("Off", json!("")), ("Meta+Space", json!("grp:win_space_toggle")), ("Control+Shift", json!("grp:ctrl_shift_toggle")), ("Alt+Shift", json!("grp:alt_shift_toggle")), ("Caps Lock", json!("grp:caps_toggle"))])], ..Default::default() });
    }
    all
}

/// Only one is asked about at a time, and a new scale or place can be seen, so that is not asked about.
fn trial(all: &[Screen], new: Screen) -> Act {
    Act::Do(Job::Screens(super::screens::with(all, new), true))
}
fn hertz(rate: f64) -> String {
    if (rate - rate.round()).abs() < 0.02 { format!("{} Hertz", rate.round()) } else { format!("{rate:.2} Hertz") }
}
/// DisplaysExt.appex: ResolutionModuleView, RefreshRateModuleView, RotationModuleView, PickerView, DisplayOptionsView.
fn displays(now: &System, which: &str) -> Vec<Section> {
    let Some(all) = now.screens.as_ref().filter(|a| !a.is_empty()) else { return told("Displays", "Gathering displays data…") };
    if which == "arrange" {
        return vec![Section {
            rows: vec![row("", Control::Screens(all.clone(), usize::MAX, true))],
            footer: "Drag the displays to where they stand on your desk.".into(), ..Default::default()
        }];
    }
    if which == "night" {
        // DisplaysExt/NightShiftView.swift
        let time = |id: &'static str, key: &'static str| Control::Entry(id, settings::text(key), false, std::rc::Rc::new(move |t: String| {
            // What is no time is not taken
            Act::Set(vec![(key, json!(if t.trim().split_once(':').is_some_and(|(h, m)| h.parse::<u32>().is_ok_and(|h| h < 24) && m.len() == 2 && m.parse::<u32>().is_ok_and(|m| m < 60)) { t.trim().to_string() } else { settings::text(key) }))])
        }));
        let mut rows = vec![popup("Schedule", "night.schedule", &[("Off", json!("off")), ("Custom", json!("custom"))])];
        if settings::text("night.schedule") == "custom" {
            rows.push(row("From", time("from", "night.from")));
            rows.push(row("To", time("to", "night.to")));
        }
        rows.push(switch("Turn on until tomorrow", "night.on"));
        return vec![
            Section { about: "Makes the colors of the display warmer in the evening, with less blue light before you go to bed.".into(), title: "Night Shift".into(), rows, ..Default::default() },
            Section { rows: vec![slider("Color temperature", "night.warmth", (0., 1.), ("Less Warm", "More Warm"), 0)], footer: if settings::number("night.warmth") > 0.75 { "With very warm colors, things that move can look a little different.".into() } else { String::new() }, ..Default::default() },
        ];
    }
    let i = all.iter().position(|s| s.name == which).unwrap_or(0);
    let s = &all[i];
    let mut out = vec![Section { rows: vec![row("", Control::Screens(all.clone(), i, false))], bare: true, ..Default::default() }];
    if all.len() > 1 {
        let first = settings::text("dock.monitors") == s.name;
        let mut ways = vec![
            ("Main display".to_string(), Act::Set(vec![("dock.monitors", json!(s.name))])),
            ("Extended display".to_string(), if s.mirrors.is_some() { Act::Do(Job::Screens(unmirrored(all, i), false)) } else { Act::Set(vec![("dock.monitors", json!(""))]) }),
        ];
        let others: Vec<_> = all.iter().filter(|o| o.name != s.name && o.mirrors.is_none()).collect();
        ways.extend(others.iter().map(|o| {
            let new = super::screens::with(all, Screen { mirrors: Some(o.name.clone()), ..s.clone() });
            (format!("Mirror for {}", o.title()), Act::Do(Job::Screens(new, false)))
        }));
        let at = match &s.mirrors {
            Some(m) => others.iter().position(|o| &o.name == m).map(|i| i + 2),
            None => Some(!first as usize),
        };
        out.push(Section { rows: vec![row("Use as", Control::Choice(ways, at))], footer: if first { "The Dock is on this display.".into() } else { String::new() }, ..Default::default() });
    }
    let (scales, listed) = (s.scales(), settings::on("displays.list"));
    let same = |a: f64, b: f64| (a - b).abs() < 0.005;
    let scaled = |k: f64| Act::Do(Job::Screens(super::screens::with(all, Screen { scale: k, ..s.clone() }), false));
    let points = s.points();
    let fits = format!("Looks like {} × {}. ", points.0, points.1);
    if listed {
        let mut rows: Vec<Row> = vec![row("Resolution", Control::Choice(s.sizes().into_iter().map(|z| (format!("{} × {}", z.0, z.1), trial(all, s.sized(z)))).collect(), s.sizes().iter().position(|z| *z == s.size)))];
        rows.push(row("Scale", Control::Choice(s.whole().into_iter().filter(|k| s.size.0 as f64 / k >= 640.).map(|k| (format!("{:.0} %", k * 100.), scaled(k))).collect(), s.whole().iter().position(|k| same(*k, s.scale)))));
        out.push(Section { rows, footer: fits, ..Default::default() });
    } else if scales.len() > 1 {
        // The pictures in the middle when there are fewer than five. The Mac's fifth has the largest text
        let from = 5 - (5 - scales.len()) / 2;
        let of = |k: f64| scales.iter().position(|s| same(*s, k));
        out.push(Section { rows: vec![row("", Control::Sizes(scales.iter().enumerate().map(|(i, k)| (from - i, scaled(*k))).collect(), of(s.scale), of(s.usual())))], footer: fits, ..Default::default() });
    }
    let mut rows = vec![];
    if s.can_hdr {
        rows.push(row("High Dynamic Range", Control::Turn(s.hdr, trial(all, Screen { hdr: !s.hdr, ..s.clone() }))));
    }
    let rates = s.rates();
    if !rates.is_empty() {
        let at = rates.iter().enumerate().min_by(|a, b| (a.1 - s.rate).abs().total_cmp(&(b.1 - s.rate).abs())).map(|r| r.0);
        rows.push(row("Refresh rate", Control::Choice(rates.iter().map(|r| (hertz(*r), trial(all, Screen { rate: *r, ..s.clone() }))).collect(), at)));
    }
    rows.push(row("Rotation", Control::Choice(["Standard", "90°", "180°", "270°"].iter().enumerate().map(|(t, n)| (n.to_string(), trial(all, Screen { turn: t as u8, ..s.clone() }))).collect(), Some(s.turn as usize))));
    let note = if settings::session() { "" } else { "This session has its own Hyprland configuration, so changes last until that is read again." };
    out.push(Section { rows, footer: note.into(), ..Default::default() });
    out.push(Section { rows: vec![switch("Show resolutions as list", "displays.list")], ..Default::default() });
    let mut buttons = vec![("Night Shift…".to_string(), Act::Open("displays:night".into()))];
    if all.iter().filter(|s| s.mirrors.is_none()).count() > 1 {
        buttons.insert(0, ("Arrange…".to_string(), Act::Open("displays:arrange".into())));
    }
    out.push(Section { rows: vec![row("", Control::Buttons(buttons))], bare: true, ..Default::default() });
    out
}
/// The shortcuts of the person's own Hyprland configuration, by the heading that some give them in brackets: "[Launcher|Apps] terminal emulator".
fn before() -> Vec<Section> {
    let (problem, all) = shortcuts::before();
    let set = |ids: &[String], on: bool| Act::Set(vec![("keys.previous.set", json!(shortcuts::before_with(ids, on)))]);
    let ids: Vec<String> = all.iter().map(|b| b.id.clone()).collect();
    let mut out = vec![Section {
        title: "From ~/.config/hypr/hyprland.lua".into(),
        about: "The file is only read, and everything else in it stays out of LiquidNix.".into(),
        rows: vec![row("", Control::Buttons(vec![("Turn All On".into(), set(&ids, true)), ("Turn All Off".into(), set(&ids, false))]))],
        footer: if !problem.is_empty() { format!("Not all of the file could be read: {problem}") } else if all.is_empty() { "There are no shortcuts in it.".into() } else { String::new() },
        bare: true, ..Default::default()
    }];
    let mut groups: Vec<(String, Vec<Row>)> = vec![];
    for b in &all {
        let (group, name) = b.text.strip_prefix('[').and_then(|t| t.split_once(']')).map_or(("Shortcuts".to_string(), b.text.as_str()), |(g, n)| (g.replace('|', ", "), n.trim()));
        let mut letters = name.chars();
        let name = letters.next().map_or("No description".to_string(), |l| l.to_uppercase().chain(letters).collect());
        // Ours goes first where both have the same keys
        let above = settings::on("keys.on").then(|| shortcuts::above(&b.id)).flatten().filter(|_| b.on);
        let one = Row { below: above.map_or(String::new(), |s| format!("“{}” of LiquidNix has these keys", s.title)), ..row(&name, Control::Before(shortcuts::words(&b.id), b.on, set(std::slice::from_ref(&b.id), !b.on))) };
        match groups.iter_mut().find(|g| g.0 == group) {
            Some(g) => g.1.push(one),
            None => groups.push((group, vec![one])),
        }
    }
    out.extend(groups.into_iter().map(|(title, rows)| Section { title, rows, ..Default::default() }));
    out
}
/// Beside the others again, at the right.
fn unmirrored(all: &[Screen], i: usize) -> Vec<Screen> {
    let mut new = all.to_vec();
    new[i].mirrors = None;
    let right = all.iter().filter(|s| s.mirrors.is_none()).map(|s| s.at.0 + s.points().0).max().unwrap_or(0);
    super::screens::place(&new, i, (right, 0))
}

fn told(title: &str, text: &str) -> Vec<Section> {
    vec![Section { rows: vec![row(title, Control::Fact(text.into()))], ..Default::default() }]
}
/// The card at the top, with the page's icon.
fn top_card(icon: &str, title: &str, below: &str, on: bool, act: Act) -> Section {
    Section { rows: vec![Row { title: title.into(), below: below.into(), icon: Some((format!("settings/{icon}"), 32.)), control: Control::Turn(on, act) }], ..Default::default() }
}
fn forget_network(ssid: &str, id: &str) -> Act {
    Act::Ask(Box::new(Question {
        title: format!("Forget Wi‑Fi Network “{ssid}”?"), text: "Your computer will no longer join this Wi‑Fi network.".into(), yes: "Forget".into(), act: Some(Act::Do(Job::Forget(id.into()))), lossy: true, ..Default::default()
    }))
}
/// All of them, or one, or with an empty name what is behind "Advanced…".
fn wifi(now: &System, which: Option<&str>) -> Vec<Section> {
    let Some(wifi) = &now.wifi else { return told("Wi‑Fi", "No Wi‑Fi hardware installed") };
    let card = now.links.iter().flatten().find(|l| l.kind == "wifi");
    let known = |n: &super::connect::Network| n.known.clone().unwrap_or_default();
    match which {
        Some("") => {
            let mut all = vec![Section { title: "Known Networks".into(), rows: wifi.near.iter().chain(&wifi.away).filter(|n| n.known.is_some()).map(|n| Row {
                control: Control::Thing(Thing { menu: menu(n), ..Default::default() }), ..row(&n.ssid, Control::Fact(String::new()))
            }).collect(), ..Default::default() }];
            if let Some(c) = card.filter(|c| !c.hardware.is_empty()) {
                all.push(Section { rows: vec![row("Wi‑Fi MAC address", Control::Fact(c.hardware.clone()))], ..Default::default() });
            }
            return all;
        }
        Some(ssid) => {
            let Some(n) = wifi.near.iter().chain(&wifi.away).find(|n| n.ssid == ssid) else { return told(ssid, "Not in reach") };
            let mut all = vec![];
            if let Some((id, itself)) = &n.known {
                all.push(Section { rows: vec![row("Automatically join this network", Control::Turn(*itself, Act::Do(Job::JoinsItself(id.clone(), !itself))))], ..Default::default() });
            }
            if let Some(c) = card.filter(|_| n.used) {
                all.push(Section { rows: vec![row("IP address", Control::Fact(address(c))), row("Router", Control::Fact(c.router.clone())), row("Network Settings…", Control::Link(format!("network:{}", c.device), String::new()))], ..Default::default() });
            }
            let mut buttons = vec![];
            if n.known.is_some() {
                buttons.push(("Forget This Network…".to_string(), forget_network(ssid, &known(n).0)));
            }
            buttons.push(if n.used { ("Disconnect".to_string(), Act::Do(Job::Leave(known(n).0))) } else { ("Connect".to_string(), Act::Do(Job::Join(ssid.into()))) });
            all.push(Section { rows: vec![row("", Control::Buttons(buttons))], bare: true, ..Default::default() });
            return all;
        }
        None => {}
    }
    let mut all = vec![top_card("wifi", "Wi‑Fi", "The internet without a cable. Turn it on, and then choose a network below.", wifi.on, Act::Do(Job::WifiOn(!wifi.on)))];
    if !wifi.on {
        return all;
    }
    let waves = |n: &super::connect::Network| Some(match n.signal { 67.. => 3, 34.. => 2, _ => 1 });
    let line = |n: &super::connect::Network| Row {
        control: Control::Thing(Thing { locked: n.secure, waves: waves(n), button: Some(("Connect".into(), Act::Do(Job::Join(n.ssid.clone())))), menu: menu(n), ..Default::default() }), ..row(&n.ssid, Control::Fact(String::new()))
    };
    if let Some(n) = wifi.near.iter().find(|n| n.used) {
        let one = Thing { status: Some((true, "Connected".into())), locked: n.secure, waves: waves(n), button: Some(("Details…".into(), Act::Open(format!("wifi:{}", n.ssid)))), shown: true, ..Default::default() };
        all.push(Section { rows: vec![row(&n.ssid, Control::Thing(one))], ..Default::default() });
    }
    let (kept, others): (Vec<_>, Vec<_>) = wifi.near.iter().filter(|n| !n.used).partition(|n| n.known.is_some());
    if !kept.is_empty() {
        all.push(Section { title: "Known Networks".into(), rows: kept.into_iter().map(line).collect(), ..Default::default() });
    }
    let rows = if others.is_empty() { vec![row(if wifi.near.is_empty() { "Searching…" } else { "No Networks" }, Control::Fact(String::new()))] } else { others.into_iter().map(line).collect() };
    all.push(Section { title: "Other Networks".into(), rows, ..Default::default() });
    all.push(Section { rows: vec![row("", Control::Buttons(vec![("Advanced…".into(), Act::Open("wifi:".into()))]))], bare: true, ..Default::default() });
    all
}
/// Of a network's round button.
fn menu(n: &super::connect::Network) -> Vec<(String, Act)> {
    let details = ("Network Settings…".to_string(), Act::Open(format!("wifi:{}", n.ssid)));
    let Some((id, itself)) = &n.known else { return vec![details] };
    vec![
        ((if *itself { "Don’t Join Automatically" } else { "Join Automatically" }).into(), Act::Do(Job::JoinsItself(id.clone(), !itself))),
        ("Forget This Network…".into(), forget_network(&n.ssid, id)),
        details,
    ]
}

fn bluetooth(now: &System, which: Option<&str>) -> Vec<Section> {
    let Some(b) = &now.bluetooth else { return told("Bluetooth", "No Bluetooth hardware installed") };
    if let Some(address) = which {
        let Some(g) = b.gadgets.iter().find(|g| g.address == address) else { return told(address, "Not in reach") };
        let mut rows = vec![row("Status", Control::Fact(if g.connected { "Connected" } else { "Not Connected" }.into()))];
        rows.extend(g.battery.map(|p| row("Battery Level", Control::Fact(format!("{p}%")))));
        rows.push(row("Address", Control::Fact(g.address.clone())));
        let mut buttons = vec![];
        if g.paired {
            buttons.push(("Forget This Device…".to_string(), Act::Ask(Box::new(Question {
                title: format!("Are you sure you want to forget “{}”?", g.name), text: "It will not connect by itself any more. To use it again, pair it again.".into(),
                yes: "Forget Device".into(), act: Some(Act::Do(Job::Unpair(g.path.clone()))), lossy: true, ..Default::default()
            }))));
        }
        buttons.push(connects(g));
        return vec![Section { rows, ..Default::default() }, Section { rows: vec![row("", Control::Buttons(buttons))], bare: true, ..Default::default() }];
    }
    let mut act = Act::Do(Job::BluetoothOn(!b.on));
    if b.on && b.gadgets.iter().any(|g| g.connected && g.icon.starts_with("input-")) {
        act = Act::Ask(Box::new(Question {
            title: "Are you sure you want to turn Bluetooth off?".into(), text: "A keyboard, mouse or trackpad that uses Bluetooth stops working here.".into(), yes: "Turn Off".into(), act: Some(act), ..Default::default()
        }));
    }
    let mut first = top_card("bluetooth", "Bluetooth", "Headphones, keyboards, mice, controllers and other devices without a cable.", b.on, act);
    if !b.on {
        return vec![first];
    }
    first.footer = format!("While this page is open, other devices can find this computer as “{}”.", b.name);
    let line = |g: &super::connect::Gadget| {
        let state = if g.connected { g.battery.map_or("Connected".into(), |p| format!("Connected – {p}%")) } else if g.paired { "Not Connected".into() } else { String::new() };
        let one = Thing { button: Some(connects(g)), info: g.paired.then(|| Act::Open(format!("bluetooth:{}", g.address))), ..Default::default() };
        Row { title: g.name.clone(), below: state, icon: Some((format!("app:{}", if g.icon.is_empty() { "bluetooth" } else { &g.icon }), 32.)), control: Control::Thing(one) }
    };
    let (mine, near): (Vec<_>, Vec<_>) = b.gadgets.iter().partition(|g| g.paired);
    let or = |all: Vec<Row>, none: &str| if all.is_empty() { vec![row(none, Control::Fact(String::new()))] } else { all };
    vec![
        first,
        Section { title: "My Devices".into(), rows: or(mine.into_iter().map(line).collect(), "No Bluetooth Devices"), ..Default::default() },
        Section { title: "Nearby Devices".into(), rows: or(near.into_iter().map(line).collect(), "Searching…"), ..Default::default() },
    ]
}
fn connects(g: &super::connect::Gadget) -> (String, Act) {
    if g.connected { ("Disconnect".into(), Act::Do(Job::Disconnect(g.path.clone()))) } else { ("Connect".into(), Act::Do(Job::Connect(g.address.clone()))) }
}

fn card_name(l: &super::connect::Link) -> String {
    match l.kind.as_str() {
        "wifi" => "Wi‑Fi".into(),
        "ethernet" => "Ethernet".into(),
        _ if l.name.is_empty() => l.device.clone(),
        _ => l.name.clone(),
    }
}
/// Without the length of the network's part.
fn address(l: &super::connect::Link) -> String {
    l.addresses.first().map_or(String::new(), |a| a.split('/').next().unwrap_or_default().into())
}
fn network(now: &System, which: Option<&str>) -> Vec<Section> {
    let Some(links) = &now.links else { return told("Network", "NetworkManager was not found") };
    let Some(device) = which else {
        let rows: Vec<Row> = links.iter().map(|l| {
            let one = Thing { status: Some((l.connected, if l.connected { "Connected" } else { "Not connected" }.into())), open: Some(Act::Open(format!("network:{}", l.device))), ..Default::default() };
            Row { title: card_name(l), below: String::new(), icon: Some((format!("settings/{}", if l.kind == "wifi" { "wifi" } else if l.kind == "ethernet" { "ethernet" } else { "network" }), 32.)), control: Control::Thing(one) }
        }).collect();
        return if rows.is_empty() { told("Network", "No network hardware installed") } else { vec![Section { rows, ..Default::default() }] };
    };
    let Some(l) = links.iter().find(|l| l.device == device) else { return told(device, "Not connected") };
    let mut all = vec![];
    if !l.id.is_empty() {
        let mut rows = vec![];
        let set = |method: &'static str| Act::Do(Job::Address(l.clone(), super::connect::Field::Method(method)));
        let ways = [("auto", "Using DHCP"), ("manual", "Manually"), ("disabled", "Off")];
        rows.push(row("Configure IPv4", Control::Choice(ways.iter().map(|w| (w.1.to_string(), set(w.0))).collect(), ways.iter().position(|w| w.0 == l.method))));
        let bits = l.addresses.first().and_then(|a| a.split('/').nth(1)?.parse().ok()).unwrap_or(0);
        let facts = [("IP address", address(l)), ("Subnet mask", if bits > 0 { super::connect::mask(bits) } else { String::new() }), ("Router", l.router.clone())];
        for (i, (title, now)) in facts.into_iter().enumerate() {
            rows.push(row(title, if l.method == "manual" {
                let (l, field) = (l.clone(), [super::connect::Field::Ip as fn(String) -> _, super::connect::Field::Mask, super::connect::Field::Router][i]);
                Control::Entry(["ip", "mask", "router"][i], now, false, std::rc::Rc::new(move |t| Act::Do(Job::Address(l.clone(), field(t)))))
            } else {
                Control::Fact(now)
            }));
        }
        all.push(Section { title: "TCP/IP".into(), rows, ..Default::default() });
        let one = l.clone();
        all.push(Section {
            title: "DNS".into(), footer: "More than one is separated by commas. Without any here the network says which ones to use.".into(),
            rows: vec![row("DNS Servers", Control::Entry("dns", l.dns.join(", "), false, std::rc::Rc::new(move |t| Act::Do(Job::Address(one.clone(), super::connect::Field::Dns(t))))))], ..Default::default()
        });
    }
    if !l.addresses6.is_empty() {
        let list = l.addresses6.iter().map(|a| a.split('/').next().unwrap_or_default()).collect::<Vec<_>>().join("\n");
        all.push(Section { title: "IPv6".into(), rows: vec![row("IPv6 address", Control::Fact(list)), row("Router", Control::Fact(l.router6.clone()))], ..Default::default() });
    }
    all.push(Section { title: "Hardware".into(), rows: vec![row("MAC address", Control::Fact(l.hardware.clone())), row("MTU", Control::Fact(l.mtu.clone()))], ..Default::default() });
    all
}

/// What the Mac calls its alert sounds, and their files.
const ALERTS: [(&str, &str); 15] = [
    ("Boop", "Tink"), ("Breeze", "Blow"), ("Bubble", "Pop"), ("Crystal", "Glass"), ("Funky", "Funk"), ("Heroine", "Hero"), ("Jump", "Frog"), ("Mezzo", "Basso"),
    ("Pebble", "Bottle"), ("Pluck", "Purr"), ("Pong", "Morse"), ("Sonar", "Ping"), ("Sonumi", "Sosumi"), ("Submerge", "Submarine"), ("None", "None"),
];

/// Output and input are halves of one page.
fn sound(now: &System, input: bool) -> Vec<Section> {
    let Some(sound) = &now.sound else { return vec![Section { rows: vec![row("Sound", Control::Fact("No sound server was found".into()))], ..Default::default() }] };
    let halves = [("Output", "sound"), ("Input", "sound:input")].map(|(t, p)| (t.to_string(), Act::Swap(p.into())));
    let mut rows = vec![row("", Control::Segments(halves.into(), input as usize))];
    let all = if input { &sound.inputs } else { &sound.outputs };
    if all.is_empty() {
        rows.push(row(if input { "No audio input devices found" } else { "No audio output devices found" }, Control::Fact(String::new())));
    } else {
        let lines = all.iter().map(|p| Line { name: p.title.clone(), kind: p.kind.to_string(), icon: None, act: Act::Do(Job::Port(input, p.id.clone())) }).collect();
        rows.push(row("", Control::Table(("Name", "Type"), lines, all.iter().position(|p| p.chosen))));
    }
    if let Some(p) = all.iter().find(|p| p.chosen) {
        let level = |id: &'static str, title: &str, ends, at: f64, of: fn(f64, &super::connect::Port) -> (f64, Option<f64>)| {
            let p = p.clone();
            row(title, Control::Level(id, ends, at, std::rc::Rc::new(move |v| { let (l, b) = of(v, &p); Act::Do(Job::Volume(input, p.id.clone(), l, b)) })))
        };
        rows.push(level("volume", if input { "Input volume" } else { "Output volume" }, Ends::Speakers, p.level, |v, p| (v, p.balance)));
        rows.push(row("Mute", Control::Check(p.muted, Act::Do(Job::Mute(input, p.id.clone(), !p.muted)))));
        if let Some(b) = p.balance.filter(|_| !input) {
            // Near the middle it is the middle
            rows.push(level("balance", "Balance", Ends::Words("Left", "Right"), (b + 1.) / 2., |v, p| (p.level, Some(if (v - 0.5).abs() < 0.03 { 0. } else { v * 2. - 1. }))));
        }
    }
    vec![
        Section { title: "Sound Effects".into(), rows: vec![popup("Alert sound", "sound.alert", &ALERTS.map(|(name, file)| (name, file.into()))), switch("Play user interface sound effects", "sound.effects"), switch("Play feedback when volume is changed", "sound.feedback")], ..Default::default() },
        Section { title: "Output & Input".into(), rows, ..Default::default() },
    ]
}

/// Those that have sent one; or what one of them may do.
/// Which icons get macOS's tile (../glass_icon.rs). The Mac has no such page: there it is always done.
fn icons(now: &System) -> Vec<Section> {
    let on = settings::on("icons.glass");
    let mut all = vec![Section {
        rows: vec![switch("Convert icons to Liquid Glass", "icons.glass")],
        footer: if crate::glass_icon::possible() { "Icons of apps that weren’t made for the Mac get its tile, as macOS does it with icons that have none. The icons themselves are not changed: switch this off and they are as before." } else { "The program that draws the glass is missing. It comes with LiquidNix’s package." }.into(),
        ..Default::default()
    }];
    if !on {
        return all;
    }
    let kept = lines("icons.original");
    let with = |icon: &str, glass: bool| {
        let mut all: Vec<&str> = kept.iter().map(String::as_str).filter(|k| *k != icon).collect();
        if !glass {
            all.push(icon);
        }
        Act::Set(vec![("icons.original", json!(all.join("\n")))])
    };
    let rows: Vec<Row> = now.flat.iter().map(|(name, icon, ready)| {
        let made = if *ready { format!("{}/{}.png", crate::apps::glass_dir().display(), crate::apps::glass_name(icon)) } else { String::new() };
        row(name, Control::Pair([(format!("original:{icon}"), with(icon, false)), (made, with(icon, true))], !kept.contains(icon) as usize))
    }).collect();
    if rows.is_empty() {
        return all;
    }
    all.push(Section { title: "Apps".into(), about: "Click the icon you want: the original, or the one on the tile.".into(), rows, ..Default::default() });
    all.push(Section {
        rows: vec![row("", Control::Buttons(vec![
            ("All Original".into(), Act::Set(vec![("icons.original", json!(now.flat.iter().map(|f| f.1.as_str()).collect::<Vec<_>>().join("\n")))])),
            ("All Liquid Glass".into(), Act::Set(vec![("icons.original", json!(""))])),
        ]))],
        bare: true,
        ..Default::default()
    });
    all
}
fn notifications(app: Option<&str>) -> Vec<Section> {
    let with = |key: &'static str, app: &str, on: bool| {
        let mut all: Vec<String> = lines(key).into_iter().filter(|l| l != app).collect();
        if on {
            all.push(app.into());
        }
        (key, json!(all.join("\n")))
    };
    let Some(app) = app else {
        let mut apps = lines("notifications.apps");
        apps.sort_by_key(|a| a.to_lowercase());
        let rows: Vec<Row> = apps.into_iter().map(|a| {
            let how = if settings::listed("notifications.off", &a) { "Off" } else if settings::listed("notifications.center", &a) { "Notification Center" } else if settings::listed("notifications.stay", &a) { "Persistent" } else { "Temporary" };
            Row { icon: Some((format!("app:{}", a.to_lowercase()), 32.)), below: how.into(), ..row(&a, Control::Link(format!("notifications:{a}"), String::new())) }
        }).collect();
        let none = rows.is_empty();
        return vec![Section {
            title: "Application Notifications".into(),
            rows: if none { vec![row("No app has sent a notification yet", Control::Fact(String::new()))] } else { rows },
            ..Default::default()
        }];
    };
    let (off, center, stay) = (settings::listed("notifications.off", app), settings::listed("notifications.center", app), settings::listed("notifications.stay", app));
    let mut all = vec![Section { rows: vec![row("Allow notifications", Control::Turn(!off, Act::Set(vec![with("notifications.off", app, !off)])))], ..Default::default() }];
    if !off {
        let styles = [("Temporary", false, false), ("Persistent", false, true), ("Notification Center", true, false)];
        let at = styles.iter().position(|s| (s.1, s.2) == (center, stay && !center));
        all.push(Section {
            rows: vec![row("Alert Style", Control::Choice(styles.iter().map(|(t, c, s)| (t.to_string(), Act::Set(vec![with("notifications.center", app, *c), with("notifications.stay", app, *s)]))).collect(), at))],
            footer: "Temporary ones leave by themselves, persistent ones stay until you close them. All are kept in Notification Center.".into(),
            ..Default::default()
        });
    }
    all.push(Section { rows: vec![row("", Control::Buttons(vec![("Reset Notifications…".into(), Act::Set(["notifications.apps", "notifications.off", "notifications.center", "notifications.stay"].map(|k| with(k, app, false)).to_vec()))]))], bare: true, ..Default::default() });
    all
}

/// As the Finder counts: thousands, and one or two places after the point.
pub fn bytes(n: u64) -> String {
    let (mut v, mut i) = (n as f64, 0);
    while v >= 999.5 && i < 5 {
        (v, i) = (v / 1000., i + 1);
    }
    let places = match i { 0 | 1 => 0, 2 => 1, _ => 2 };
    let text = format!("{v:.places$}");
    let text = if places > 0 { text.trim_end_matches('0').trim_end_matches('.') } else { &text };
    format!("{text} {}", ["bytes", "KB", "MB", "GB", "TB", "PB"][i])
}

/// "nm-applet" stays, "Example_status_icon_1" is "Example".
fn readable(id: &str) -> String {
    id.split("_status_icon").next().unwrap_or(id).replace('_', " ")
}

/// Moves an item of the bar to a place and a number there, or out of the bar.
pub fn put(name: &str, to: Option<(&str, usize)>) -> Vec<(&'static str, Value)> {
    PLACES.iter().filter_map(|(key, _)| {
        let old = settings::text(key);
        let new = moved(&old, name, to.filter(|t| t.0 == *key).map(|t| t.1));
        (new.split_whitespace().ne(old.split_whitespace())).then(|| (*key, json!(new)))
    }).collect()
}
fn moved(old: &str, name: &str, to: Option<usize>) -> String {
    let old: Vec<&str> = old.split_whitespace().collect();
    let mut new: Vec<&str> = old.iter().filter(|n| **n != name).copied().collect();
    if let Some(at) = to {
        // Counted with the item itself, if it comes from the same place
        let before = old.iter().take(at).filter(|n| **n == name).count();
        new.insert((at - before).min(new.len()), name);
    }
    new.join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_key_exists() {
        for p in PANES.iter().flat_map(|g| g.iter()) {
            for s in sections(p.id, &System::default()) {
                assert!(!s.rows.is_empty() || p.id == "bar", "{}", p.id);
                for r in s.rows {
                    if let Control::Switch(k) | Control::Slider { key: k, .. } | Control::Popup(k, _) | Control::Pictures(k, _) = r.control {
                        assert!(settings::kind(k).is_some(), "{k}");
                    }
                }
            }
        }
    }
    #[test]
    fn items_move() {
        assert_eq!(moved("a b c", "a", Some(3)), "b c a");
        assert_eq!(moved("a b c", "c", Some(0)), "c a b");
        assert_eq!(moved("a b c", "b", None), "a c");
        assert_eq!(moved("d", "b", Some(usize::MAX)), "d b");
        assert_eq!(moved("a b c", "a", Some(1)), "a b c");
    }
}
