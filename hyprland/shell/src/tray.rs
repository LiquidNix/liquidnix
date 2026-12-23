//! Apps that run without a window. A Wayland compositor only knows windows, but such an app shows an icon in the bar's tray (StatusNotifierItem), and the
//! owner of that icon is its process. macOS keeps the dot below an app until its process ends, so these get one, too, and Quit ends them.
use crate::{Action, apps::{self, App}, hypr, menu::Item, settings};
use std::{collections::HashMap, fs, sync::mpsc, thread, time::Duration};
use zbus::{blocking::{Connection, MessageIterator, connection, fdo::DBusProxy, Proxy}, zvariant::{OwnedObjectPath, OwnedValue, Structure, Value}};

pub const WATCHER: &str = "org.kde.StatusNotifierWatcher";

#[derive(Clone, Debug, PartialEq)]
pub struct Owner {
    pub pid: u32,
    /// Its desktop file.
    pub app: String,
    pub flatpak: Option<String>,
}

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
fn app(list: &[App], pid: u32, id: &str, windows: &HashMap<u32, String>) -> Option<(String, Option<String>)> {
    let flat = flatpak(&fs::read_to_string(format!("/proc/{pid}/cgroup")).unwrap_or_default());
    let known = |a: &App| a.exec.is_some() && !a.hidden;
    let by_name = |n: &String| Some(apps::find(list, n)).filter(known).or_else(|| list.iter().find(|a| known(a) && a.exec.as_deref().is_some_and(|e| base(e.split_whitespace().next().unwrap_or_default()) == n)).cloned());
    let found = flat.as_ref().and_then(by_name).or_else(|| windows.get(&pid).map(|class| apps::find(list, class)).filter(known)).or_else(|| names(pid, id).iter().find_map(by_name));
    found.map(|a| (a.id, flat))
}

fn owners(bus: &Connection, list: &[App], windows: &HashMap<u32, String>) -> zbus::Result<Vec<Owner>> {
    let watcher = Proxy::new(bus, WATCHER, "/StatusNotifierWatcher", WATCHER)?;
    let items: Vec<String> = watcher.get_property("RegisteredStatusNotifierItems")?;
    let who = DBusProxy::new(bus)?;
    let mut all: Vec<Owner> = vec![];
    for item in items {
        // ":1.7/StatusNotifierItem", or only the name on the bus
        let (name, path) = item.find('/').map_or((item.as_str(), "/StatusNotifierItem"), |i| item.split_at(i));
        let Ok(name) = zbus::names::BusName::try_from(name.to_string()) else { continue };
        let Ok(pid) = who.get_connection_unix_process_id(name.clone()) else { continue };
        let id: String = Proxy::new(bus, name, path.to_string(), "org.kde.StatusNotifierItem").and_then(|p| p.get_property("Id")).unwrap_or_default();
        if let Some((app, flatpak)) = app(list, pid, &id, windows) && !all.iter().any(|o| o.pid == pid) {
            all.push(Owner { pid, app, flatpak });
        }
    }
    Ok(all)
}

pub fn alive(o: &Owner) -> bool {
    fs::metadata(format!("/proc/{}", o.pid)).is_ok()
}

/// Asks the process to end, as a session does at its end.
pub fn end(o: &Owner) {
    match &o.flatpak {
        Some(id) => apps::spawn(&format!("exec flatpak kill {}", apps::shell_quote(id))),
        None => apps::spawn(&format!("exec kill -TERM {}", o.pid)),
    }
}

/// Tells who has an icon in the tray, now and whenever that changes.
/// With `learn`, new ones get a place in the order.
pub fn watch(list: Vec<App>, learn: bool, changed: impl Fn(Vec<Owner>) -> bool + Send + 'static) {
    let (wake, woken) = mpsc::channel::<()>();
    for rule in [format!("type='signal',interface='{WATCHER}'"), format!("type='signal',sender='org.freedesktop.DBus',member='NameOwnerChanged',arg0='{WATCHER}'")] {
        let wake = wake.clone();
        thread::spawn(move || {
            let messages = Connection::session().and_then(|bus| MessageIterator::for_match_rule(rule.as_str(), &bus, None));
            for _ in messages.into_iter().flatten() {
                if wake.send(()).is_err() {
                    return;
                }
            }
        });
    }
    // Which process a window belongs to is asked while it has one.
    let windows = wake.clone();
    thread::spawn(move || hypr::events().into_iter().flatten().filter(|l| l.starts_with("openwindow>>")).for_each(|_| _ = windows.send(())));
    let _ = wake.send(());
    thread::spawn(move || {
        let Ok(bus) = Connection::session() else { return };
        let (mut last, mut processes) = (vec![], HashMap::new());
        while woken.recv().is_ok() {
            thread::sleep(Duration::from_millis(150)); // several come at once
            woken.try_iter().for_each(drop);
            for c in hypr::json("clients").as_array().into_iter().flatten() {
                if let (Some(pid), Some(class)) = (c["pid"].as_u64(), c["class"].as_str()) {
                    processes.insert(pid as u32, class.to_string());
                }
            }
            if learn {
                learn_order(&bus);
            }
            let now = owners(&bus, &list, &processes).unwrap_or_default();
            if now != last {
                last = now.clone();
                if !changed(now) {
                    return;
                }
            }
        }
    });
}

/// An icon in the tray, as Waybar sees it.
struct Icon {
    bus: String,
    path: String,
    /// What Waybar sorts by.
    id: String,
    shown: bool,
    menu: Option<String>,
}

pub const ITEM: &str = "org.kde.StatusNotifierItem";

/// Many apps have this id. Waybar takes the tooltip's title for them, and so do we, for the same order.
pub const CHROME: &str = "chrome_status_icon_1";
pub fn tip(v: OwnedValue) -> Option<String> {
    let s = Structure::try_from(v).ok()?;
    Some(String::try_from(s.fields().get(2)?.try_clone().ok()?).ok()?.to_lowercase())
}

fn icons(bus: &Connection) -> zbus::Result<Vec<Icon>> {
    let items: Vec<String> = Proxy::new(bus, WATCHER, "/StatusNotifierWatcher", WATCHER)?.get_property("RegisteredStatusNotifierItems")?;
    let read = |item: String| {
        let (name, path) = item.find('/').map_or((item.as_str(), "/StatusNotifierItem"), |i| item.split_at(i));
        let p = Proxy::new(bus, name.to_string(), path.to_string(), ITEM).ok()?;
        let mut id: String = p.get_property("Id").ok()?;
        if id == CHROME {
            id = p.get_property("ToolTip").ok().and_then(tip).unwrap_or_default();
        }
        let menu = p.get_property::<OwnedObjectPath>("Menu").ok().map(|m| m.to_string()).filter(|m| m.len() > 1 && m != "/NO_DBUSMENU");
        let shown = p.get_property::<String>("Status").is_ok_and(|s| s != "Passive");
        Some(Icon { bus: name.into(), path: path.into(), id, shown, menu })
    };
    Ok(items.into_iter().filter_map(read).collect())
}

pub fn lines(key: &str) -> Vec<String> {
    settings::text(key).lines().filter(|l| !l.is_empty()).map(String::from).collect()
}
/// For Waybar: a number for each known id. It shows icons without one first.
pub fn orders() -> String {
    serde_json::to_string(&lines("tray.order").into_iter().zip(1..).collect::<std::collections::BTreeMap<_, _>>()).unwrap_or("{}".into())
}
pub fn hidden() -> String {
    serde_json::to_string(&lines("tray.hidden").into_iter().map(|id| (id, false)).collect::<std::collections::BTreeMap<_, _>>()).unwrap_or("{}".into())
}
/// Waybar adds the icons in the order in which the apps answer, so without a fixed one nobody could tell whose icon was clicked.
fn learn_order(bus: &Connection) {
    let mut known = lines("tray.order");
    let old = known.len();
    for i in icons(bus).unwrap_or_default() {
        if !i.id.is_empty() && !known.contains(&i.id) {
            known.push(i.id);
        }
    }
    if known.len() > old && let Err(e) = settings::set("tray.order", known.join("\n").into()) {
        eprintln!("liquidnix-shell: {e}");
    }
}

/// An app's menu (com.canonical.dbusmenu).
#[derive(Clone, Debug, PartialEq)]
pub struct Menu {
    bus: String,
    pub path: String,
}

const MENU: &str = "com.canonical.dbusmenu";

impl Menu {
    pub fn new(bus: &str, path: &str) -> Self {
        Self { bus: bus.into(), path: path.into() }
    }
    /// What a menu bar shows, with the app's number for each title.
    pub fn titles(&self, bus: &Connection) -> zbus::Result<Vec<(i32, Item)>> {
        let root = self.read(bus)?;
        let there = root.children.iter().filter(|n| n.flag("visible") && n.text("type") != "separator" && !n.text("label").is_empty());
        Ok(there.map(|n| (n.id, Item::sub(label(&n.text("label")), self.convert(n)))).collect())
    }
    /// A part of it opens. True if it may be different now.
    pub fn about(&self, bus: &Connection, id: i32) -> bool {
        let changed = Proxy::new(bus, self.bus.clone(), self.path.clone(), MENU).and_then(|p| p.call::<_, _, bool>("AboutToShow", &(id,)));
        self.event(bus, id, "opened");
        changed.unwrap_or(false)
    }
    fn event(&self, bus: &Connection, id: i32, what: &str) {
        if let Ok(p) = Proxy::new(bus, self.bus.clone(), self.path.clone(), MENU) {
            let _ = p.call_noreply("Event", &(id, what, Value::from(0i32), 0u32));
        }
    }
    pub fn choose(self, id: i32) {
        thread::spawn(move || {
            if let Ok(bus) = Connection::session() {
                self.event(&bus, id, "clicked");
                self.event(&bus, 0, "closed");
            }
        });
    }
    fn items(&self, bus: &Connection) -> zbus::Result<Vec<Item>> {
        Ok(self.convert(&self.read(bus)?))
    }
    fn read(&self, bus: &Connection) -> zbus::Result<Node> {
        let p = Proxy::new(bus, self.bus.clone(), self.path.clone(), MENU)?;
        let _: zbus::Result<bool> = p.call("AboutToShow", &(0i32,));
        self.event(bus, 0, "opened");
        let read = || -> zbus::Result<Node> {
            let (_, (id, props, children)): (u32, (i32, HashMap<String, OwnedValue>, Vec<OwnedValue>)) = p.call("GetLayout", &(0i32, -1i32, Vec::<&str>::new()))?;
            Ok(Node { id, props, children: children.into_iter().filter_map(Node::new).collect() })
        };
        let mut root = read()?;
        // Some fill a submenu only when it is about to open.
        let mut empty = vec![];
        root.empty(&mut empty);
        if !empty.is_empty() {
            for id in empty {
                let _: zbus::Result<bool> = p.call("AboutToShow", &(id,));
            }
            root = read()?;
        }
        Ok(root)
    }
    fn convert(&self, of: &Node) -> Vec<Item> {
        let mut all: Vec<Item> = vec![];
        for n in of.children.iter().filter(|n| n.flag("visible")) {
            if n.text("type") == "separator" {
                all.push(Item::line());
                continue;
            }
            let (label, sub) = (label(&n.text("label")), self.convert(n));
            let item = if !n.flag("enabled") || sub.is_empty() && n.text("children-display") == "submenu" { Item::off(label) } else if !sub.is_empty() { Item::sub(label, sub) } else { Item::new(label, Action::Tray(self.clone(), n.id)) };
            let on = n.props.get("toggle-state").and_then(|v| i32::try_from(v).ok()) == Some(1);
            all.push(item.checked(on && !n.text("toggle-type").is_empty()).key(&n.shortcut()));
        }
        tidy(&mut all);
        all
    }
}
/// No line at the ends, and never two.
pub fn tidy(all: &mut Vec<Item>) {
    all.dedup_by(|b, a| a.is_line() && b.is_line());
    if all.first().is_some_and(Item::is_line) {
        all.remove(0);
    }
    if all.last().is_some_and(Item::is_line) {
        all.pop();
    }
}

struct Node {
    id: i32,
    props: HashMap<String, OwnedValue>,
    children: Vec<Node>,
}

impl Node {
    fn new(v: OwnedValue) -> Option<Self> {
        let mut v = Value::from(v);
        while let Value::Value(inside) = v {
            v = *inside;
        }
        let Value::Structure(s) = v else { return None };
        let [id, props, children] = <[Value; 3]>::try_from(s.into_fields()).ok()?;
        let Value::Array(children) = children else { return None };
        let children = children.iter().filter_map(|c| Node::new(c.try_to_owned().ok()?)).collect();
        Some(Self { id: i32::try_from(id).ok()?, props: HashMap::try_from(props.try_to_owned().ok()?).ok()?, children })
    }
    fn text(&self, key: &str) -> String {
        self.props.get(key).and_then(|v| <&str>::try_from(v).ok()).unwrap_or_default().into()
    }
    /// They are true unless the app says otherwise.
    fn flag(&self, key: &str) -> bool {
        self.props.get(key).and_then(|v| bool::try_from(v).ok()).unwrap_or(true)
    }
    fn shortcut(&self) -> String {
        let keys: Vec<Vec<String>> = self.props.get("shortcut").and_then(|v| v.try_clone().ok()).and_then(|v| Vec::try_from(v).ok()).unwrap_or_default();
        keys.first().map_or(String::new(), |k| shortcut(k))
    }
    fn empty(&self, into: &mut Vec<i32>) {
        if self.text("children-display") == "submenu" && self.children.is_empty() {
            into.push(self.id);
        }
        self.children.iter().for_each(|c| c.empty(into));
    }
}

/// "_File" has the F underlined, "a__b" is a_b.
pub fn label(text: &str) -> String {
    text.replace("__", "\0").replace('_', "").replace('\0', "_")
}
/// As macOS writes them, in its order.
pub fn shortcut(keys: &[String]) -> String {
    let mut out = String::new();
    for (name, sign) in [("Control", "⌃"), ("Alt", "⌥"), ("Shift", "⇧"), ("Super", "Meta+")] {
        if keys.iter().any(|k| k == name) {
            out += sign;
        }
    }
    let key = keys.last().map_or("", String::as_str);
    let sign = match key {
        "Return" | "Enter" | "KP_Enter" => "↩", "Escape" | "Esc" => "⎋", "Tab" => "⇥", "BackSpace" | "Backspace" => "⌫", "Delete" | "Del" => "⌦",
        "Left" => "←", "Right" => "→", "Up" => "↑", "Down" => "↓", "Page_Up" | "Prior" | "PgUp" => "⇞", "Page_Down" | "Next" | "PgDown" => "⇟",
        "space" | "Space" => "Space", "Home" | "End" => key, // words, as on the Mac's keyboards here
        "plus" => "+", "minus" => "-", "equal" => "=", "comma" => ",", "period" => ".", "slash" => "/", "backslash" => "\\", "semicolon" => ";", "apostrophe" => "'",
        "bracketleft" => "[", "bracketright" => "]", "grave" => "`", "question" => "?", "asterisk" => "*",
        _ => return out + &key.to_uppercase(),
    };
    out + sign
}

/// What the icon with this number, of so many that are to be seen, has in its menu. An app without one gets the click itself.
pub fn menu(number: usize, of: usize, x: i32) -> zbus::Result<Vec<Item>> {
    let bus = Connection::session()?;
    let (order, away) = (lines("tray.order"), lines("tray.hidden"));
    let mut all = icons(&bus)?;
    all.retain(|i| i.shown && !away.contains(&i.id));
    if all.len() != of {
        return Err(zbus::Error::Failure(format!("the bar has {of} icons, but there are {}", all.len())));
    }
    all.sort_by_key(|i| order.iter().position(|o| *o == i.id).map_or(0, |p| p + 1));
    all.into_iter().nth(number).map_or(Ok(vec![]), |icon| menu_of(&bus, icon, (x, 0)))
}
fn menu_of(bus: &Connection, icon: Icon, at: (i32, i32)) -> zbus::Result<Vec<Item>> {
    let items = icon.menu.map(|path| Menu { bus: icon.bus.clone(), path }.items(bus)).unwrap_or(Ok(vec![]));
    if items.as_ref().map_or(true, |i| i.is_empty()) {
        Proxy::new(bus, icon.bus, icon.path, ITEM)?.call_noreply("ContextMenu", &at)?;
        return Ok(vec![]);
    }
    items
}

/// What the mouse does with an icon in our own bar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Left,
    Middle,
    Right,
    /// Of a wheel, up is positive and one notch is 120, as KDE has it: across or not.
    Wheel(i32, bool),
}
/// The menu to open, or nothing if the app does something itself. `at`: the mouse on the whole desktop.
pub fn click(address: &str, how: Click, at: (i32, i32)) -> zbus::Result<Vec<Item>> {
    let bus = connection::Builder::session()?.method_timeout(Duration::from_secs(5)).build()?;
    let (name, path) = address.find('/').map_or((address, "/StatusNotifierItem"), |i| address.split_at(i));
    let p = Proxy::new(&bus, name.to_string(), path.to_string(), ITEM)?;
    match how {
        // Some only have a menu and say so with an error
        Click::Left => if p.call::<_, _, ()>("Activate", &at).is_ok() {
            return Ok(vec![]);
        },
        Click::Middle => return p.call_noreply("SecondaryActivate", &at).map(|_| vec![]),
        Click::Wheel(by, across) => return p.call_noreply("Scroll", &(by, if across { "horizontal" } else { "vertical" })).map(|_| vec![]),
        Click::Right => {}
    }
    let menu = p.get_property::<OwnedObjectPath>("Menu").ok().map(|m| m.to_string()).filter(|m| m.len() > 1 && m != "/NO_DBUSMENU");
    menu_of(&bus, Icon { bus: name.into(), path: path.into(), id: String::new(), shown: true, menu }, at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn menus() {
        assert_eq!((label("_Quit"), label("snake__case _x")), ("Quit".to_string(), "snake_case x".to_string()));
        assert_eq!(shortcut(&["Shift", "Control", "q"].map(String::from)), "⌃⇧Q");
    }

    #[test]
    fn flatpaks() {
        assert_eq!(flatpak("0::/user.slice/user-1000.slice/user@1000.service/app.slice/app-flatpak-com.x.Some_App-12345.scope\n").as_deref(), Some("com.x.Some_App"));
        assert_eq!(flatpak("0::/user.slice/session-2.scope"), None);
    }
}
