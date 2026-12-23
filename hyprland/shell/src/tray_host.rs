//! The tray of our own menu bar (menubar.rs): the list where apps sign in with an icon (StatusNotifierWatcher), which Waybar has otherwise, and what each icon
//! shows. If another program has the list, we read that one and wait in line for its name; apps sign in again as soon as the name changes hands.
use crate::{Event, tray};
use calloop::channel::Sender;
use std::{collections::HashMap, path::{Path, PathBuf}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::Duration};
use enumflags2::BitFlags;
use zbus::{MatchRule, blocking::{Connection, MessageIterator, Proxy, connection, fdo::PropertiesProxy}, fdo::RequestNameFlags, interface, message::{Header, Type}, names::InterfaceName, object_server::SignalEmitter, zvariant::{OwnedValue, Structure, Value}};

const PATH: &str = "/StatusNotifierWatcher";

/// What an icon looks like: the name of a file or of an icon in a theme, or pixels (not multiplied with their opacity, alpha first).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Look {
    pub name: Option<String>,
    pub pixels: Option<(i32, i32, Vec<u8>)>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Read {
    pub id: String,
    pub shown: bool,
    pub look: Look,
    /// A click opens the menu, too.
    pub only_menu: bool,
}

pub enum Change {
    /// The addresses of all icons, in the order in which they came.
    All(Vec<String>),
    One(String, Read),
}

// -- The list --

struct Watcher(Arc<Mutex<Vec<String>>>);

#[interface(name = "org.kde.StatusNotifierWatcher")]
impl Watcher {
    /// `service`: the path of the icon, or a name on the bus.
    async fn register_status_notifier_item(&self, service: String, #[zbus(header)] header: Header<'_>, #[zbus(signal_emitter)] out: SignalEmitter<'_>) {
        let Some(address) = address(&service, header.sender().map_or("", |s| s.as_str())) else { return };
        {
            let mut all = self.0.lock().unwrap();
            if all.contains(&address) {
                return;
            }
            all.push(address.clone());
        }
        let _ = Self::status_notifier_item_registered(&out, &address).await;
        let _ = self.registered_status_notifier_items_changed(&out).await;
    }
    async fn register_status_notifier_host(&self, _service: String, #[zbus(signal_emitter)] out: SignalEmitter<'_>) {
        let _ = Self::status_notifier_host_registered(&out).await;
    }
    #[zbus(property)]
    fn registered_status_notifier_items(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }
    #[zbus(property)]
    fn is_status_notifier_host_registered(&self) -> bool {
        true
    }
    #[zbus(property)]
    fn protocol_version(&self) -> i32 {
        0
    }
    #[zbus(signal)]
    async fn status_notifier_item_registered(out: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_item_unregistered(out: &SignalEmitter<'_>, service: &str) -> zbus::Result<()>;
    #[zbus(signal)]
    async fn status_notifier_host_registered(out: &SignalEmitter<'_>) -> zbus::Result<()>;
}

/// Name on the bus and path in one, as Waybar and KDE write them.
fn address(service: &str, sender: &str) -> Option<String> {
    match service.chars().next()? {
        '/' if !sender.is_empty() => Some(format!("{sender}{service}")),
        '/' => None,
        _ if service.contains('/') => Some(service.into()),
        _ => Some(format!("{service}/StatusNotifierItem")),
    }
}

// -- What the icons show --

/// Runs until it is dropped.
pub struct Host {
    stop: Arc<AtomicBool>,
    wake: mpsc::Sender<Said>,
}
impl Drop for Host {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        let _ = self.wake.send(Said::List);
    }
}

enum Said {
    List,
    /// Something about the icon of this sender at this path.
    Icon(String, String),
}

pub fn start(events: &Sender<Event>) -> Host {
    let (wake, heard) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let (s, w, events) = (stop.clone(), wake.clone(), events.clone());
    thread::spawn(move || {
        if let Err(e) = run(&s, w, &heard, &events) {
            eprintln!("liquidnix-shell: no tray: {e}");
        }
    });
    Host { stop, wake }
}

fn run(stop: &AtomicBool, wake: mpsc::Sender<Said>, heard: &mpsc::Receiver<Said>, events: &Sender<Event>) -> zbus::Result<()> {
    let list = Arc::new(Mutex::new(vec![]));
    // An app that hangs mustn't hold up the others for long
    let bus = connection::Builder::session()?.method_timeout(Duration::from_secs(2)).serve_at(PATH, Watcher(list.clone()))?.build()?;
    let signal = || MatchRule::builder().msg_type(Type::Signal);
    listen(&bus, signal().interface(tray::WATCHER)?.build(), &wake, |_| Some(Said::List))?;
    listen(&bus, signal().interface(tray::ITEM)?.build(), &wake, icon)?;
    listen(&bus, signal().interface("org.freedesktop.DBus.Properties")?.member("PropertiesChanged")?.arg(0, tray::ITEM)?.build(), &wake, icon)?;
    let out = bus.clone();
    listen(&bus, signal().sender("org.freedesktop.DBus")?.member("NameOwnerChanged")?.build(), &wake, move |m| {
        let (name, _, new): (String, String, String) = m.body().deserialize().ok()?;
        if name == tray::WATCHER {
            return Some(Said::List);
        }
        if !new.is_empty() {
            return None;
        }
        let gone: Vec<String> = list.lock().unwrap().extract_if(.., |a| a.split_once('/').is_some_and(|a| a.0 == name)).collect();
        for a in &gone {
            let _ = out.emit_signal(None::<&str>, PATH, tray::WATCHER, "StatusNotifierItemUnregistered", a);
        }
        (!gone.is_empty()).then_some(Said::List)
    })?;
    // Without a flag: if somebody has the name, we are next
    let ours = BitFlags::<RequestNameFlags>::empty();
    bus.request_name_with_flags(tray::WATCHER, ours)?;
    let host = format!("org.kde.StatusNotifierHost-{}-1", std::process::id());
    bus.request_name_with_flags(host.as_str(), ours)?;

    let mut icons: HashMap<String, mpsc::Sender<()>> = HashMap::new();
    let mut owner = String::new();
    let _ = wake.send(Said::List);
    while let Ok(said) = heard.recv() {
        if stop.load(Ordering::Relaxed) {
            break;
        }
        match said {
            Said::List => {
                let watcher = Proxy::new(&bus, tray::WATCHER, PATH, tray::WATCHER)?;
                let now = Proxy::new(&bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus")?.call::<_, _, String>("GetNameOwner", &tray::WATCHER).unwrap_or_default();
                if now != owner {
                    owner = now;
                    let _: zbus::Result<()> = watcher.call("RegisterStatusNotifierHost", &host);
                }
                // Asked anew each time: the names of properties change with the owner
                let all: Vec<String> = Proxy::new(&bus, tray::WATCHER, PATH, "org.freedesktop.DBus.Properties")?.call::<_, _, OwnedValue>("Get", &(tray::WATCHER, "RegisteredStatusNotifierItems")).ok().and_then(|v| Vec::try_from(v).ok()).unwrap_or_default();
                icons.retain(|a, _| all.contains(a));
                for a in &all {
                    if !icons.contains_key(a) {
                        let (again, asked) = mpsc::channel();
                        let (bus, events, a) = (bus.clone(), events.clone(), a.clone());
                        icons.insert(a.clone(), again);
                        thread::spawn(move || follow(&bus, &a, &asked, &events));
                    }
                }
                if events.send(Event::Tray(Change::All(all))).is_err() {
                    break;
                }
            }
            Said::Icon(sender, path) => {
                for (_, again) in icons.iter().filter(|(a, _)| split(a).is_some_and(|(n, p)| p == path && (n == sender || !n.starts_with(':')))) {
                    let _ = again.send(());
                }
            }
        }
    }
    bus.close()
}
fn icon(m: &zbus::Message) -> Option<Said> {
    let h = m.header();
    Some(Said::Icon(h.sender()?.to_string(), h.path()?.to_string()))
}
fn listen(bus: &Connection, rule: MatchRule<'static>, wake: &mpsc::Sender<Said>, what: impl Fn(&zbus::Message) -> Option<Said> + Send + 'static) -> zbus::Result<()> {
    let (all, wake) = (MessageIterator::for_match_rule(rule, bus, Some(64))?, wake.clone());
    thread::spawn(move || for m in all.flatten() {
        if what(&m).is_some_and(|s| wake.send(s).is_err()) {
            return;
        }
    });
    Ok(())
}
pub fn split(address: &str) -> Option<(&str, &str)> {
    address.find('/').map(|i| address.split_at(i))
}

/// Reads one icon at the start and whenever it says something, until nobody can ask any more.
fn follow(bus: &Connection, address: &str, asked: &mpsc::Receiver<()>, events: &Sender<Event>) {
    let mut last = None;
    let mut tries = 0;
    loop {
        match read(bus, address) {
            Some(now) => {
                if last.as_ref() != Some(&now) {
                    last = Some(now.clone());
                    if events.send(Event::Tray(Change::One(address.into(), now))).is_err() {
                        return;
                    }
                }
                tries = 0;
                if asked.recv().is_err() {
                    return;
                }
                thread::sleep(Duration::from_millis(30)); // name, state and picture mostly come together
                while asked.try_recv().is_ok() {}
            }
            // It signs in before it can answer, or it is busy
            None => {
                tries += 1;
                match asked.recv_timeout(Duration::from_secs(if tries < 10 { 1 } else { 60 })) {
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    _ => while asked.try_recv().is_ok() {},
                }
            }
        }
    }
}

fn read(bus: &Connection, address: &str) -> Option<Read> {
    let (name, path) = split(address)?;
    let p = PropertiesProxy::builder(bus).destination(name.to_string()).ok()?.path(path.to_string()).ok()?.build().ok()?;
    let mut all = p.get_all(InterfaceName::try_from(tray::ITEM).ok()?.into()).ok()?;
    let mut text = |k: &str| all.remove(k).and_then(|v| String::try_from(v).ok()).unwrap_or_default();
    let (mut id, status, folder) = (text("Id"), text("Status"), text("IconThemePath"));
    let names = [text("AttentionIconName"), text("IconName")];
    if id == tray::CHROME {
        id = all.remove("ToolTip").and_then(tray::tip).unwrap_or_default();
    }
    let mut look = Look::default();
    let from = if status == "NeedsAttention" { 0 } else { 1 };
    for (name, pixels) in names.into_iter().zip(["AttentionIconPixmap", "IconPixmap"]).skip(from) {
        look.name = (!name.is_empty()).then(|| in_folder(Path::new(&folder), &name).map_or(name, |p| p.to_string_lossy().into()));
        look.pixels = all.remove(pixels).and_then(pixmap);
        if look != Look::default() {
            break;
        }
    }
    let only_menu = all.remove("ItemIsMenu").and_then(|v| bool::try_from(v).ok()).unwrap_or(false);
    Some(Read { id, shown: status != "Passive", look, only_menu })
}

/// An app's own folder with icons has them loose or as a theme.
fn in_folder(folder: &Path, name: &str) -> Option<PathBuf> {
    fn look(folder: &Path, name: &str, depth: u32) -> Option<PathBuf> {
        let found = ["svg", "png"].map(|e| folder.join(format!("{name}.{e}"))).into_iter().find(|p| p.is_file());
        found.or_else(|| {
            let mut inside: Vec<PathBuf> = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect();
            inside.sort();
            inside.iter().rev().filter(|_| depth < 4).find_map(|p| look(p, name, depth + 1))
        })
    }
    (folder.is_absolute() && !name.contains('/')).then(|| look(folder, name, 0))?
}

/// The smallest picture that is enough for 16 points at 4 pixels each, or the largest.
fn pixmap(v: OwnedValue) -> Option<(i32, i32, Vec<u8>)> {
    let Value::Array(all) = Value::from(v) else { return None };
    let one = |v: &Value| {
        let s = Structure::try_from(v.try_clone().ok()?).ok()?;
        let [w, h, data] = <[Value; 3]>::try_from(s.into_fields()).ok()?;
        let (w, h, data) = (i32::try_from(w).ok()?, i32::try_from(h).ok()?, Vec::<u8>::try_from(data).ok()?);
        (w > 0 && h > 0 && w <= 1024 && h <= 1024 && data.len() == (w * h * 4) as usize).then_some((w, h, data))
    };
    let mut all: Vec<_> = all.iter().filter_map(one).collect();
    all.sort_by_key(|p| p.0.max(p.1));
    let at = all.iter().position(|p| p.0.max(p.1) >= 64).unwrap_or(all.len().checked_sub(1)?);
    Some(all.swap_remove(at))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses() {
        assert_eq!(address("/a/b", ":1.5").as_deref(), Some(":1.5/a/b"));
        assert_eq!(address("org.kde.StatusNotifierItem-7-1", ":1.5").as_deref(), Some("org.kde.StatusNotifierItem-7-1/StatusNotifierItem"));
        assert_eq!(address("", ":1.5"), None);
        assert_eq!(split(":1.5/a/b"), Some((":1.5", "/a/b")));
    }

    #[test]
    fn pictures() {
        let of = |sizes: &[(i32, usize)]| pixmap(Value::from(sizes.iter().map(|(s, n)| (*s, *s, vec![0u8; *n])).collect::<Vec<_>>()).try_to_owned().unwrap()).map(|p| p.0);
        assert_eq!(of(&[(128, 65536), (16, 1024), (64, 16384)]), Some(64));
        assert_eq!(of(&[(16, 1024), (22, 1936), (32, 7)]), Some(22)); // the last one is too short
        assert_eq!(of(&[]), None);
    }
}
