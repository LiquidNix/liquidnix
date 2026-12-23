//! What Control Center shows and changes, through the usual command line tools. Everything slow runs on a worker thread.
use crate::Event;
use calloop::channel::Sender;
use serde_json::Value;
use std::{process::{Command, Stdio}, sync::mpsc, thread, time::Duration};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Media {
    pub title: String,
    pub artist: String,
    pub playing: bool,
}

/// None: this computer has no such thing, so its control is left out.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub wifi: Option<(bool, String)>,
    pub bluetooth: Option<(bool, String)>,
    pub volume: Option<(f64, bool)>,
    pub output: String,
    pub brightness: Option<f64>,
    pub night: Option<bool>,
    pub media: Option<Media>,
}

pub enum Job {
    /// A shell command.
    Run(String),
    /// Like Run, but only the newest one with this name counts: for sliders.
    Set(&'static str, String),
    Poll,
}

pub fn output(command: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(command).args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn worker(events: Sender<Event>) -> mpsc::Sender<Job> {
    let (sender, jobs) = mpsc::channel::<Job>();
    thread::spawn(move || {
        while let Ok(first) = jobs.recv() {
            let mut queue = vec![first];
            queue.extend(jobs.try_iter());
            let mut poll = false;
            for i in 0..queue.len() {
                match &queue[i] {
                    Job::Poll => poll = true,
                    Job::Set(name, _) if queue[i + 1..].iter().any(|j| matches!(j, Job::Set(n, _) if n == name)) => {}
                    Job::Run(c) | Job::Set(_, c) => {
                        let _ = Command::new("sh").args(["-c", c]).stdin(Stdio::null()).stdout(Stdio::null()).status();
                    }
                }
            }
            if poll && events.send(Event::Status(Box::new(status()))).is_err() {
                return;
            }
        }
    });
    sender
}

pub fn status() -> Status {
    thread::scope(|s| {
        let wifi = s.spawn(wifi);
        let bluetooth = s.spawn(bluetooth);
        let media = s.spawn(media);
        let sink = s.spawn(|| output("pactl", &["-f", "json", "list", "sinks"]).map(|t| sink_name(&t)).unwrap_or_default());
        let night = s.spawn(|| output("hyprctl", &["hyprsunset", "temperature"])?.parse::<f64>().ok().map(|t| t < 5900.));
        let brightness = s.spawn(brightness);
        let volume = level(false);
        Status {
            wifi: wifi.join().ok().flatten(),
            bluetooth: bluetooth.join().ok().flatten(),
            volume,
            output: sink.join().unwrap_or_default(),
            brightness: brightness.join().ok().flatten(),
            night: night.join().ok().flatten(),
            media: media.join().ok().flatten(),
        }
    })
}

/// PulseAudio itself, which stays where it is there already. `wpctl` only knows PipeWire. Asked again until a server has answered.
fn pulseaudio() -> bool {
    static ANSWER: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    ANSWER.get().copied().unwrap_or_else(|| match output("pactl", &["info"]) {
        Some(info) if info.contains("PulseAudio (on PipeWire") => *ANSWER.get_or_init(|| false),
        Some(info) if info.to_lowercase().contains(": pulseaudio") => *ANSWER.get_or_init(|| true),
        _ => false,
    })
}
/// The volume of the default output or input, and whether it is muted.
pub fn level(input: bool) -> Option<(f64, bool)> {
    if !pulseaudio() {
        return volume(&output("wpctl", &["get-volume", if input { "@DEFAULT_AUDIO_SOURCE@" } else { "@DEFAULT_AUDIO_SINK@" }])?);
    }
    let ask = |what: &str| output("env", &["LC_ALL=C", "pactl", &format!("get-{}-{what}", if input { "source" } else { "sink" }), if input { "@DEFAULT_SOURCE@" } else { "@DEFAULT_SINK@" }]);
    Some((loudest(&ask("volume")?)?, ask("mute")?.contains("yes")))
}
/// "Volume: front-left: 65536 / 100% / 0.00 dB,   front-right: …"
fn loudest(text: &str) -> Option<f64> {
    text.lines().next()?.split(" / ").filter_map(|p| p.rsplit(' ').next()?.parse::<u32>().ok()).max().map(|v| v as f64 / 65536.)
}
pub enum Sound {
    Mute,
    /// Louder or quieter by this part, at most as loud as the device is made for.
    By(f64),
    To(f64),
}
/// What a shell has to run for it.
pub fn sound_command(input: bool, what: Sound) -> String {
    if !pulseaudio() {
        let of = if input { "@DEFAULT_AUDIO_SOURCE@" } else { "@DEFAULT_AUDIO_SINK@" };
        return match what {
            Sound::Mute => format!("wpctl set-mute {of} toggle"),
            Sound::By(v) => format!("wpctl set-volume -l 1 {of} {}%{}", v.abs() * 100., if v < 0. { '-' } else { '+' }),
            Sound::To(v) => format!("wpctl set-volume {of} {v:.3}"),
        };
    }
    let (kind, of) = if input { ("source", "@DEFAULT_SOURCE@") } else { ("sink", "@DEFAULT_SINK@") };
    match what {
        Sound::Mute => format!("pactl set-{kind}-mute {of} toggle"),
        Sound::By(v) if level(input).is_some_and(|l| l.0 + v > 1.) => format!("pactl set-{kind}-volume {of} 100%"),
        Sound::By(v) => format!("pactl set-{kind}-volume {of} {:+}%", v * 100.),
        Sound::To(v) => format!("pactl set-{kind}-volume {of} {:.1}%", v * 100.),
    }
}
/// Heard again, whatever was before.
pub fn unmute() -> &'static str {
    if pulseaudio() { "pactl set-sink-mute @DEFAULT_SINK@ 0" } else { "wpctl set-mute @DEFAULT_AUDIO_SINK@ 0" }
}
pub fn volume(text: &str) -> Option<(f64, bool)> {
    let value = text.strip_prefix("Volume: ")?.split_whitespace().next()?.parse().ok()?;
    Some((value, text.contains("[MUTED]")))
}

fn sink_name(json: &str) -> String {
    let default = output("pactl", &["get-default-sink"]).unwrap_or_default();
    sinks(json).into_iter().find(|s| s.0 == default).map(|s| s.1).unwrap_or_default()
}

/// Name and description of the sound outputs.
pub fn sinks(json: &str) -> Vec<(String, String)> {
    let list: Value = serde_json::from_str(json).unwrap_or_default();
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    list.as_array().map_or(&[][..], |v| v).iter().map(|s| (text(&s["name"]), text(&s["description"]))).collect()
}

fn wifi() -> Option<(bool, String)> {
    if !output("nmcli", &["-t", "-f", "TYPE", "device"])?.lines().any(|l| l == "wifi") {
        return None;
    }
    let on = output("nmcli", &["radio", "wifi"])? == "enabled";
    let active = output("nmcli", &["-t", "-f", "TYPE,NAME", "connection", "show", "--active"]).unwrap_or_default();
    let name = active.lines().find_map(|l| l.strip_prefix("802-11-wireless:")).unwrap_or_default().replace("\\:", ":");
    Some((on, name))
}

fn bluetooth() -> Option<(bool, String)> {
    let show = output("bluetoothctl", &["show"]).filter(|s| s.contains("Controller"))?;
    let on = show.contains("Powered: yes");
    let devices = if on { output("bluetoothctl", &["devices", "Connected"]).unwrap_or_default() } else { String::new() };
    Some((on, devices.lines().filter_map(|l| l.splitn(3, ' ').nth(2)).collect::<Vec<_>>().join(", ")))
}

/// A real backlight if there is one, otherwise hyprsunset's gamma, which dims the picture and not the lamp.
fn brightness() -> Option<f64> {
    if let Some(v) = backlight() {
        return Some(v);
    }
    output("hyprctl", &["hyprsunset", "gamma"])?.parse::<f64>().ok().map(|g| g / 100.)
}

fn backlight() -> Option<f64> {
    let line = output("brightnessctl", &["-m", "-c", "backlight"])?;
    line.split(',').nth(3)?.trim_end_matches('%').parse::<f64>().ok().map(|v| v / 100.)
}

pub fn brightness_command(value: f64) -> String {
    let percent = (value.clamp(0.1, 1.) * 100.).round(); // never black: the way back must stay visible
    format!("if [ -n \"$(brightnessctl -m -c backlight 2>/dev/null)\" ]; then brightnessctl -q -c backlight set {percent}%; else hyprctl hyprsunset gamma {percent}; fi")
}

fn media() -> Option<Media> {
    let text = output("playerctl", &["metadata", "--format", "{{status}}\n{{title}}\n{{artist}}"])?;
    let mut lines = text.lines();
    let playing = lines.next()? == "Playing";
    Some(Media { playing, title: lines.next().unwrap_or_default().into(), artist: lines.next().unwrap_or_default().into() }).filter(|m| !m.title.is_empty())
}

/// Networks in reach, and whether this computer is in them. The one in use is first, then those that are known, then the strongest.
pub fn networks() -> Vec<(String, bool)> {
    let known = output("nmcli", &["-t", "-f", "TYPE,NAME", "connection", "show"]).unwrap_or_default();
    let known: Vec<String> = known.lines().filter_map(|l| l.strip_prefix("802-11-wireless:")).map(plain).collect();
    let mut list: Vec<(String, bool)> = vec![];
    for line in output("nmcli", &["-t", "-f", "IN-USE,SSID", "device", "wifi", "list", "--rescan", "no"]).unwrap_or_default().lines() {
        let Some((used, name)) = line.split_once(':') else { continue };
        let name = plain(name);
        match list.iter_mut().find(|n| n.0 == name) {
            _ if name.is_empty() => {}
            Some(n) => n.1 |= used == "*", // another access point of the same network
            None => list.push((name, used == "*")),
        }
    }
    list.sort_by_key(|n| (!n.1, !known.contains(&n.0)));
    list
}
/// nmcli -t puts a backslash before a colon and a backslash.
fn plain(name: &str) -> String {
    let (mut out, mut after) = (String::new(), false);
    for c in name.chars() {
        after = c == '\\' && !after;
        if !after {
            out.push(c);
        }
    }
    out
}

/// Those that are paired: address, name, connected. And the others in reach that say what they are called.
#[allow(clippy::type_complexity)]
pub fn bluetooth_devices() -> (Vec<(String, String, bool)>, Vec<(String, String)>) {
    let list = |what: &[&str]| -> Vec<(String, String)> {
        let text = output("bluetoothctl", &[&["devices"], what].concat()).unwrap_or_default();
        text.lines().filter_map(|l| l.strip_prefix("Device ")?.split_once(' ')).map(|(a, n)| (a.into(), n.into())).collect()
    };
    let (known, connected) = (list(&["Paired"]), list(&["Connected"]));
    let named = |d: &(String, String)| d.1.replace('-', ":") != d.0 && !known.iter().any(|k| k.0 == d.0);
    let near = list(&[]).into_iter().filter(named).collect();
    let on = |a: &str| connected.iter().any(|c| c.0 == a);
    (known.iter().map(|(a, n)| (a.clone(), n.clone(), on(a))).collect(), near)
}

/// A list that changes while its menu is open: networks or devices are looked for as long as the other end of this lives.
pub fn watch(what: crate::menu::Watch, open: std::sync::Weak<()>, events: Sender<Event>) {
    use crate::menu::Watch;
    thread::spawn(move || {
        let args: &[&str] = match what {
            Watch::Wifi => &["nmcli", "device", "wifi", "rescan"],
            // BlueZ stops looking when the program that asked for it goes
            Watch::Bluetooth => &["bluetoothctl", "--timeout", "120", "scan", "on"],
        };
        let search = Command::new(args[0]).args(&args[1..]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        let mut last = String::new();
        'open: loop {
            for _ in 0..10 {
                thread::sleep(Duration::from_millis(150));
                if open.strong_count() == 0 {
                    break 'open;
                }
            }
            let items = if what == Watch::Wifi { crate::bar::networks() } else { crate::bar::bluetooth() };
            let now = items.iter().map(|i| format!("{}{}\n", i.label, i.checked)).collect();
            if now != last && events.send(Event::Watched(what, items)).is_err() {
                break;
            }
            last = now;
        }
        if let Ok(mut s) = search {
            let _ = s.kill();
            let _ = s.wait();
        }
    });
}

pub fn wait_then_poll(jobs: &mpsc::Sender<Job>, ms: u64) {
    let jobs = jobs.clone();
    thread::spawn(move || {
        thread::sleep(Duration::from_millis(ms));
        let _ = jobs.send(Job::Poll);
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn volumes_of_pulseaudio() {
        assert_eq!(super::loudest("Volume: front-left: 32768 /  50% / -18.06 dB,   front-right: 65536 / 100% / 0.00 dB\n        balance 0.33"), Some(1.));
        assert_eq!(super::loudest("Volume: mono: 16384 /  25% / -36.12 dB"), Some(0.25));
        assert_eq!(super::loudest(""), None);
    }
    #[test]
    fn answers() {
        assert_eq!(super::volume("Volume: 0.65"), Some((0.65, false)));
        assert_eq!(super::volume("Volume: 1.00 [MUTED]"), Some((1., true)));
        assert_eq!(super::sinks(r#"[{"name":"a","description":"Speakers"}]"#), [("a".to_string(), "Speakers".to_string())]);
    }
}
