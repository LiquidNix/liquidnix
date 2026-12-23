//! What the items of our own menu bar show (menubar.rs), from programs that say when something changes: NetworkManager and UPower on the system bus, and
//! PulseAudio or PipeWire through `pactl subscribe`. A source only runs while its item is in the bar, and only says what looks different.
use crate::{Event, symbols::Battery, system::output};
use calloop::channel::Sender;
use serde_json::Value;
use std::{collections::HashMap, io::{BufRead, BufReader}, os::unix::process::CommandExt, process::{Child, Command, Stdio}, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::Duration};
#[path = "live_more.rs"]
mod more;
pub use more::{Desktops, Sensor};
use zbus::{MatchRule, blocking::{Connection, MessageIterator, Proxy, fdo::PropertiesProxy}, names::InterfaceName, zvariant::{OwnedObjectPath, OwnedValue}};

/// None: not known yet, or this computer has none, and then there is no item.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Live {
    /// Names of pictures (symbols.rs).
    pub network: Option<&'static str>,
    pub volume: Option<&'static str>,
    pub battery: Option<Battery>,
    pub mic: Option<&'static str>,
    /// In hundredths, and in tenths of a gibibyte: what the bar writes.
    pub cpu: Option<u32>,
    pub memory: Option<u32>,
    pub desktops: Desktops,
    /// What is in use, and by which app.
    pub sensors: Vec<(Sensor, String)>,
    /// In degrees.
    pub processor: Option<i32>,
    pub graphics: Option<i32>,
    /// None: they aren't known, or this isn't Arch.
    pub updates: Option<u32>,
    /// In hundredths.
    pub brightness: Option<u32>,
}

pub enum Change {
    Network(Option<&'static str>),
    Volume(Option<&'static str>),
    Battery(Option<Battery>),
    Mic(Option<&'static str>),
    Cpu(u32),
    Memory(u32),
    Desktops(Desktops),
    Sensors(Vec<(Sensor, String)>),
    Processor(Option<i32>),
    Graphics(Option<i32>),
    Updates(Option<u32>),
    Brightness(Option<u32>),
}

impl Live {
    /// Whether it looks different.
    pub fn take(&mut self, c: Change) -> bool {
        let old = self.clone();
        match c {
            Change::Network(v) => self.network = v,
            Change::Volume(v) => self.volume = v,
            Change::Battery(v) => self.battery = v,
            Change::Mic(v) => self.mic = v,
            Change::Cpu(v) => self.cpu = Some(v),
            Change::Memory(v) => self.memory = Some(v),
            Change::Desktops(v) => self.desktops = v,
            Change::Sensors(v) => self.sensors = v,
            Change::Processor(v) => self.processor = v,
            Change::Graphics(v) => self.graphics = v,
            Change::Updates(v) => self.updates = v,
            Change::Brightness(v) => self.brightness = v,
        }
        *self != old
    }
}

struct Source {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}
impl Drop for Source {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed); // one that waits for the bus sees it with the next message
        if let Some(mut c) = self.child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[derive(Default)]
pub struct Sources(HashMap<&'static str, Source>);

impl Sources {
    /// Runs the sources for these items and no others.
    pub fn want(&mut self, items: &[&str], events: &Sender<Event>) {
        // Both read the same
        let items: Vec<&str> = items.iter().map(|i| if *i == "window" { "workspaces" } else { i }).collect();
        self.0.retain(|name, _| items.contains(name));
        for name in ["network", "volume", "battery", "mic", "cpu", "memory", "workspaces", "privacy", "cpu-temperature", "gpu-temperature", "updates", "brightness"] {
            if !items.contains(&name) || self.0.contains_key(name) {
                continue;
            }
            let (stop, child) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
            let (s, c, events) = (stop.clone(), child.clone(), events.clone());
            thread::spawn(move || match name {
                "volume" => pulse(&s, &c, &OUTPUT, || Change::Volume(sound()), &events),
                "mic" => pulse(&s, &c, &INPUT, || Change::Mic(microphone()), &events),
                "cpu" => {
                    let mut last = processor();
                    every(&s, || { let now = processor(); let load = busy(last, now); last = now; Change::Cpu(load) }, &events);
                }
                "memory" => every(&s, || Change::Memory(used(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default())), &events),
                "workspaces" => more::hyprland(&s, &events),
                "privacy" => more::sensors(&s, &c, &events),
                "cpu-temperature" => more::temperature(&s, false, &events),
                "gpu-temperature" => more::temperature(&s, true, &events),
                "updates" => more::packages(&s, &events),
                "brightness" => more::brightness(&s, &events),
                "network" => bus(&s, &NETWORK, |b| Change::Network(network(b)), &events),
                _ => bus(&s, &POWER, |b| Change::Battery(battery(b)), &events),
            });
            self.0.insert(name, Source { stop, child });
        }
    }
}

// -- The system bus --

/// Who sends, below which path.
type Watched = [(&'static str, &'static str)];
const NETWORK: [(&str, &str); 1] = [("org.freedesktop.NetworkManager", "/org/freedesktop/NetworkManager")];
const POWER: [(&str, &str); 2] = [("org.freedesktop.UPower", "/org/freedesktop/UPower"), ("net.hadess.PowerProfiles", "/net/hadess/PowerProfiles")];

/// Reads whenever something was said, and waits a moment first, because mostly much is said at once.
fn bus(stop: &AtomicBool, watched: &Watched, read: impl Fn(&Connection) -> Change, events: &Sender<Event>) {
    let Ok(bus) = Connection::system() else { return };
    let (said, heard) = mpsc::channel();
    for &(name, path) in watched {
        let rules = [
            MatchRule::builder().msg_type(zbus::message::Type::Signal).sender(name).and_then(|r| r.path_namespace(path)).map(|r| r.build()),
            // It came or went
            MatchRule::builder().msg_type(zbus::message::Type::Signal).sender("org.freedesktop.DBus").and_then(|r| r.member("NameOwnerChanged")).and_then(|r| r.arg(0, name)).map(|r| r.build()),
        ];
        for rule in rules.into_iter().flatten() {
            let Ok(all) = MessageIterator::for_match_rule(rule, &bus, Some(64)) else { continue };
            let said = said.clone();
            thread::spawn(move || {
                for m in all.flatten() {
                    // Every network in reach tells how strong it is, again and again
                    let of = m.header().path().map(|p| p.to_string()).unwrap_or_default();
                    if said.send(of).is_err() {
                        return;
                    }
                }
            });
        }
    }
    drop(said);
    loop {
        if events.send(Event::Live(read(&bus))).is_err() {
            return;
        }
        loop {
            let Ok(first) = heard.recv() else { return };
            if stop.load(Ordering::Relaxed) {
                let _ = bus.close();
                return;
            }
            let used = ACCESS_POINT.lock().unwrap().clone();
            let matters = |p: &String| !p.contains("/AccessPoint/") || *p == used;
            if matters(&first) {
                break;
            }
        }
        thread::sleep(Duration::from_millis(50));
        while heard.try_recv().is_ok() {}
    }
}
static ACCESS_POINT: Mutex<String> = Mutex::new(String::new());

fn all(bus: &Connection, name: &'static str, path: &str, interface: &'static str) -> Option<HashMap<String, OwnedValue>> {
    let p = PropertiesProxy::builder(bus).destination(name).ok()?.path(path.to_string()).ok()?.build().ok()?;
    p.get_all(InterfaceName::try_from(interface).ok()?.into()).ok()
}
fn number(all: &HashMap<String, OwnedValue>, key: &str) -> Option<f64> {
    let v = all.get(key)?;
    v.downcast_ref::<f64>().ok().or_else(|| v.downcast_ref::<u32>().ok().map(f64::from)).or_else(|| v.downcast_ref::<u8>().ok().map(f64::from))
}
fn yes(all: &HashMap<String, OwnedValue>, key: &str) -> bool {
    all.get(key).and_then(|v| v.downcast_ref::<bool>().ok()).unwrap_or_default()
}

/// Of the Wi-Fi device itself, whatever else is connected.
fn network(bus: &Connection) -> Option<&'static str> {
    const NM: &str = "org.freedesktop.NetworkManager";
    let root = all(bus, NM, "/org/freedesktop/NetworkManager", NM)?;
    let devices: Vec<OwnedObjectPath> = Proxy::new(bus, NM, "/org/freedesktop/NetworkManager", NM).ok()?.call("GetDevices", &()).ok()?;
    let (mut wifi, mut cable) = (None, false);
    for d in &devices {
        let Some(p) = all(bus, NM, d.as_str(), "org.freedesktop.NetworkManager.Device") else { continue };
        let state = number(&p, "State").unwrap_or_default() as u32;
        match number(&p, "DeviceType").unwrap_or_default() as u32 {
            2 if state > 10 && wifi.is_none_or(|(_, s)| s < state) => wifi = Some((d, state)), // 10: not managed
            1 => cable |= state == 100,
            _ => {}
        }
    }
    let Some((device, state)) = wifi else { return cable.then_some("ethernet") };
    let mut strength = 0.;
    if state == 100 {
        let own = all(bus, NM, device.as_str(), "org.freedesktop.NetworkManager.Device.Wireless").unwrap_or_default();
        let point = own.get("ActiveAccessPoint").and_then(|v| v.downcast_ref::<zbus::zvariant::ObjectPath>().ok()).map(|p| p.to_string()).unwrap_or_default();
        strength = all(bus, NM, &point, "org.freedesktop.NetworkManager.AccessPoint").and_then(|p| number(&p, "Strength")).unwrap_or_default();
        *ACCESS_POINT.lock().unwrap() = point;
    }
    Some(wifi_picture(yes(&root, "WirelessEnabled"), state, strength, number(&root, "Connectivity").unwrap_or_default() as u32))
}

/// WiFiController's states and their symbols, 1003a22e9: off, inactive, noInternet, and active with 0 to 3 bars. How strong a bar is was not read: thirds here.
fn wifi_picture(on: bool, state: u32, strength: f64, connectivity: u32) -> &'static str {
    match () {
        _ if !on => "wifi-off",
        _ if state != 100 => "wifi-0",
        _ if (1..=3).contains(&connectivity) => "wifi-problem", // none, a page to log in, limited
        _ if strength >= 67. => "wifi-3",
        _ if strength >= 34. => "wifi-2",
        _ => "wifi-1",
    }
}

fn battery(bus: &Connection) -> Option<Battery> {
    const UP: &str = "org.freedesktop.UPower";
    let p = all(bus, UP, "/org/freedesktop/UPower/devices/DisplayDevice", "org.freedesktop.UPower.Device")?;
    if !yes(&p, "IsPresent") || number(&p, "Type") != Some(2.) {
        return None;
    }
    let profile = all(bus, "net.hadess.PowerProfiles", "/net/hadess/PowerProfiles", "net.hadess.PowerProfiles").unwrap_or_default();
    Some(Battery {
        percent: number(&p, "Percentage")?.round().clamp(0., 100.) as u8,
        charging: number(&p, "State") == Some(1.),
        plugged: all(bus, UP, "/org/freedesktop/UPower", UP).is_some_and(|r| !yes(&r, "OnBattery")),
        saving: profile.get("ActiveProfile").and_then(|v| v.downcast_ref::<&str>().ok()) == Some("power-saver"),
    })
}

// -- Sound --

fn pulse(stop: &AtomicBool, child: &Mutex<Option<Child>>, about: &'static [&str], read: impl Fn() -> Change, events: &Sender<Event>) {
    while !stop.load(Ordering::Relaxed) {
        if events.send(Event::Live(read())).is_err() {
            return;
        }
        let mut pactl = Command::new("pactl");
        pactl.arg("subscribe").env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: only calls prctl, which is allowed after a fork.
        unsafe { pactl.pre_exec(die_with_us) };
        let Ok(mut running) = pactl.spawn() else { return }; // no PulseAudio here: what was read stays
        let Some(out) = running.stdout.take() else { return };
        *child.lock().unwrap() = Some(running);
        if stop.load(Ordering::Relaxed) {
            return child.lock().unwrap().take().into_iter().for_each(|mut c| drop((c.kill(), c.wait())));
        }
        let (said, heard) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                if matters(&line, about) && said.send(()).is_err() {
                    return;
                }
            }
        });
        while heard.recv().is_ok() && !stop.load(Ordering::Relaxed) {
            thread::sleep(Duration::from_millis(20));
            while heard.try_recv().is_ok() {}
            if events.send(Event::Live(read())).is_err() {
                return;
            }
        }
        if let Some(mut c) = child.lock().unwrap().take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        for _ in 0..20 { // the sound server restarts
            if stop.load(Ordering::Relaxed) {
                return;
            }
            thread::sleep(Duration::from_millis(100));
        }
    }
}
/// "Event 'change' on sink #55". Not those of clients, which our own commands are, too.
fn matters(line: &str, about: &[&str]) -> bool {
    about.iter().any(|w| line.contains(w))
}
const OUTPUT: [&str; 3] = [" on sink #", " on server", " on card #"];
const INPUT: [&str; 2] = [" on source #", " on server"];
fn microphone() -> Option<&'static str> {
    let (_, muted) = crate::system::level(true)?;
    Some(if muted { "mic-muted" } else { "mic" })
}
fn sound() -> Option<&'static str> {
    let level = crate::system::level(false)?;
    let sinks: Value = serde_json::from_str(&output("pactl", &["-f", "json", "list", "sinks"]).unwrap_or_default()).unwrap_or_default();
    let default = output("pactl", &["get-default-sink"]).unwrap_or_default();
    let sink = sinks.as_array().into_iter().flatten().find(|s| s["name"] == default.as_str()).cloned().unwrap_or_default();
    Some(sound_picture(level, headphones(&sink)))
}
fn headphones(sink: &Value) -> bool {
    let kind = |v: &Value| v.as_str().unwrap_or_default().to_lowercase();
    let port = kind(&sink["active_port"]);
    ["headphone", "headset", "earbud"].iter().any(|w| port.contains(w) || kind(&sink["properties"]["device.form_factor"]).contains(w))
}
/// SoundMenuExtraView, 1004c110b.
fn sound_picture((level, muted): (f64, bool), headphones: bool) -> &'static str {
    match () {
        _ if muted || level < 0.001 => "sound-muted",
        _ if headphones => "headphones",
        _ if level < 0.333 => "sound-1",
        _ if level < 0.667 => "sound-2",
        _ => "sound-3",
    }
}

// -- What nobody announces --

/// Reads every 5 seconds, and once soon after the start, since a load needs two readings.
fn every(stop: &AtomicBool, mut read: impl FnMut() -> Change, events: &Sender<Event>) {
    thread::sleep(Duration::from_millis(300));
    while !stop.load(Ordering::Relaxed) && events.send(Event::Live(read())).is_ok() {
        thread::sleep(Duration::from_secs(5));
    }
}
/// Time that all processors were idle, and all of it.
fn processor() -> (u64, u64) {
    times(&std::fs::read_to_string("/proc/stat").unwrap_or_default())
}
fn times(stat: &str) -> (u64, u64) {
    // user nice system idle iowait irq softirq steal; guests are in user already
    let n: Vec<u64> = stat.lines().next().unwrap_or_default().split_whitespace().skip(1).take(8).filter_map(|v| v.parse().ok()).collect();
    (n.iter().skip(3).take(2).sum(), n.iter().sum())
}
fn busy(old: (u64, u64), new: (u64, u64)) -> u32 {
    let (idle, all) = (new.0.saturating_sub(old.0), new.1.saturating_sub(old.1));
    if all == 0 { 0 } else { (100. - idle as f64 / all as f64 * 100.).round() as u32 }
}
/// In tenths of a gibibyte.
fn used(meminfo: &str) -> u32 {
    let of = |name: &str| meminfo.lines().find_map(|l| l.strip_prefix(name)?.split_whitespace().next()?.parse::<f64>().ok()).unwrap_or_default();
    ((of("MemTotal:") - of("MemAvailable:")) / 1024. / 1024. * 10.).round() as u32
}

/// For pre_exec: PR_SET_PDEATHSIG, SIGTERM.
fn die_with_us() -> std::io::Result<()> {
    // SAFETY: a system call without memory of ours.
    unsafe { prctl(1, 15) };
    Ok(())
}
unsafe extern "C" {
    fn prctl(option: i32, ...) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pictures_as_control_center_chooses_them() {
        assert_eq!([(0.5, true), (0., false), (0.332, false), (0.5, false), (0.667, false), (1.2, false)].map(|v| sound_picture(v, false)),
            ["sound-muted", "sound-muted", "sound-1", "sound-2", "sound-3", "sound-3"]);
        assert_eq!((sound_picture((0.5, false), true), sound_picture((0.5, true), true)), ("headphones", "sound-muted"));
        assert_eq!([(false, 20, 0., 4), (true, 30, 0., 4), (true, 50, 0., 4), (true, 100, 90., 1), (true, 100, 90., 4), (true, 100, 50., 0), (true, 100, 5., 4)].map(|(a, b, c, d)| wifi_picture(a, b, c, d)),
            ["wifi-off", "wifi-0", "wifi-0", "wifi-problem", "wifi-3", "wifi-2", "wifi-1"]);
    }
    #[test]
    fn only_lines_about_outputs() {
        let all = ["Event 'change' on sink #55", "Event 'change' on server #-1", "Event 'new' on client #70", "Event 'change' on sink-input #3", "Event 'change' on source #5"];
        assert_eq!(all.map(|l| matters(l, &OUTPUT)), [true, true, false, false, false]);
        assert_eq!(all.map(|l| matters(l, &INPUT)), [false, true, false, false, true]);
    }
    #[test]
    fn load_and_memory() {
        let (a, b) = (times("cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 1"), times("cpu  150 0 75 910 65 0 0 0 0 0"));
        assert_eq!((a, b, busy(a, b), busy(a, a)), ((850, 1000), (975, 1200), 38, 0));
        assert_eq!(used("MemTotal:       32768000 kB\nMemFree: 1 kB\nMemAvailable:   16384000 kB\n"), 156);
    }
    #[test]
    fn headphones_by_port_or_kind() {
        assert!(headphones(&serde_json::json!({"active_port": "analog-output-headphones"})));
        assert!(headphones(&serde_json::json!({"active_port": null, "properties": {"device.form_factor": "headset"}})));
        assert!(!headphones(&serde_json::json!({"active_port": "analog-output-speaker"})));
    }
}
