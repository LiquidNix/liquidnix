//! When nobody touches the computer: dim, screen off, lock, sleep, and the warnings of an empty battery.
//! hypridle is the clock. `liquidnix-shell idle` writes its file from the settings and becomes it; ../session/units has the service.
use crate::{Event, notify::Note, overlay::{Gfx, Overlay}, settings};
use calloop::channel::Sender;
use std::{fs, os::unix::process::CommandExt, path::PathBuf, process::Command, time::{Duration, Instant}};

/// IODisplayWrangler::start, 14ceb6a7: so long before the screen goes off it gets darker.
const DIM: u32 = 15;
/// AppleBacklightDisplay::setPowerState, 14ce5595: fades by 768 of 1024, or all the way if the lamp was below half already. Without a lamp to ask it is always this.
const DARK: f64 = 0.75;
/// Ours. The time is set for each display by the system there, and the VM has no display with a lamp.
const FADE: Duration = Duration::from_millis(500);

/// hypridle's file. Each time is in seconds after the last touch.
fn file(shell: &str) -> String {
    let on_battery = std::env::var("ON_BATTERY").unwrap_or("/usr/share/liquidnix/session/on-battery".into()); // another for the test
    let mut out = format!(
        "general {{\n    lock_cmd = /usr/share/liquidnix/session/lock\n    before_sleep_cmd = loginctl lock-session\n    after_sleep_cmd = {}\n}}\n",
        screen(true),
    );
    let mut at = |seconds: u32, only: &str, what: &str, back: &str| {
        let back = if back.is_empty() { String::new() } else { format!("    on-resume = {back}\n") };
        out += &format!("listener {{\n    timeout = {seconds}\n    on-timeout = {only}{what}\n{back}}}\n");
    };
    for (power, only) in [("battery", format!("{on_battery} && ")), ("mains", format!("! {on_battery} && "))] {
        let off = (settings::number(&format!("energy.screen_{power}")) * 60.) as u32;
        if off > 0 {
            at(off.saturating_sub(DIM).max(1), &only, &format!("{shell} msg dim on"), &format!("{shell} msg dim off"));
            at(off, &only, &screen(false), &screen(true));
            let lock = settings::number("lock.after");
            if lock >= 0. {
                at(off + lock as u32, &only, "loginctl lock-session", "");
            }
        }
        let sleep = (settings::number(&format!("energy.sleep_{power}")) * 60.) as u32;
        if sleep > 0 {
            // The computer never sleeps before its screen: the Mac waits for the display first
            at(if off > 0 { sleep.max(off + 1) } else { sleep }, &only, "systemctl suspend", "");
        }
    }
    out
}
fn screen(on: bool) -> String {
    format!("hyprctl dispatch 'hl.dsp.dpms({{ action = \"{}\" }})'", if on { "enable" } else { "disable" })
}

pub fn run() -> Result<(), Box<dyn std::error::Error>> {
    let path = PathBuf::from(std::env::var("XDG_RUNTIME_DIR")?).join("liquidnix-idle.conf");
    fs::write(&path, file("liquidnix-shell"))?;
    Err(Command::new("hypridle").arg("-c").arg(path).exec().into())
}

/// Starts the clock again when one of its settings has changed.
pub fn settings_changed() {
    static LAST: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
    let now = file("");
    let before = std::mem::replace(&mut *LAST.lock().unwrap(), now.clone());
    if settings::session() && !before.is_empty() && before != now {
        let _ = Command::new("systemctl").args(["--user", "try-restart", "liquidnix-idle.service"]).status();
    }
}

// -- Dimming --

/// A dark sheet over each monitor that lets everything through. It is the picture that gets darker and not the lamp, so it works on every display, and if
/// the shell should end meanwhile nothing stays dark.
pub struct Dim {
    pub sheets: Vec<Overlay>,
    since: Instant,
}
impl Dim {
    pub fn new(sheets: Vec<Overlay>) -> Self {
        Self { sheets, since: Instant::now() }
    }
    pub fn show(&mut self, gfx: &mut Gfx) -> Result<(), Box<dyn std::error::Error>> {
        let part = (self.since.elapsed().as_secs_f64() / FADE.as_secs_f64()).min(1.);
        for o in self.sheets.iter_mut().filter(|o| o.ready()) {
            o.veil = DARK * part;
            o.show(gfx, None, part < 1.)?;
        }
        Ok(())
    }
}

// -- Battery --

/// How full, and whether it is being emptied. None: no battery. Like ../session/on-battery.
fn battery() -> Option<(u32, bool)> {
    let folder = std::env::var("POWER_SUPPLY").unwrap_or("/sys/class/power_supply".into());
    let read = |p: &PathBuf, name: &str| fs::read_to_string(p.join(name)).unwrap_or_default().trim().to_string();
    let all = fs::read_dir(folder).ok()?.flatten().map(|e| e.path()).filter(|p| read(p, "type") == "Battery" && read(p, "scope") != "Device");
    let all: Vec<(u32, bool)> = all.filter_map(|p| Some((read(&p, "capacity").parse().ok()?, read(&p, "status") == "Discharging"))).collect();
    let count = all.len() as u32;
    (count > 0).then(|| (all.iter().map(|b| b.0).sum::<u32>() / count, all.iter().any(|b| b.1)))
}

/// powerd's levels (its function that posts com.apple.system.powersources.lowbattery): 2 at 10 % and 3 at 2 %. Each is told once, and again only after the
/// computer was plugged in.
#[derive(Default)]
struct Warned(u8);
impl Warned {
    fn look(&mut self, (percent, empties): (u32, bool)) -> Option<u8> {
        let level = if !empties { 0 } else if percent <= 2 { 3 } else if percent <= 10 { 2 } else { 1 };
        let news = level >= 2 && level > self.0;
        // It doesn't go back while the number trembles
        self.0 = if level == 0 { 0 } else { self.0.max(level) };
        news.then_some(level)
    }
}

pub fn watch_battery(events: Sender<Event>) {
    std::thread::spawn(move || {
        let mut warned = Warned::default();
        while let Some(now) = battery() {
            if let Some(level) = warned.look(now) {
                // ControlCenter's notification "low-battery": it comes through Do Not Disturb
                let _ = events.send(Event::Notify(Box::new(Note {
                    id: 0xba77_0000 + level as u32,
                    app: "Battery".into(),
                    icon: "battery-caution".into(),
                    image: None,
                    title: "Low Battery".into(),
                    body: "Plug it in soon, or the computer goes to sleep.".into(),
                    actions: vec![],
                    critical: true,
                    transient: false,
                    timeout: 0,
                    progress: None, sound: true,
                })));
                if level == 3 {
                    // Time to find the cable
                    std::thread::sleep(Duration::from_secs(60));
                    if battery().is_some_and(|(p, empties)| empties && p <= 2) {
                        let _ = Command::new("systemctl").arg("suspend").status();
                    }
                }
            }
            std::thread::sleep(Duration::from_secs(if std::env::var_os("POWER_SUPPLY").is_some() { 1 } else { 20 }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn battery_warnings() {
        let mut w = Warned::default();
        let said: Vec<_> = [(11, true), (10, true), (9, true), (11, true), (10, true), (2, true), (1, true), (1, false), (3, true)].into_iter().map(|b| w.look(b)).collect();
        assert_eq!(said, [None, Some(2), None, None, None, Some(3), None, None, Some(2)]);
    }
    #[test]
    fn times() {
        // As they are at first: 2 minutes on battery and 10 on mains for the screen, sleep only on battery
        let f = file("liquidnix-shell");
        let times: Vec<u32> = f.lines().filter_map(|l| l.trim().strip_prefix("timeout = ")?.parse().ok()).collect();
        assert_eq!(times, [105, 120, 120, 180, 585, 600, 600]);
        assert_eq!(f.matches('{').count(), f.matches('}').count());
    }
}
