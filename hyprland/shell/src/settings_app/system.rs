//! What the pages say about the computer itself, and what they change on it. Everything runs on threads beside the window: a service may be slow, and may ask for
//! a password with a window of its own. The page that is open is read again every few seconds, so it also follows other programs.
use super::{about::Computer, connect, general, screens};
use crate::{apps, hypr, settings};
use std::{collections::{BTreeMap, HashMap}, path::{Path, PathBuf}, ffi::{CString, c_char, c_int, c_void}, process::Command, sync::Arc, sync::mpsc::{self, RecvTimeoutError}, time::Duration};
use zbus::{blocking::{Connection, Proxy, fdo::PropertiesProxy}, names::InterfaceName, zvariant::{OwnedValue, Value}};

/// As it was last read. The default is a computer that nothing is known about: tests and pages without a service see that.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct System {
    pub computer: Computer,
    /// Its name on the network, if the service that can change it is there.
    pub host: Option<String>,
    /// Names and resolutions.
    pub displays: Vec<(String, String)>,
    /// The disk that the system is on: its name, what is free, and all of it.
    pub disk: Option<(String, u64, u64)>,
    /// Their names in Hyprland.
    pub monitors: Vec<String>,
    /// The file that is behind everything, if none was chosen.
    pub wallpaper: String,
    /// Files: ours with the Mac's, and those of the system.
    pub pictures: (Vec<String>, Vec<String>),
    /// Small versions of them. None: it can't be read.
    pub thumbs: BTreeMap<String, Option<Thumb>>,
    pub battery: Option<Battery>,
    /// The energy mode, and those there are.
    pub power: Option<(String, Vec<String>)>,
    pub screens: Option<Vec<screens::Screen>>,
    pub sound: Option<connect::Sound>,
    pub wifi: Option<connect::Wifi>,
    pub bluetooth: Option<connect::Bluetooth>,
    pub links: Option<Vec<connect::Link>>,
    pub clock: Option<general::Clock>,
    pub language: Option<general::Language>,
    pub login: Vec<general::Login>,
    /// The apps that can be added there: their names in the menu, icons and ids.
    pub apps: Vec<(String, String, String)>,
    /// Those whose icon is flat: their names, icons, and whether the one on macOS's tile is made.
    pub flat: Vec<(String, String, bool)>,
    /// These two take long, so they come later.
    pub storage: Option<Vec<general::Volume>>,
    pub updates: Option<Result<Vec<(String, String, String)>, String>>,
    /// LiquidNix itself: what is here, and the newest.
    pub ours: Option<(String, Option<String>)>,
    pub users: Option<Vec<general::User>>,
    pub printers: Option<Vec<general::Printer>>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Battery {
    pub level: i64,
    pub state: &'static str,
    /// Percent of what it held when it was new.
    pub health: Option<i64>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Thumb {
    pub w: i32,
    pub h: i32,
    /// As cairo has it: blue, green, red and one byte that means nothing.
    pub pixels: Arc<[u8]>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Job {
    HostName(String),
    /// Asks for a file, for this monitor or all.
    AddPicture(String),
    PowerMode(&'static str),
    /// All of them as they shall be, and whether that goes back by itself unless it is confirmed.
    Screens(Vec<screens::Screen>, bool),
    KeepScreens,
    RevertScreens,
    TimeItself(bool),
    Time(String),
    Zone(String),
    /// And whether only the region.
    Locale(String, bool),
    SwitchLogin(String, bool),
    RemoveLogin(String),
    AddLogin(String),
    /// The path of the user.
    User(String, general::UserChange),
    NewUser(general::NewUser),
    DeleteUser(u64),
    /// Asks for a picture.
    UserPicture(String),
    FirstPrinter(String),
    /// A program of its own.
    Run(String),
    /// Of an input: whether; its name.
    Port(bool, String),
    /// And its level and balance.
    Volume(bool, String, f64, Option<f64>),
    Mute(bool, String, bool),
    WifiOn(bool),
    /// Its name. Asks for a password if it needs one.
    Join(String),
    /// The id of the connection.
    Leave(String),
    Forget(String),
    JoinsItself(String, bool),
    /// Something about a card's address.
    Address(connect::Link, connect::Field),
    BluetoothOn(bool),
    /// Its address. Pairs first if it has to.
    Connect(String),
    /// Its path in BlueZ.
    Disconnect(String),
    Unpair(String),
}

pub enum Order {
    /// This page is open now.
    Show(String),
    Do(Job),
    /// Something was done.
    Again,
    /// What took long is there.
    Storage(Vec<general::Volume>),
    Updates(Result<Vec<(String, String, String)>, String>),
    Ours(Option<(String, Option<String>)>),
}
pub enum News {
    Now(Box<System>),
    /// The displays have changed, and are waiting to be confirmed.
    Trial,
    /// A job went wrong: what the service said.
    Failed(String),
}

/// Follows the orders until the window is gone.
pub fn work(orders: mpsc::Receiver<Order>, back: mpsc::Sender<Order>, say: impl Fn(News) -> bool + Clone + Send + 'static) {
    let (mut now, mut page, mut more) = (System::default(), String::new(), false);
    let (mut looking, mut scanned): (_, Option<std::time::Instant>) = (None, None);
    // The names of pages depend on it
    now.battery = battery();
    say(News::Now(Box::new(now.clone())));
    loop {
        match orders.recv_timeout(if more { Duration::ZERO } else { Duration::from_millis(if ["sound", "bluetooth", "wifi"].iter().any(|p| page.starts_with(p)) { 1500 } else { 3000 }) }) {
            Ok(Order::Show(p)) => {
                page = p;
                let back = back.clone();
                match page.as_str() {
                    "storage" => _ = std::thread::spawn(move || back.send(Order::Storage(general::storage()))),
                    "updates" => {
                        let other = back.clone();
                        std::thread::spawn(move || other.send(Order::Ours(general::ours())));
                        std::thread::spawn(move || back.send(Order::Updates(general::updates())));
                    }
                    _ => {}
                }
            }
            Ok(Order::Storage(v)) => {
                now.storage = Some(v);
                say(News::Now(Box::new(now.clone())));
            }
            Ok(Order::Ours(o)) => {
                now.ours = o;
                say(News::Now(Box::new(now.clone())));
            }
            Ok(Order::Updates(u)) => {
                now.updates = Some(u);
                say(News::Now(Box::new(now.clone())));
            }
            // Here and in order: the last one counts
            Ok(Order::Do(job)) if job.slides() => {
                if let Err(e) = job.run() {
                    say(News::Failed(e));
                }
            }
            Ok(Order::Do(job)) => {
                let (say, back) = (say.clone(), back.clone());
                std::thread::spawn(move || {
                    let trial = matches!(job, Job::Screens(_, true));
                    match job.run() {
                        Err(e) => _ = say(News::Failed(e)),
                        Ok(()) if trial => _ = say(News::Trial),
                        Ok(()) => {}
                    }
                    let _ = back.send(Order::Again);
                });
                continue;
            }
            Ok(Order::Again) | Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
        // Only as long as the page is open
        match (page.as_str(), &looking) {
            ("bluetooth", None) => looking = connect::Looking::new(),
            ("bluetooth", Some(_)) => {}
            _ => looking = None,
        }
        if page == "wifi" && scanned.is_none_or(|t| t.elapsed() > Duration::from_secs(10)) {
            scanned = Some(std::time::Instant::now());
            std::thread::spawn(|| connect::run("nmcli", &["device", "wifi", "rescan"]));
        }
        let before = now.clone();
        more = now.read(&page);
        if now != before && !say(News::Now(Box::new(now.clone()))) {
            return;
        }
    }
}

impl System {
    /// Whether there is more to read at once.
    fn read(&mut self, page: &str) -> bool {
        let whole = page;
        let page = page.split(':').next().unwrap_or(page);
        if page == "about" {
            if self.computer == Computer::default() {
                self.computer = Computer::read();
            }
            self.host = host();
            self.displays = displays();
            self.disk = disk(&self.computer.disk);
        }
        if page == "battery" || page == "lock" {
            self.battery = battery();
            self.power = power();
        }
        match page {
            "sound" => self.sound = connect::sound(),
            "displays" => self.screens = screens::read(),
            "date" => self.clock = general::clock(),
            "language" => self.language = general::language(),
            "appearance" if whole == "appearance:icons" => {
                if self.flat.is_empty() {
                    let all = apps::load_apps();
                    let flat = crate::glass_icon::flat(&all, &apps::Icons::new(None));
                    self.flat = flat.into_iter().map(|(icon, _)| (all.iter().find(|a| !a.hidden && a.icon == icon).map_or(icon.clone(), |a| a.name.clone()), icon, false)).collect();
                    self.flat.sort_by_key(|f| f.0.to_lowercase());
                }
                self.flat.iter_mut().for_each(|f| f.2 = apps::glass_dir().join(apps::glass_name(&f.1) + ".png").is_file());
            }
            "login" => {
                self.login = general::login();
                if self.apps.is_empty() {
                    self.apps = apps::load_apps().into_iter().filter(|a| !a.hidden && a.exec.is_some()).map(|a| (a.name, a.icon, a.id)).collect();
                    self.apps.sort_by_key(|a| a.0.to_lowercase());
                }
            }
            "users" => {
                self.users = general::users();
                for u in self.users.iter().flatten().filter(|u| !u.picture.is_empty()) {
                    self.thumbs.entry(u.picture.clone()).or_insert_with(|| thumb(Path::new(u.picture.split('\t').next().unwrap_or_default())));
                }
            }
            "printers" => self.printers = general::printers(),
            "wifi" => {
                self.wifi = connect::wifi();
                self.links = connect::links();
            }
            "bluetooth" => self.bluetooth = connect::bluetooth(),
            "network" => self.links = connect::links(),
            _ => {}
        }
        if page == "wallpaper" || page == "displays" {
            let monitors = hypr::json("monitors");
            self.monitors = monitors.as_array().into_iter().flatten().filter_map(|m| m["name"].as_str()).map(Into::into).collect();
            self.pictures = pictures();
            self.wallpaper = self.pictures.0.iter().find(|f| f.ends_with("/Tahoe.jpg")).cloned().unwrap_or_default();
            let own = settings::text("wallpaper.added");
            let (chosen, each) = ([settings::text("wallpaper.picture")], settings::text("wallpaper.monitors"));
            let rest: Vec<&str> = if page == "displays" { vec![] } else { own.lines().chain(self.pictures.0.iter().chain(&self.pictures.1).map(String::as_str)).collect() };
            let next: Vec<String> = chosen.iter().map(String::as_str).chain([self.wallpaper.as_str()]).chain(each.lines().filter_map(|l| Some(l.split_once('=')?.1))).chain(rest.iter().copied()).filter(|f| !f.is_empty() && !self.thumbs.contains_key(*f)).map(str::to_string).take(6).collect();
            if !next.is_empty() {
                // Several at the same time: one of the Mac's takes a third of a second
                let made: Vec<_> = std::thread::scope(|s| next.iter().map(|f| s.spawn(|| kept(Path::new(f)))).collect::<Vec<_>>().into_iter().map(|t| t.join().ok().flatten()).collect());
                self.thumbs.extend(next.into_iter().zip(made));
                return true;
            }
        }
        false
    }
}

impl Job {
    /// One for every movement of the mouse.
    pub fn slides(&self) -> bool {
        matches!(self, Job::Volume(..))
    }
    fn run(self) -> Result<(), String> {
        match self {
            Job::HostName(name) => {
                let name = name.trim();
                if name.is_empty() {
                    return Ok(());
                }
                let bus = Connection::system().map_err(said)?;
                let service = proxy(&bus, HOST)?;
                // The name for people, and one for the network with only what is allowed there
                call(&service, "SetPrettyHostname", &(name, true))?;
                call(&service, "SetStaticHostname", &(plain(name), true))
            }
            Job::AddPicture(monitor) => {
                let Some(file) = choose("Choose a Picture", &["image/jpeg", "image/png", "image/webp", "image/gif"])? else { return Ok(()) };
                if thumb(Path::new(&file)).is_none() {
                    return Err("This file is not a picture that can be shown.".into());
                }
                let mut own: Vec<String> = settings::text("wallpaper.added").lines().map(Into::into).collect();
                if !own.contains(&file) {
                    own.push(file.clone());
                    settings::set("wallpaper.added", own.join("\n").into())?;
                }
                if monitor.is_empty() {
                    settings::set("wallpaper.monitors", "".into())?;
                    return settings::set("wallpaper.picture", file.into());
                }
                let all = settings::text("wallpaper.monitors");
                let mut all: Vec<String> = all.lines().filter(|l| l.split_once('=').is_none_or(|(n, _)| n != monitor)).map(Into::into).collect();
                all.push(format!("{monitor}={file}"));
                settings::set("wallpaper.monitors", all.join("\n").into())
            }
            Job::Port(input, id) => connect::run("pactl", &[if input { "set-default-source" } else { "set-default-sink" }, &id]),
            Job::Volume(input, id, level, balance) => {
                let all = connect::volumes(level, balance);
                let args: Vec<&str> = [if input { "set-source-volume" } else { "set-sink-volume" }, &id].into_iter().chain(all.iter().map(String::as_str)).collect();
                connect::run("pactl", &args)
            }
            Job::Mute(input, id, on) => connect::run("pactl", &[if input { "set-source-mute" } else { "set-sink-mute" }, &id, if on { "1" } else { "0" }]),
            Job::WifiOn(on) => connect::run("nmcli", &["radio", "wifi", if on { "on" } else { "off" }]),
            Job::Join(ssid) => {
                connect::ask("wifi", &ssid);
                Ok(())
            }
            Job::Leave(id) => connect::run("nmcli", &["connection", "down", "uuid", &id]),
            Job::Forget(id) => connect::run("nmcli", &["connection", "delete", "uuid", &id]),
            Job::JoinsItself(id, on) => connect::run("nmcli", &["connection", "modify", "uuid", &id, "connection.autoconnect", if on { "yes" } else { "no" }]),
            Job::TimeItself(on) => general::set_automatic(on),
            Job::Time(t) => general::set_time(&t),
            Job::Zone(z) => general::set_zone(&z),
            Job::Locale(l, region) => general::set_locale(&l, region),
            Job::SwitchLogin(id, on) => general::switch_login(&id, on),
            Job::RemoveLogin(id) => general::remove_login(&id),
            Job::AddLogin(id) => general::add_login(&id),
            Job::NewUser(new) => general::add_user(&new).inspect(|_| *general::NEW_USER.lock().unwrap() = Default::default()),
            Job::DeleteUser(id) => general::delete_user(id),
            Job::User(path, change) => general::change_user(&path, change),
            Job::UserPicture(path) => match choose("Choose a Picture", &["image/jpeg", "image/png"])? {
                Some(f) => general::change_user(&path, general::UserChange::Picture(f)),
                None => Ok(()),
            },
            Job::FirstPrinter(name) => connect::run("lpoptions", &["-d", &name]),
            Job::Run(command) => {
                apps::spawn(&command);
                Ok(())
            }
            Job::Screens(all, trial) => screens::change(&all, trial),
            Job::KeepScreens => screens::keep(),
            Job::RevertScreens => screens::revert(),
            Job::Address(link, field) => connect::configure(&link, field),
            Job::BluetoothOn(on) => connect::bluetooth_on(on),
            Job::Connect(address) => {
                connect::ask("pair", &address);
                Ok(())
            }
            Job::Disconnect(path) => connect::disconnect(&path),
            Job::Unpair(path) => connect::forget(&path),
            Job::PowerMode(mode) => {
                let bus = Connection::system().map_err(said)?;
                proxy(&bus, POWER)?.set_property("ActiveProfile", mode).map_err(|e| e.to_string())
            }
        }
    }
}

/// Name, path and interface.
pub type Service<'a> = (&'a str, &'a str, &'a str);
const HOST: Service = ("org.freedesktop.hostname1", "/org/freedesktop/hostname1", "org.freedesktop.hostname1");

const POWER: Service = ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles");
const DEVICE: Service = ("org.freedesktop.UPower", "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device");

/// The desktop's own window for files, through its portal. None: cancelled.
fn choose(title: &str, kinds: &[&str]) -> Result<Option<String>, String> {
    let bus = Connection::session().map_err(said)?;
    let token = format!("liquidnix{}", std::process::id());
    let own = bus.unique_name().map(|n| n.trim_start_matches(':').replace('.', "_")).unwrap_or_default();
    // Listening before asking: the answer can be there at once
    let answer = Proxy::new(&bus, "org.freedesktop.portal.Desktop", format!("/org/freedesktop/portal/desktop/request/{own}/{token}"), "org.freedesktop.portal.Request").map_err(said)?;
    let mut answers = answer.receive_signal("Response").map_err(said)?;
    let kinds: Vec<(u32, &str)> = kinds.iter().map(|k| (1, *k)).collect();
    let options = HashMap::from([("handle_token", Value::from(token.as_str())), ("filters", Value::from(vec![("Pictures", kinds)]))]);
    let portal = Proxy::new(&bus, "org.freedesktop.portal.Desktop", "/org/freedesktop/portal/desktop", "org.freedesktop.portal.FileChooser").map_err(said)?;
    portal.call_method("OpenFile", &("", title, options)).map_err(said)?;
    let Some(message) = answers.next() else { return Ok(None) };
    let (code, all): (u32, HashMap<String, OwnedValue>) = message.body().deserialize().map_err(said)?;
    let files: Vec<String> = all.get("uris").and_then(|v| v.try_clone().ok()).and_then(|v| v.try_into().ok()).unwrap_or_default();
    Ok(files.first().filter(|_| code == 0).and_then(|f| f.strip_prefix("file://")).map(unescape))
}
/// "%20" is a space.
fn unescape(text: &str) -> String {
    let (mut out, mut bytes) = (vec![], text.bytes());
    while let Some(b) = bytes.next() {
        let hex = |b: Option<u8>| b.and_then(|b| (b as char).to_digit(16)).unwrap_or(0) as u8;
        out.push(if b == b'%' { hex(bytes.next()) * 16 + hex(bytes.next()) } else { b });
    }
    String::from_utf8_lossy(&out).to_string()
}

fn number(all: &HashMap<String, OwnedValue>, key: &str) -> Option<f64> {
    let v = all.get(key)?;
    v.downcast_ref::<f64>().ok().or_else(|| v.downcast_ref::<u32>().ok().map(f64::from))
}
fn battery() -> Option<Battery> {
    let bus = Connection::system().ok()?;
    let d = all(&bus, DEVICE)?;
    if number(&d, "Type")? != 2. || !d.get("IsPresent")?.downcast_ref::<bool>().ok()? {
        return None;
    }
    let state = match number(&d, "State")? as u32 { 1 => "Charging", 2 | 6 => "On Battery", 4 => "Fully Charged", 5 => "Not Charging", _ => "Connected" };
    // The device for display knows only the level; the health is that of the first real one
    let list: Vec<zbus::zvariant::OwnedObjectPath> = Proxy::new(&bus, DEVICE.0, "/org/freedesktop/UPower", "org.freedesktop.UPower").ok()?.call("EnumerateDevices", &()).unwrap_or_default();
    let health = list.iter().filter_map(|p| {
        let one = PropertiesProxy::builder(&bus).destination(DEVICE.0).ok()?.path(p.as_str().to_string()).ok()?.build().ok()?;
        let one = one.get_all(InterfaceName::try_from(DEVICE.2).ok()?.into()).ok()?;
        (number(&one, "Type")? == 2. && one.get("PowerSupply")?.downcast_ref::<bool>().ok()?).then(|| number(&one, "Capacity"))?
    }).find(|c| *c > 0.);
    Some(Battery { level: number(&d, "Percentage")?.round() as i64, state, health: health.map(|h| h.round() as i64) })
}
fn power() -> Option<(String, Vec<String>)> {
    let p = all(&Connection::system().ok()?, POWER)?;
    let modes: Vec<HashMap<String, OwnedValue>> = p.get("Profiles")?.try_clone().ok()?.try_into().ok()?;
    Some((text(&p, "ActiveProfile"), modes.iter().map(|m| text(m, "Profile")).collect()))
}

fn pictures() -> (Vec<String>, Vec<String>) {
    let list = |dirs: Vec<PathBuf>| {
        let mut all = vec![];
        for dir in dirs {
            find(&dir, 3, &mut all);
        }
        all.sort();
        all.dedup();
        all
    };
    (once(list(["wallpapers", "more-wallpapers"].iter().flat_map(|f| crate::assets::all(f)).collect())), list(vec![apps::data_home().join("backgrounds"), "/usr/share/backgrounds".into(), "/usr/share/wallpapers".into()]))
}
/// The Mac's can be there twice, from two ways to get them. One of each name, and that with a dark one beside it.
fn once(all: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for f in all {
        let name = |f: &str| Path::new(f).file_name().map(|n| n.to_owned());
        match out.iter_mut().find(|o| name(o) == name(&f)) {
            Some(o) if crate::assets::dark_one(Path::new(o)).is_none() && crate::assets::dark_one(Path::new(&f)).is_some() => *o = f,
            Some(_) => {}
            None => out.push(f),
        }
    }
    out.sort_by_key(|f| Path::new(f).file_name().map(|n| n.to_string_lossy().to_lowercase()));
    out
}
/// Pictures below a folder, without the dark ones, which belong to another. A hundred are enough.
fn find(dir: &Path, deep: usize, all: &mut Vec<String>) {
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = e.path();
        let name = e.file_name().to_string_lossy().to_lowercase();
        if path.is_dir() {
            if deep > 0 {
                find(&path, deep - 1, all);
            }
        } else if all.len() < 100 && [".jpg", ".jpeg", ".png", ".webp"].iter().any(|k| name.ends_with(k)) && !name.contains("(dark)") {
            all.push(path.to_string_lossy().to_string());
        }
    }
}

#[link(name = "gdk_pixbuf-2.0")]
unsafe extern "C" {
    fn gdk_pixbuf_new_from_file_at_scale(path: *const c_char, w: c_int, h: c_int, keep: c_int, error: *mut *mut c_void) -> *mut c_void;
    fn gdk_pixbuf_get_width(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_height(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_rowstride(image: *const c_void) -> c_int;
    fn gdk_pixbuf_get_n_channels(image: *const c_void) -> c_int;
    fn gdk_pixbuf_read_pixels(image: *const c_void) -> *const u8;
    fn g_object_unref(object: *mut c_void);
    fn g_error_free(error: *mut c_void);
}
/// From last time, or made and kept for the next time: width, height and the pixels in one file.
fn kept(path: &Path) -> Option<Thumb> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let about = std::fs::metadata(path).ok()?;
    let mut hash = DefaultHasher::new();
    (path, about.len(), about.modified().ok()).hash(&mut hash);
    let dir = std::env::var("XDG_CACHE_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(|| std::env::home_dir().unwrap_or_default().join(".cache"), PathBuf::from).join("liquidnix/small");
    let file = dir.join(format!("{:016x}", hash.finish()));
    let read = || -> Option<Thumb> {
        let all = std::fs::read(&file).ok()?;
        let (w, h) = (i32::from_le_bytes(all.get(..4)?.try_into().ok()?), i32::from_le_bytes(all.get(4..8)?.try_into().ok()?));
        ((1..=1000).contains(&w) && (1..=10_000).contains(&h) && all.len() == 8 + (w * h * 4) as usize).then(|| Thumb { w, h, pixels: all[8..].into() })
    };
    read().or_else(|| {
        let t = thumb(path)?;
        let new = file.with_extension(format!("{}", std::process::id()));
        let all = [&t.w.to_le_bytes()[..], &t.h.to_le_bytes(), &t.pixels].concat();
        let _ = std::fs::create_dir_all(&dir).and_then(|_| std::fs::write(&new, all)).and_then(|_| std::fs::rename(&new, &file));
        Some(t)
    })
}
/// 360 wide, enough for the large one at twice the size of a point.
fn thumb(path: &Path) -> Option<Thumb> {
    let name = CString::new(path.as_os_str().as_encoded_bytes()).ok()?;
    // SAFETY: the pixels are read within the size, stride and channels that GdkPixbuf gives; the last row may be shorter than the stride.
    unsafe {
        let mut error = std::ptr::null_mut();
        let image = gdk_pixbuf_new_from_file_at_scale(name.as_ptr(), 360, -1, 1, &mut error);
        if image.is_null() {
            if !error.is_null() {
                g_error_free(error);
            }
            return None;
        }
        let (w, h, stride, channels) = (gdk_pixbuf_get_width(image), gdk_pixbuf_get_height(image), gdk_pixbuf_get_rowstride(image) as usize, gdk_pixbuf_get_n_channels(image) as usize);
        let data = gdk_pixbuf_read_pixels(image);
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            for x in 0..w as usize {
                let p = data.add(y * stride + x * channels);
                pixels.extend([*p.add(2), *p.add(1), *p, 255]);
            }
        }
        g_object_unref(image);
        Some(Thumb { w, h, pixels: pixels.into() })
    }
}

pub fn proxy<'a>(bus: &Connection, (name, path, interface): Service<'a>) -> Result<Proxy<'a>, String> {
    Proxy::new(bus, name, path, interface).map_err(said)
}
/// Calls something that may ask for a password. AccountsService refuses at once unless the message says that it may.
pub fn call<B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType>(p: &Proxy, method: &str, body: &B) -> Result<(), String> {
    asking(p, method, body)
}
/// The same with an answer.
pub fn asking<B, R>(p: &Proxy, method: &str, body: &B) -> Result<R, String>
where B: zbus::export::serde::Serialize + zbus::zvariant::DynamicType, R: for<'d> zbus::zvariant::DynamicDeserialize<'d> {
    p.call_with_flags(method, zbus::proxy::MethodFlags::AllowInteractiveAuth.into(), body).map_err(said)?.ok_or("No answer.".into())
}
/// What the service said, without the name of the error.
pub fn said(e: zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(_, Some(text), _) => text,
        zbus::Error::MethodError(name, None, _) => name.to_string(),
        e => e.to_string(),
    }
}
pub fn all(bus: &Connection, (name, path, interface): Service) -> Option<HashMap<String, OwnedValue>> {
    let p = PropertiesProxy::builder(bus).destination(name).ok()?.path(path).ok()?.build().ok()?;
    p.get_all(InterfaceName::try_from(interface).ok()?.into()).ok()
}
pub fn text(all: &HashMap<String, OwnedValue>, key: &str) -> String {
    all.get(key).and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default()
}

fn host() -> Option<String> {
    let all = all(&Connection::system().ok()?, HOST)?;
    ["PrettyHostname", "StaticHostname", "Hostname"].iter().map(|k| text(&all, k)).find(|n| !n.is_empty())
}
/// Letters, digits and hyphens, 63 at most.
fn plain(name: &str) -> String {
    let dashed: String = name.chars().filter(|c| *c != '\'' && *c != '’').map(|c| if c.is_ascii_alphanumeric() { c } else { '-' }).collect();
    let name = dashed.split('-').filter(|w| !w.is_empty()).collect::<Vec<_>>().join("-");
    let name = name[..name.len().min(63)].trim_end_matches('-');
    if name.is_empty() { "computer".into() } else { name.into() }
}

fn displays() -> Vec<(String, String)> {
    let monitors = hypr::json("monitors");
    monitors.as_array().into_iter().flatten().map(|m| {
        let word = |k: &str| m[k].as_str().unwrap_or_default().trim().to_string();
        let name = if word("model").is_empty() || word("model").starts_with("0x") { word("name") } else { word("model") };
        (name, format!("{} × {}", m["width"], m["height"]))
    }).collect()
}

fn disk(name: &str) -> Option<(String, u64, u64)> {
    let out = Command::new("df").args(["-B1", "--output=avail,size", "/"]).output().ok()?;
    let text = String::from_utf8_lossy(&out.stdout).to_string();
    let mut words = text.lines().nth(1)?.split_whitespace().filter_map(|w| w.parse().ok());
    Some((if name.is_empty() { "System".into() } else { name.into() }, words.next()?, words.next()?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_for_the_network() {
        assert_eq!(plain("Anna's Computer"), "Annas-Computer");
        assert_eq!(plain("  büro -- 2 "), "b-ro-2");
        assert_eq!(plain("???"), "computer");
        assert_eq!(plain(&"a".repeat(80)).len(), 63);
    }
}
