//! USB sticks, memory cards and other disks that come and go, through UDisks. In our own session they are mounted when they come, unless
//! another program does that already; an encrypted one asks for its password (liquidnix-ask). The Finder's File menu ejects them, everywhere.
use crate::{Action, Event, alert::Question, apps, bar, menu::Item, notify::Note, settings};
use calloop::channel::Sender;
use std::{collections::{BTreeMap, HashMap, HashSet}, fs, path::{Path, PathBuf}, sync::Mutex, thread, time::Duration};
use zbus::{MatchRule, blocking::{Connection, MessageIterator, Proxy}, zvariant::{OwnedObjectPath, OwnedValue, Value}};

const UDISKS: &str = "org.freedesktop.UDisks2";
type Interfaces = HashMap<String, HashMap<String, OwnedValue>>;
type Objects = HashMap<OwnedObjectPath, Interfaces>;

/// A drive that can be ejected, with what is mounted of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Disk {
    pub drive: String,
    /// Of its first volume.
    pub name: String,
    pub places: Vec<PathBuf>,
}
static DISKS: Mutex<Vec<Disk>> = Mutex::new(vec![]);

pub fn all() -> Vec<Disk> {
    DISKS.lock().unwrap().clone()
}

fn text(p: &HashMap<String, OwnedValue>, k: &str) -> String {
    p.get(k).and_then(|v| <&str>::try_from(v).ok().map(String::from).or_else(|| <&zbus::zvariant::ObjectPath>::try_from(v).ok().map(|o| o.to_string()))).unwrap_or_default()
}
fn truth(p: &HashMap<String, OwnedValue>, k: &str) -> bool {
    p.get(k).is_some_and(|v| matches!(**v, Value::Bool(true)))
}
/// UDisks gives paths as bytes with a zero at the end.
fn places(i: &Interfaces) -> Vec<PathBuf> {
    let all = i.get("org.freedesktop.UDisks2.Filesystem").and_then(|f| f.get("MountPoints")).and_then(|v| Vec::<Vec<u8>>::try_from(v.try_clone().ok()?).ok());
    all.unwrap_or_default().into_iter().map(|p| String::from_utf8_lossy(&p).trim_end_matches('\0').into()).collect()
}
fn block(i: &Interfaces) -> Option<&HashMap<String, OwnedValue>> {
    i.get("org.freedesktop.UDisks2.Block")
}
/// The drive of a volume; that of an opened one is the drive of the encrypted one around it.
fn drive(objects: &Objects, path: &OwnedObjectPath) -> String {
    let Some(b) = objects.get(path).and_then(block) else { return String::new() };
    let around = text(b, "CryptoBackingDevice");
    if around.len() > 1 && let Ok(around) = OwnedObjectPath::try_from(around) { drive(objects, &around) } else { text(b, "Drive") }
}

/// What is there to eject, and what is still to be mounted or opened.
fn look(objects: &Objects) -> (Vec<Disk>, Vec<(OwnedObjectPath, bool)>) {
    let (mut disks, mut closed): (BTreeMap<String, Disk>, _) = (BTreeMap::new(), vec![]);
    let mut paths: Vec<&OwnedObjectPath> = objects.keys().collect();
    paths.sort_by_key(|p| p.as_str());
    for path in paths {
        let i = &objects[path];
        let Some(b) = block(i) else { continue };
        let drive = drive(objects, path);
        let Some(d) = OwnedObjectPath::try_from(drive.clone()).ok().and_then(|d| objects.get(&d)?.get("org.freedesktop.UDisks2.Drive")) else { continue };
        if truth(b, "HintIgnore") {
            continue;
        }
        // The drives of this computer aren't ejected and are none of our business
        let loose = truth(d, "Removable") || truth(d, "Ejectable") || matches!(text(d, "ConnectionBus").as_str(), "usb" | "sdio");
        if !loose {
            continue;
        }
        let mounted = places(i);
        if mounted.iter().any(|p| !["/run/media", "/media", "/mnt"].iter().any(|m| p.starts_with(m))) {
            continue; // a system that runs from it
        }
        if mounted.is_empty() {
            let encrypted = i.get("org.freedesktop.UDisks2.Encrypted").is_some_and(|e| text(e, "CleartextDevice").len() < 2) && text(b, "IdType").starts_with("crypto_LUKS");
            // What is in an encrypted one is mounted by whoever opens it: for a moment UDisks doesn't know who that is, and then mounting needs the admin password
            if truth(b, "HintAuto") && text(b, "CryptoBackingDevice").len() < 2 && (encrypted || i.contains_key("org.freedesktop.UDisks2.Filesystem")) {
                closed.push((path.clone(), encrypted));
            }
            continue;
        }
        let name = [text(b, "HintName"), text(b, "IdLabel")].into_iter().find(|n| !n.is_empty());
        let name = name.or_else(|| Some(mounted[0].file_name()?.to_string_lossy().into_owned())).unwrap_or_default();
        let disk = disks.entry(drive.clone()).or_insert_with(|| Disk { drive, name, places: vec![] });
        disk.places.extend(mounted);
    }
    (disks.into_values().collect(), closed)
}

fn objects(bus: &Connection) -> zbus::Result<Objects> {
    Proxy::new(bus, UDISKS, "/org/freedesktop/UDisks2", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())
}
/// Another program mounts them already.
fn others() -> bool {
    let names = fs::read_dir("/proc").into_iter().flatten().flatten().filter_map(|p| fs::read_to_string(p.path().join("comm")).ok());
    names.into_iter().any(|n| matches!(n.trim(), "udiskie" | "devmon"))
}

pub fn watch(events: Sender<Event>) {
    thread::spawn(move || {
        match follow(&events) {
            // No UDisks: nothing to eject, and nothing to complain about
            Err(zbus::Error::MethodError(name, ..)) if name.as_str() == "org.freedesktop.DBus.Error.ServiceUnknown" => {}
            Err(e) => eprintln!("liquidnix-shell: disks: {e}"),
            Ok(()) => {}
        }
    });
}
fn follow(events: &Sender<Event>) -> zbus::Result<()> {
    let Ok(bus) = Connection::system() else { return Ok(()) }; // no system bus, no disks
    let rule = MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(UDISKS)?.path_namespace("/org/freedesktop/UDisks2")?.build();
    let changes = MessageIterator::for_match_rule(rule, &bus, Some(256))?;
    let (send, wake) = std::sync::mpsc::channel();
    thread::spawn(move || changes.for_each(|_| _ = send.send(())));
    let mount = settings::session() && !others();
    let mut done: HashSet<OwnedObjectPath> = HashSet::new();
    let mut before: Vec<Disk> = vec![];
    loop {
        let all = objects(&bus)?;
        let (disks, closed) = look(&all);
        // A drive that is gone while something of it was mounted, and wasn't ejected by us (then it is unmounted first)
        for gone in before.iter().filter(|d| OwnedObjectPath::try_from(d.drive.clone()).is_ok_and(|p| !all.contains_key(&p))) {
            let _ = events.send(Event::Notify(Box::new(Note {
                id: 0xd15c_0000 + events_id(),
                app: "Disks".into(),
                icon: "drive-removable-media".into(),
                image: None,
                title: "Disk Not Ejected Properly".into(),
                body: format!("Eject “{}” before disconnecting or turning it off.", gone.name),
                actions: vec![],
                critical: false,
                transient: false,
                timeout: 5000,
                progress: None, sound: true,
            })));
        }
        before.clone_from(&disks);
        *DISKS.lock().unwrap() = disks;
        done.retain(|p| all.contains_key(p)); // the same stick again is a new one
        for (path, encrypted) in closed {
            if !mount || !done.insert(path.clone()) {
                continue;
            }
            if encrypted {
                let command = bar::ask_command("unlock", path.as_str());
                thread::spawn(move || std::process::Command::new("sh").args(["-c", &command]).status());
            } else {
                let bus = bus.clone();
                thread::spawn(move || {
                    // Nobody asked for this, so nobody is asked for a password either
                    let options = HashMap::from([("auth.no_user_interaction", Value::from(true))]);
                    let done = Proxy::new(&bus, UDISKS, path, "org.freedesktop.UDisks2.Filesystem").and_then(|p| p.call::<_, _, String>("Mount", &(options,)));
                    if let Err(e) = done {
                        eprintln!("liquidnix-shell: disks: {e}");
                    }
                });
            }
        }
        if wake.recv().is_err() {
            return Ok(());
        }
        // They come in bursts
        while wake.recv_timeout(Duration::from_millis(150)).is_ok() {}
    }
}
fn events_id() -> u32 {
    static NEXT: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

/// The Finder's "Eject", one for each disk.
pub fn items() -> Vec<Item> {
    all().into_iter().map(|d| Item::new(format!("Eject “{}”", d.name), Action::Eject(d, false))).collect()
}

fn take_out(disk: &Disk, force: bool) -> zbus::Result<()> {
    let bus = Connection::system()?;
    let all = objects(&bus)?;
    let options = || HashMap::from([("force", Value::from(force))]);
    let mut mine: Vec<&OwnedObjectPath> = all.keys().filter(|p| drive(&all, p) == disk.drive).collect();
    // What is in an encrypted one before the one around it
    mine.sort_by_key(|p| block(&all[*p]).is_none_or(|b| text(b, "CryptoBackingDevice").len() < 2));
    for p in &mine {
        for _ in places(&all[*p]) {
            Proxy::new(&bus, UDISKS, (*p).clone(), "org.freedesktop.UDisks2.Filesystem")?.call::<_, _, ()>("Unmount", &(options(),))?;
        }
    }
    for p in &mine {
        if all[*p].get("org.freedesktop.UDisks2.Encrypted").is_some_and(|e| text(e, "CleartextDevice").len() > 1) {
            Proxy::new(&bus, UDISKS, (*p).clone(), "org.freedesktop.UDisks2.Encrypted")?.call::<_, _, ()>("Lock", &(HashMap::<String, Value>::new(),))?;
        }
    }
    let path = OwnedObjectPath::try_from(disk.drive.clone())?;
    let Some(d) = all.get(&path).and_then(|i| i.get("org.freedesktop.UDisks2.Drive")) else { return Ok(()) };
    let proxy = Proxy::new(&bus, UDISKS, path, "org.freedesktop.UDisks2.Drive")?;
    // It is unmounted, so it can be taken out whatever the drive says to these
    for (can, call) in [("Ejectable", "Eject"), ("CanPowerOff", "PowerOff")] {
        if truth(d, can) && let Err(e) = proxy.call::<_, _, ()>(call, &(HashMap::<String, Value>::new(),)) {
            eprintln!("liquidnix-shell: disks: {call}: {e}");
        }
    }
    Ok(())
}

/// Programs with a window that have something open on it.
fn users(disk: &Disk) -> Vec<String> {
    let on = |p: &Path| disk.places.iter().any(|d| p.starts_with(d));
    let mut busy: HashSet<i64> = HashSet::new();
    for p in fs::read_dir("/proc").into_iter().flatten().flatten() {
        let Some(pid) = p.file_name().to_str().and_then(|n| n.parse::<i64>().ok()) else { continue };
        let at = |n: &str| fs::read_link(p.path().join(n)).is_ok_and(|l| on(&l));
        if at("cwd") || at("exe") || fs::read_dir(p.path().join("fd")).into_iter().flatten().flatten().any(|f| fs::read_link(f.path()).is_ok_and(|l| on(&l))) {
            // The shell in a terminal is the terminal's: up to the first with a window
            let mut up = pid;
            while up > 1 {
                busy.insert(up);
                let stat = fs::read_to_string(format!("/proc/{up}/stat")).unwrap_or_default();
                up = stat.rsplit(')').next().and_then(|s| s.split_whitespace().nth(1)?.parse().ok()).unwrap_or(0);
            }
        }
    }
    let mut names: Vec<String> = vec![];
    let known = apps::load_apps();
    for w in crate::hypr::json("clients").as_array().into_iter().flatten() {
        let name = apps::find(&known, w["class"].as_str().unwrap_or_default()).name;
        if w["pid"].as_i64().is_some_and(|p| busy.contains(&p)) && !names.contains(&name) {
            names.push(name);
        }
    }
    names
}

/// Ejects it, or says why not. Answers with the question to ask.
pub fn eject(disk: &Disk, force: bool) -> Option<Question> {
    let e = take_out(disk, force).err()?;
    eprintln!("liquidnix-shell: disks: {e}");
    let name = &disk.name;
    let (title, text) = match &users(disk)[..] {
        [] => (format!("The disk “{name}” is still in use, so it was not ejected."), "Try again in a moment, or click Force Eject to take it out now."),
        [a] => (format!("The disk “{name}” was not ejected: “{a}” is using it."), "Quit it, and then eject the disk again."),
        [a, b] => (format!("The disk “{name}” was not ejected: “{a}” and “{b}” are using it."), "Quit them, and then eject the disk again."),
        [a, ..] => (format!("The disk “{name}” was not ejected: “{a}” and other apps are using it."), "Quit them, and then eject the disk again."),
    };
    const ICON: &str = "drive-removable-media";
    let sure = Question::new(ICON, format!("Are you sure you want to eject “{name}”?"), "Files that are being written at this moment can be damaged.", "Force Eject", Action::Eject(disk.clone(), true));
    Some(Question::new(ICON, title, text, "Force Eject…", Action::Ask(Box::new(sure))))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
        v.into().try_to_owned().unwrap()
    }
    fn path(p: &str) -> OwnedValue {
        value(zbus::zvariant::ObjectPath::try_from(p.to_string()).unwrap())
    }
    fn volume(drive: &str, around: &str, at: &[&str], kind: &str) -> Interfaces {
        let mut b = HashMap::from([("Drive".to_string(), path(drive)), ("CryptoBackingDevice".into(), path(around)), ("HintAuto".into(), value(around == "/")), ("IdLabel".into(), value("Stick"))]);
        let mut i = Interfaces::new();
        if kind == "crypt" {
            b.insert("IdType".into(), value("crypto_LUKS"));
            i.insert("org.freedesktop.UDisks2.Encrypted".into(), HashMap::from([("CleartextDevice".to_string(), path(if at.is_empty() { "/" } else { "/c" }))]));
        } else {
            let at: Vec<Vec<u8>> = at.iter().map(|p| [p.as_bytes(), b"\0"].concat()).collect();
            i.insert("org.freedesktop.UDisks2.Filesystem".into(), HashMap::from([("MountPoints".to_string(), value(at))]));
        }
        i.insert("org.freedesktop.UDisks2.Block".into(), b);
        i
    }
    fn of(all: Vec<(&str, Interfaces)>) -> Objects {
        let drive = |bus: &str, loose: bool| Interfaces::from([("org.freedesktop.UDisks2.Drive".to_string(), HashMap::from([("ConnectionBus".to_string(), value(bus)), ("Removable".into(), value(loose))]))]);
        let own = [("/usb", drive("usb", true)), ("/ssd", drive("", false))];
        own.into_iter().chain(all).map(|(p, i)| (OwnedObjectPath::try_from(p.to_string()).unwrap(), i)).collect()
    }

    #[test]
    fn only_drives_that_come_and_go() {
        let (disks, closed) = look(&of(vec![("/a", volume("/ssd", "/", &["/mnt/data"], "")), ("/b", volume("/usb", "/", &["/run/media/x/Stick"], "")), ("/d", volume("/usb", "/", &[], "")), ("/e", volume("/ssd", "/", &[], ""))]));
        assert_eq!(disks, [Disk { drive: "/usb".into(), name: "Stick".into(), places: vec!["/run/media/x/Stick".into()] }]);
        assert_eq!(closed.iter().map(|c| (c.0.as_str(), c.1)).collect::<Vec<_>>(), [("/d", false)]);
    }
    #[test]
    fn a_system_that_runs_from_a_stick_stays() {
        assert_eq!(look(&of(vec![("/b", volume("/usb", "/", &["/"], ""))])).0, []);
    }
    #[test]
    fn what_is_in_an_encrypted_one_belongs_to_its_drive() {
        assert_eq!(look(&of(vec![("/b", volume("/usb", "/", &[], "crypt"))])).1.len(), 1);
        let (disks, closed) = look(&of(vec![("/b", volume("/usb", "/", &["open"], "crypt")), ("/c", volume("/", "/b", &["/run/media/x/Stick"], ""))]));
        assert_eq!((disks.len(), disks[0].drive.as_str(), closed.len()), (1, "/usb", 0));
    }
}
