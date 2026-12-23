//! The menus of the window that has the focus, for our own menu bar. ../../plugin/AppMenus.cpp knows where an app
//! keeps them; here they are read from the app: com.canonical.dbusmenu (Qt, KDE, Electron) or org.gtk.Menus (GTK, LibreOffice). Without an answer the bar shows
//! its own File, Edit, View and Window.
use crate::{Action, Event, hypr, menu::Item, settings, tray};
use calloop::channel::Sender;
use std::{collections::{HashMap, HashSet}, sync::{Arc, Mutex, OnceLock, atomic::{AtomicBool, AtomicU64, Ordering::SeqCst}}, thread, time::Duration};
use zbus::{MatchRule, blocking::{Connection, MessageIterator, Proxy, connection}, interface, message::{Header, Type}, zvariant::{OwnedObjectPath, OwnedValue, Value}};

const REGISTRAR: &str = "com.canonical.AppMenu.Registrar";
/// How long the bar waits with the new app's name for its menus, so that both change at once.
const PATIENCE: Duration = Duration::from_millis(120);
/// Several changes in this time are read once.
const SETTLE: Duration = Duration::from_millis(80);

#[derive(Clone, Debug)]
pub struct Title {
    pub label: String,
    pub rows: Vec<Item>,
    /// The app's number for it, if it wants to know that it opens.
    id: Option<i32>,
}

#[cfg(test)]
impl Title {
    pub fn plain(label: &str) -> Self {
        Self { label: label.into(), rows: vec![], id: None }
    }
}

/// The app in front. Without `titles` it has none that we know of.
#[derive(Clone, Debug, Default)]
pub struct Front {
    pub class: String,
    pub window: String,
    pub titles: Vec<Title>,
}

impl Front {
    /// The same window.
    pub fn is(&self, other: &Self) -> bool {
        (&self.class, &self.window) == (&other.class, &other.window)
    }
}

pub fn on() -> bool {
    settings::on("bar.own") && settings::on("bar.app-menus")
}

/// Where an app keeps its menus.
#[derive(Clone, Debug, PartialEq)]
enum Source {
    Canonical(tray::Menu),
    Gtk(Gtk),
}
#[derive(Clone, Debug, PartialEq)]
struct Gtk {
    bus: String,
    menus: String,
    window: String,
    application: String,
}

impl Source {
    fn new(answer: &str) -> Option<Self> {
        let words: Vec<&str> = answer.split_whitespace().collect();
        match words[..] {
            ["kde", bus, path] if path.starts_with('/') => Some(Self::Canonical(tray::Menu::new(bus, path))),
            ["gtk", bus, menus, _, window, application] if menus.starts_with('/') => Some(Self::Gtk(Gtk { bus: bus.into(), menus: menus.into(), window: window.into(), application: application.into() })),
            _ => None,
        }
    }
    fn read(&self, bus: &Connection) -> zbus::Result<Vec<Title>> {
        match self {
            Self::Canonical(m) => Ok(m.titles(bus)?.into_iter().map(|(id, i)| Title { label: i.label, rows: i.sub, id: Some(id) }).collect()),
            Self::Gtk(g) => g.read(bus),
        }
    }
    /// Whether a signal from there may be about these menus. It names its sender by number.
    fn is(&self, path: &str) -> bool {
        match self {
            Self::Canonical(m) => m.path == path,
            Self::Gtk(g) => [&g.menus, &g.window, &g.application].contains(&&path.to_string()),
        }
    }
}

// -- GTK --

type Rows = Vec<HashMap<String, OwnedValue>>;
type Actions = HashMap<String, (bool, zbus::zvariant::Signature, Vec<OwnedValue>)>;

/// What a GTK app does when its row is chosen.
#[derive(Clone, Debug)]
pub struct Choice {
    bus: String,
    path: String,
    action: String,
    target: Option<Arc<OwnedValue>>,
}
impl Choice {
    pub fn run(self) {
        let Some(m) = MENUS.get() else { return };
        thread::spawn(move || {
            let target: Vec<Value> = self.target.iter().map(|t| Value::from((***t).try_clone().unwrap_or(Value::from(false)))).collect();
            let sent = Proxy::new(&m.bus, self.bus, self.path, "org.gtk.Actions").and_then(|p| p.call_noreply("Activate", &(self.action, target, HashMap::<&str, Value>::new())));
            if let Err(e) = sent {
                eprintln!("liquidnix-shell: a menu of an app: {e}");
            }
        });
    }
}

impl Gtk {
    fn read(&self, bus: &Connection) -> zbus::Result<Vec<Title>> {
        let p = Proxy::new(bus, self.bus.clone(), self.menus.clone(), "org.gtk.Menus")?;
        let mut all: HashMap<(u32, u32), Rows> = HashMap::new();
        let (mut asked, mut next) = (HashSet::new(), vec![0u32]);
        // A group is a part of the tree that is read at once; others are named in it
        for _ in 0..12 {
            if next.is_empty() {
                break;
            }
            asked.extend(next.iter().copied());
            let some: Vec<(u32, u32, Rows)> = p.call("Start", &(&next,))?;
            all.extend(some.into_iter().map(|(g, n, rows)| ((g, n), rows)));
            let named = all.values().flatten().flat_map(|r| [":section", ":submenu"].into_iter().filter_map(|k| link(r, k))).map(|l| l.0);
            next = named.filter(|g| !asked.contains(g)).collect::<HashSet<_>>().into_iter().collect();
        }
        let _ = p.call_noreply("End", &(asked.into_iter().collect::<Vec<_>>(),)); // Start counts how often it was called; `watch` holds one
        let actions = |path: &str| -> Actions {
            let ask = |path: &str| Proxy::new(bus, self.bus.clone(), path.to_string(), "org.gtk.Actions")?.call::<_, _, Actions>("DescribeAll", &());
            if path.starts_with('/') { ask(path).unwrap_or_default() } else { Actions::new() }
        };
        let known = [("win", &self.window), ("app", &self.application), ("unity", &self.menus)].map(|(name, path)| (name, path.as_str(), actions(path)));
        let titles = self.rows(&all, (0, 0), &known, 0).into_iter().filter(|i| !i.is_line() && !i.label.is_empty());
        Ok(titles.map(|i| Title { label: i.label, rows: i.sub, id: None }).collect())
    }

    fn rows(&self, all: &HashMap<(u32, u32), Rows>, of: (u32, u32), known: &[(&str, &str, Actions)], depth: usize) -> Vec<Item> {
        let mut out: Vec<Item> = vec![];
        if depth > 12 {
            return out; // it contains itself
        }
        for r in all.get(&of).into_iter().flatten() {
            let text = |key: &str| r.get(key).and_then(|v| <&str>::try_from(v).ok()).unwrap_or_default().to_string();
            if let Some(section) = link(r, ":section") {
                out.push(Item::line());
                if !text("label").is_empty() {
                    out.push(Item::heading(tray::label(&text("label"))));
                }
                out.extend(self.rows(all, section, known, depth + 1));
                out.push(Item::line());
                continue;
            }
            let label = tray::label(&text("label"));
            if let Some(sub) = link(r, ":submenu") {
                let rows = self.rows(all, sub, known, depth + 1);
                out.push(if rows.is_empty() { Item::off(label) } else { Item::sub(label, rows) });
                continue;
            }
            let name = text("action");
            let found = name.split_once('.').and_then(|(group, action)| {
                let (_, path, actions) = known.iter().find(|k| k.0 == group)?;
                Some((action, *path, actions.get(action)?))
            });
            let Some((action, path, (enabled, _, state))) = found else {
                if text("hidden-when") != "action-missing" {
                    out.push(Item::off(label));
                }
                continue;
            };
            if !enabled && text("hidden-when") == "action-disabled" {
                continue;
            }
            let target = r.get("target").map(|t| Arc::new(t.clone()));
            let on = match (state.first(), &target) {
                (Some(s), Some(t)) => **s == ***t,
                (Some(s), None) => bool::try_from(s).unwrap_or(false),
                _ => false,
            };
            let choice = Choice { bus: self.bus.clone(), path: path.into(), action: action.into(), target };
            let item = if *enabled { Item::new(label, Action::App(choice)) } else { Item::off(label) };
            out.push(item.checked(on).key(&accelerator(&text("accel"))));
        }
        tray::tidy(&mut out);
        out
    }
}
fn link(row: &HashMap<String, OwnedValue>, key: &str) -> Option<(u32, u32)> {
    row.get(key).and_then(|v| <(u32, u32)>::try_from(v.clone()).ok())
}
/// "<Primary><Shift>s"
fn accelerator(text: &str) -> String {
    let mut keys = vec![];
    let mut rest = text;
    while let Some((name, after)) = rest.strip_prefix('<').and_then(|r| r.split_once('>')) {
        keys.push(match name { "Primary" | "Control" | "Ctrl" | "Ctl" => "Control", "Alt" | "Mod1" => "Alt", "Shift" | "Shft" => "Shift", "Super" | "Meta" => "Super", other => other }.to_string());
        rest = after;
    }
    if rest.is_empty() {
        return String::new();
    }
    keys.push(rest.into());
    tray::shortcut(&keys)
}

// -- Which window --

struct Menus {
    bus: Connection,
    events: Sender<Event>,
    /// Counts what had the focus, so that an answer that comes too late is known.
    turn: AtomicU64,
    /// The turn whose answer the bar has.
    told: AtomicU64,
    now: Mutex<(Front, Option<Source>)>,
    /// By window, for the moment until it answers again.
    seen: Mutex<HashMap<String, Vec<Title>>>,
    settling: AtomicBool,
    /// Whether menus are asked for at the moment.
    on: AtomicBool,
    /// Who signed in with the registrar: the name on the bus, and the process.
    signed: Mutex<HashMap<String, u32>>,
}
static MENUS: OnceLock<Menus> = OnceLock::new();

/// Runs with the bar. Asks for menus, or no longer, as the settings say.
pub fn want(events: &Sender<Event>) {
    let wanted = on();
    if !wanted && MENUS.get().is_none() {
        return;
    }
    let events = events.clone();
    thread::spawn(move || {
        static STARTING: Mutex<()> = Mutex::new(());
        let _one = STARTING.lock().unwrap();
        if MENUS.get().is_none() {
            match start(events) {
                Ok(m) => _ = MENUS.set(m),
                Err(e) => return eprintln!("liquidnix-shell: no menus of apps: {e}"),
            }
            let m = MENUS.get().unwrap();
            listen(m);
        }
        let m = MENUS.get().unwrap();
        if m.on.swap(on(), SeqCst) == on() {
            return;
        }
        if on() {
            offer();
            if let Err(e) = m.bus.request_name(REGISTRAR) {
                eprintln!("liquidnix-shell: {REGISTRAR}: {e}"); // others have it; the apps that use Wayland's way still work
            }
        } else {
            hypr::request("liquidnix menus off");
            let _ = m.bus.release_name(REGISTRAR);
        }
        let front = hypr::json("activewindow");
        focus(m, front["class"].as_str().unwrap_or_default(), front["address"].as_str().unwrap_or_default());
    });
}
/// The plugin came, or came back.
pub fn offer() {
    if on() {
        hypr::request("liquidnix menus on");
    }
}

fn start(events: Sender<Event>) -> zbus::Result<Menus> {
    // An app that hangs keeps only its own menus from us
    let bus = connection::Builder::session()?.method_timeout(Duration::from_secs(2)).serve_at("/com/canonical/AppMenu/Registrar", Registrar)?.build()?;
    Ok(Menus {
        bus, events, turn: 0.into(), told: 0.into(), now: Default::default(), seen: Default::default(), settling: false.into(), on: false.into(), signed: Default::default(),
    })
}

fn listen(m: &'static Menus) {
    for name in ["com.canonical.dbusmenu", "org.gtk.Menus", "org.gtk.Actions"] {
        let rule = MatchRule::builder().msg_type(Type::Signal).interface(name).unwrap().build();
        let Ok(all) = MessageIterator::for_match_rule(rule, &m.bus, Some(64)) else { continue };
        thread::spawn(move || for signal in all.flatten() {
            let h = signal.header();
            let ours = h.path().is_some_and(|p| m.now.lock().unwrap().1.as_ref().is_some_and(|s| s.is(p)));
            if ours && !m.settling.swap(true, SeqCst) {
                thread::spawn(move || {
                    thread::sleep(SETTLE);
                    m.settling.store(false, SeqCst);
                    read(m, m.turn.load(SeqCst));
                });
            }
        });
    }
    let rule = MatchRule::builder().msg_type(Type::Signal).sender("org.freedesktop.DBus").unwrap().member("NameOwnerChanged").unwrap().build();
    if let Ok(all) = MessageIterator::for_match_rule(rule, &m.bus, Some(64)) {
        thread::spawn(move || for signal in all.flatten() {
            let Ok((name, _, new)) = signal.body().deserialize::<(String, String, String)>() else { continue };
            if new.is_empty() && let Some(pid) = m.signed.lock().unwrap().remove(&name) {
                hypr::request(&format!("liquidnix menus gone {pid}"));
            }
        });
    }
}

/// Another window has the focus. The bar hears of it from here, together with its menus.
pub fn front(events: &Sender<Event>, class: &str, window: &str) {
    if crate::bar::asks(class) {
        return;
    }
    match MENUS.get().filter(|m| m.on.load(SeqCst)) {
        Some(m) => focus(m, class, window),
        None => drop(events.send(Event::Front(Front { class: class.into(), window: window.into(), titles: vec![] }))),
    }
}
fn focus(m: &'static Menus, class: &str, window: &str) {
    let window = if window.is_empty() || window.starts_with("0x") { window.to_string() } else { format!("0x{window}") };
    let front = Front { class: class.into(), titles: m.seen.lock().unwrap().get(&window).cloned().unwrap_or_default(), window };
    let turn = {
        let mut now = m.now.lock().unwrap();
        *now = (front.clone(), None);
        m.turn.fetch_add(1, SeqCst) + 1
    };
    if !front.titles.is_empty() || front.window.is_empty() || !m.on.load(SeqCst) {
        m.told.store(turn, SeqCst);
        let _ = m.events.send(Event::Front(front));
    } else {
        thread::spawn(move || {
            thread::sleep(PATIENCE);
            let _now = m.now.lock().unwrap();
            if m.turn.load(SeqCst) == turn && m.told.swap(turn, SeqCst) != turn {
                let _ = m.events.send(Event::Front(front));
            }
        });
    }
    thread::spawn(move || read(m, turn));
}
/// An app came with its menus after its window had the focus.
pub fn again() {
    if let Some(m) = MENUS.get().filter(|m| m.on.load(SeqCst)) {
        thread::spawn(move || read(m, m.turn.load(SeqCst)));
    }
}

fn read(m: &'static Menus, turn: u64) {
    read_again(m, turn, 0);
}
/// `again`: how often it has failed so far.
fn read_again(m: &'static Menus, turn: u64, again: u32) {
    if m.turn.load(SeqCst) != turn {
        return;
    }
    let window = m.now.lock().unwrap().0.window.clone();
    if window.is_empty() || !m.on.load(SeqCst) {
        return;
    }
    let source = Source::new(&hypr::request(&format!("liquidnix menus of {window}")).unwrap_or_default());
    let titles = source.as_ref().map_or(Ok(vec![]), |s| s.read(&m.bus)).unwrap_or_else(|e| {
        // Electron says where its menus are before they are there
        if again < 5 {
            thread::spawn(move || {
                thread::sleep(Duration::from_millis(250 << again));
                read_again(m, turn, again + 1);
            });
        } else {
            eprintln!("liquidnix-shell: the menus of {}: {e}", m.now.lock().unwrap().0.class);
        }
        vec![]
    });
    let mut now = m.now.lock().unwrap();
    if m.turn.load(SeqCst) != turn {
        return;
    }
    {
        let mut seen = m.seen.lock().unwrap();
        if titles.is_empty() { seen.remove(&window) } else { seen.insert(window, titles.clone()) };
        if seen.len() > 64 {
            let there: HashSet<String> = hypr::clients().into_iter().map(|c| c.address).collect();
            seen.retain(|w, _| there.contains(w));
        }
    }
    (now.0.titles, now.1) = (titles, source);
    m.told.store(turn, SeqCst);
    let _ = m.events.send(Event::Front(now.0.clone()));
}

/// One of its titles opens: some apps fill it only now.
pub fn opens(title: &Title) {
    let (Some(m), Some(id)) = (MENUS.get(), title.id) else { return };
    let (turn, source) = (m.turn.load(SeqCst), m.now.lock().unwrap().1.clone());
    let Some(Source::Canonical(menu)) = source else { return };
    thread::spawn(move || {
        if menu.about(&m.bus, id) {
            read(m, turn);
        }
    });
}

// -- Where apps sign in --

struct Registrar;

#[interface(name = "com.canonical.AppMenu.Registrar")]
impl Registrar {
    async fn register_window(&self, _window: u32, path: OwnedObjectPath, #[zbus(header)] header: Header<'_>, #[zbus(connection)] bus: &zbus::Connection) {
        let Some(sender) = header.sender().map(|s| s.to_string()) else { return };
        let ask = bus.call_method(Some("org.freedesktop.DBus"), "/org/freedesktop/DBus", Some("org.freedesktop.DBus"), "GetConnectionUnixProcessID", &sender.as_str()).await;
        let Some(pid) = ask.ok().and_then(|a| a.body().deserialize::<u32>().ok()) else { return };
        if let Some(m) = MENUS.get() {
            m.signed.lock().unwrap().insert(sender.clone(), pid);
        }
        thread::spawn(move || {
            hypr::request(&format!("liquidnix menus register {pid} {sender} {}", path.as_str()));
            again();
        });
    }
    async fn unregister_window(&self, _window: u32) {}
    async fn get_menu_for_window(&self, _window: u32) -> zbus::fdo::Result<(String, OwnedObjectPath)> {
        Err(zbus::fdo::Error::Failed("only the menu bar knows".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_and_keys() {
        assert!(matches!(Source::new("kde :1.3 /MenuBar/2"), Some(Source::Canonical(_))));
        assert!(matches!(Source::new("gtk :1.5 /a/menus/menubar - /a/window/1 /a"), Some(Source::Gtk(g)) if g.window == "/a/window/1" && g.application == "/a"));
        assert!(Source::new("gtk :1.5 - /a/menus/appmenu - /a").is_none() && Source::new("").is_none());
        assert_eq!(["<Primary><Shift>s", "<Alt>Left", "F11", ""].map(accelerator), ["⌃⇧S", "⌥←", "F11", ""]);
    }
}
