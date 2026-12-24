//! More of what our own menu bar shows (live.rs): desktops and window titles from Hyprland, who listens or watches from PipeWire, temperatures, updates and
//! the display's brightness. macOS only has the dots of the second.
use super::{Change, die_with_us, every};
use crate::{Event, hypr, system::output};
use calloop::channel::Sender;
use serde_json::Value;
use std::{collections::{BTreeMap, BTreeSet, HashMap}, fs, io::BufReader, os::{fd::AsRawFd, unix::process::CommandExt}, path::PathBuf, process::{Child, Command, Stdio}, sync::{Mutex, atomic::{AtomicBool, Ordering}, mpsc}, thread, time::Duration};

// -- Hyprland --

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Desktops {
    /// What the dispatchers call it (hypr::workspace), its name, and whether a window there asks for attention.
    pub all: Vec<(String, String, bool)>,
    /// The one that each display shows, and the title of its last window.
    pub shown: BTreeMap<String, (String, String)>,
    /// The one that somebody works on, marked in the bar of every display.
    pub now: String,
}

fn read(urgent: &mut Vec<String>) -> Desktops {
    let (workspaces, monitors) = (hypr::json("workspaces"), hypr::json("monitors"));
    if !urgent.is_empty() {
        let clients = hypr::json("clients");
        let shown: Vec<String> = monitors.as_array().into_iter().flatten().filter_map(|m| hypr::workspace(&m["activeWorkspace"])).collect();
        let of = |address: &str| clients.as_array().into_iter().flatten().find(|c| c["address"].as_str() == Some(address)).and_then(|c| hypr::workspace(&c["workspace"]));
        urgent.retain(|a| of(a).is_some_and(|w| !shown.contains(&w))); // seen
        let asking: Vec<String> = urgent.iter().filter_map(|a| of(a)).collect();
        return desktops(&workspaces, &monitors, &asking);
    }
    desktops(&workspaces, &monitors, &[])
}
fn desktops(workspaces: &Value, monitors: &Value, asking: &[String]) -> Desktops {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let list: Vec<(String, &Value)> = workspaces.as_array().into_iter().flatten().filter_map(|w| Some((hypr::workspace(w)?, w))).collect();
    let mut all: Vec<_> = list.iter().map(|(id, w)| (id.clone(), text(&w["name"]), asking.contains(id))).collect();
    all.sort_by_key(|w| w.0.parse().unwrap_or(i64::MAX)); // the named ones last, in the order in which they came
    let shown = monitors.as_array().into_iter().flatten().filter_map(|m| {
        let id = hypr::workspace(&m["activeWorkspace"])?;
        let title = list.iter().find(|w| w.0 == id).map(|w| title(&text(&w.1["lastwindowtitle"]))).unwrap_or_default();
        Some((text(&m["name"]), (id, title)))
    });
    let now = monitors.as_array().into_iter().flatten().find(|m| m["focused"] == true).and_then(|m| hypr::workspace(&m["activeWorkspace"])).unwrap_or_default();
    Desktops { all, shown: shown.collect(), now }
}
/// Without the app's name, which the bar already has, and not longer than 50 letters, as in the Waybar theme.
fn title(text: &str) -> String {
    let short = [" — Mozilla Firefox", " - Visual Studio Code", " — Dolphin", " - Discord"].iter().find_map(|end| text.strip_suffix(end)).unwrap_or(text).trim();
    if short.chars().count() > 50 { short.chars().take(49).collect::<String>().trim_end().to_string() + "…" } else { short.into() }
}

pub fn hyprland(stop: &AtomicBool, events: &Sender<Event>) {
    let (said, heard) = mpsc::channel();
    let Some(lines) = hypr::events() else { return };
    thread::spawn(move || {
        const ABOUT: [&str; 12] = ["workspacev2", "focusedmonv2", "createworkspacev2", "destroyworkspacev2", "moveworkspacev2", "renameworkspace", "openwindow", "closewindow", "movewindowv2", "activewindowv2", "windowtitlev2", "monitor"];
        for l in lines {
            let (what, of) = l.split_once(">>").unwrap_or((&l, ""));
            let asks = (what == "urgent").then(|| format!("0x{of}"));
            if (asks.is_some() || ABOUT.iter().any(|a| what.starts_with(a))) && said.send(asks).is_err() {
                return;
            }
        }
    });
    let mut urgent = vec![];
    loop {
        if stop.load(Ordering::Relaxed) || events.send(Event::Live(Change::Desktops(read(&mut urgent)))).is_err() {
            return;
        }
        let Ok(first) = heard.recv() else { return };
        thread::sleep(Duration::from_millis(15)); // several come at once, and a title may change all the time
        urgent.extend(first.into_iter().chain(heard.try_iter().flatten()));
    }
}

// -- Who listens or watches --

/// By what matters most, which is our order (the colours are in symbols.rs).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Sensor {
    Camera,
    Microphone,
    Screen,
    /// What the computer itself plays.
    Sound,
}

impl Sensor {
    pub fn name(self) -> &'static str {
        match self {
            Sensor::Camera => "Camera",
            Sensor::Microphone => "Microphone",
            Sensor::Screen => "Screen",
            Sensor::Sound => "Computer’s Sound",
        }
    }
}

pub fn sensors(stop: &AtomicBool, child: &Mutex<Option<Child>>, events: &Sender<Event>) {
    while !stop.load(Ordering::Relaxed) {
        let mut command = Command::new("pw-dump");
        command.args(["-m", "-N"]).stdout(Stdio::piped()).stderr(Stdio::null());
        // SAFETY: only calls prctl, which may be called between fork and exec.
        unsafe { command.pre_exec(die_with_us) };
        let Ok(mut c) = command.spawn() else { return };
        let out = c.stdout.take();
        *child.lock().unwrap() = Some(c);
        if stop.load(Ordering::Relaxed) {
            return end(child);
        }
        let mut known: HashMap<u64, Value> = HashMap::new();
        for part in serde_json::Deserializer::from_reader(BufReader::new(out.unwrap())).into_iter::<Vec<Value>>().map_while(Result::ok) {
            for o in part {
                let Some(id) = o["id"].as_u64() else { continue };
                if o["info"].is_null() { known.remove(&id) } else { known.insert(id, o) };
            }
            if stop.load(Ordering::Relaxed) || events.send(Event::Live(Change::Sensors(sensors_in(&known)))).is_err() {
                return end(child);
            }
        }
        end(child);
        thread::sleep(Duration::from_secs(2)); // PipeWire was started again
    }
}
fn end(child: &Mutex<Option<Child>>) {
    child.lock().unwrap().take().into_iter().for_each(|mut c| drop((c.kill(), c.wait())));
}
/// Each with the name of the app.
fn sensors_in(known: &HashMap<u64, Value>) -> Vec<(Sensor, String)> {
    let from = |id: u64| {
        let link = known.values().find(|o| o["type"].as_str().is_some_and(|t| t.ends_with(":Link")) && o["info"]["input-node-id"].as_u64() == Some(id))?;
        known.get(&link["info"]["output-node-id"].as_u64()?)
    };
    let of = |(id, o): (&u64, &Value)| {
        let p = &o["info"]["props"];
        if o["info"]["state"] != "running" || !p["node.link-group"].is_null() || p["stream.monitor"] == true || p["stream.monitor"] == "true" {
            return None; // that is PipeWire's own, such as a loopback, or only shows how loud it is
        }
        let what = match p["media.class"].as_str()? {
            "Stream/Input/Audio" => {
                let plays = p["stream.capture.sink"] == true || p["stream.capture.sink"] == "true" || from(*id).is_some_and(|s| s["info"]["props"]["media.class"] == "Audio/Sink");
                Some(if plays { Sensor::Sound } else { Sensor::Microphone })
            }
            "Stream/Input/Video" => Some(if from(*id).is_some_and(|s| s["info"]["props"]["media.role"] == "Camera") { Sensor::Camera } else { Sensor::Screen }),
            _ => None,
        }?;
        let name = ["application.name", "node.description", "node.name"].iter().find_map(|k| p[*k].as_str()).unwrap_or_default();
        Some((what, name.to_string()))
    };
    known.iter().filter_map(of).collect::<BTreeSet<_>>().into_iter().collect()
}

// -- Temperatures and brightness --

/// /sys, or what a test has in its place.
fn sys(path: &str) -> PathBuf {
    PathBuf::from(std::env::var("LIQUIDNIX_TEST_SYS").unwrap_or("/sys".into())).join(path)
}
fn folders(path: &str) -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = fs::read_dir(sys(path)).into_iter().flatten().flatten().map(|e| e.path()).collect();
    all.sort();
    all
}
fn line(path: PathBuf) -> Option<String> {
    Some(fs::read_to_string(path).ok()?.trim().to_string())
}
fn number(path: PathBuf) -> Option<f64> {
    line(path)?.parse().ok()
}
/// The first sensor of the first of these chips.
fn chip(names: &[&str]) -> Option<i32> {
    let all = folders("class/hwmon");
    let found = names.iter().find_map(|n| all.iter().find(|p| line(p.join("name")).as_deref() == Some(*n)))?;
    Some((number(found.join("temp1_input"))? / 1000.).round() as i32)
}
/// AMD's and Intel's processors, small boards, and what the firmware says.
fn processor() -> Option<i32> {
    chip(&["k10temp", "zenpower", "coretemp", "cpu_thermal", "acpitz"])
}
fn graphics() -> Option<i32> {
    chip(&["amdgpu", "nouveau", "radeon", "i915", "xe"]).or_else(|| {
        // Nvidia's own driver only tells its tool. A card that sleeps isn't woken for this
        let nvidia = folders("bus/pci/devices").into_iter().find(|p| line(p.join("vendor")).as_deref() == Some("0x10de") && line(p.join("class")).is_some_and(|c| c.starts_with("0x03")))?;
        if line(nvidia.join("power/runtime_status")).as_deref() == Some("suspended") {
            return None;
        }
        output("nvidia-smi", &["--query-gpu=temperature.gpu", "--format=csv,noheader"])?.lines().next()?.trim().parse().ok()
    })
}
pub fn temperature(stop: &AtomicBool, of_graphics: bool, events: &Sender<Event>) {
    every(stop, || if of_graphics { Change::Graphics(graphics()) } else { Change::Processor(processor()) }, events);
}

#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    got: i16,
}
unsafe extern "C" {
    fn poll(fds: *mut PollFd, n: std::ffi::c_ulong, ms: i32) -> i32;
}
/// The kernel says when the lamp's brightness changes.
pub fn brightness(stop: &AtomicBool, events: &Sender<Event>) {
    let Some(lamp) = folders("class/backlight").into_iter().next() else { return };
    let (path, most) = (lamp.join("actual_brightness"), number(lamp.join("max_brightness")).filter(|m| *m > 0.).unwrap_or(1.));
    while !stop.load(Ordering::Relaxed) {
        let Ok(file) = fs::File::open(&path) else { return };
        let now = number(path.clone()).map(|v| (v / most * 100.).round() as u32);
        if events.send(Event::Live(Change::Brightness(now))).is_err() {
            return;
        }
        let mut wait = PollFd { fd: file.as_raw_fd(), events: 2, got: 0 }; // POLLPRI
        // The first read of a file only arms it
        let _ = std::io::Read::read(&mut &file, &mut [0; 32]);
        // SAFETY: one entry, and the file is open while it waits. Not every driver says something, so it looks by itself now and then.
        unsafe { poll(&mut wait, 1, 5000) };
    }
}

// -- Updates --

/// How many packages have a newer version: Arch's own, and those from the AUR if there is a helper for it.
fn updates() -> Option<u32> {
    let count = |name: &str, args: &[&str]| {
        let out = Command::new(name).args(args).stderr(Stdio::null()).stdin(Stdio::null()).output().ok()?;
        // 2 from checkupdates and 1 from the others: nothing to do
        Some(String::from_utf8_lossy(&out.stdout).lines().filter(|l| l.contains("->")).count() as u32)
    };
    let own = count("checkupdates", &["--nocolor"]);
    let aur = count("paru", &["-Qua"]).or_else(|| count("yay", &["-Qua", "--color=never"]));
    (own.is_some() || aur.is_some()).then(|| own.unwrap_or(0) + aur.unwrap_or(0))
}
/// Asks every hour, and as soon as something was installed.
pub fn packages(stop: &AtomicBool, events: &Sender<Event>) {
    let installed = || fs::metadata("/var/lib/pacman/local").and_then(|m| m.modified()).ok();
    loop {
        let then = installed();
        if events.send(Event::Live(Change::Updates(updates()))).is_err() {
            return;
        }
        for _ in 0..360 {
            thread::sleep(Duration::from_secs(10));
            if stop.load(Ordering::Relaxed) {
                return;
            }
            if installed() != then {
                thread::sleep(Duration::from_secs(10)); // it may still be at it
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn numbers_and_titles() {
        let w = json!([{"id": 3, "name": "3", "lastwindowtitle": "a — Dolphin"}, {"id": 1, "name": "1", "lastwindowtitle": ""}, {"type": "normal", "name": "mail", "lastwindowtitle": "b"}, {"type": "special", "name": "special:x"}]);
        let d = desktops(&w, &json!([{"name": "A", "activeWorkspace": {"id": 3}}, {"name": "B", "activeWorkspace": {"id": 1}}]), &["1".into()]);
        assert_eq!(d.all, [("1".into(), "1".into(), true), ("3".into(), "3".into(), false), ("name:mail".into(), "mail".into(), false)]);
        assert_eq!((d.shown["A"].clone(), d.shown["B"].clone()), (("3".into(), "a".into()), ("1".into(), String::new())));
        assert_eq!((title(&"x".repeat(50)).chars().count(), title(&"x".repeat(51)).chars().last()), (50, Some('…')));
    }

    #[test]
    fn who_listens() {
        let node = |id: u64, class: &str, more: Value| {
            let mut p = json!({"media.class": class});
            p.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
            (id, json!({"id": id, "type": "PipeWire:Interface:Node", "info": {"state": "running", "props": p}}))
        };
        let link = |id: u64, a: u64, b: u64| (id, json!({"id": id, "type": "PipeWire:Interface:Link", "info": {"output-node-id": a, "input-node-id": b}}));
        let of = |all: Vec<(u64, Value)>| sensors_in(&all.into_iter().collect()).first().map(|s| s.0);
        assert_eq!(of(vec![node(1, "Stream/Input/Audio", json!({"node.link-group": "loopback-1"})), node(2, "Audio/Source", json!({}))]), None);
        assert_eq!(of(vec![node(1, "Stream/Input/Audio", json!({}))]), Some(Sensor::Microphone));
        assert_eq!(of(vec![node(1, "Stream/Input/Audio", json!({})), node(2, "Audio/Sink", json!({})), link(3, 2, 1)]), Some(Sensor::Sound));
        assert_eq!(of(vec![node(1, "Stream/Input/Video", json!({})), node(2, "Video/Source", json!({"media.role": "Camera"})), link(3, 2, 1), node(4, "Stream/Input/Audio", json!({}))]), Some(Sensor::Camera));
        assert_eq!(of(vec![node(1, "Stream/Input/Video", json!({})), node(2, "Video/Source", json!({})), link(3, 2, 1)]), Some(Sensor::Screen));
    }
}
