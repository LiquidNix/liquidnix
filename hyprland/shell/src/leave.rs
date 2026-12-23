//! Logging out, restarting and shutting down as loginwindow does it: ask, close every app, stop if one doesn't want to, and open them again at the next login.
use crate::{Action, Event, alert::Question, apps::{self, App}, hypr, menu::Item, settings};
use calloop::channel::Sender;
use serde_json::{Value, json};
use std::{collections::{HashMap, HashSet}, path::PathBuf, process::{Command, Stdio}, sync::Mutex, time::{Duration, Instant}};

/// Nobody answers: loginwindow does it by itself then.
pub const TIME: Duration = Duration::from_secs(60);
/// An app that doesn't ask anything but doesn't close either. Ours: loginwindow's own time isn't known, its code is encrypted.
const PATIENCE: Duration = Duration::from_secs(20);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum How {
    LogOut,
    Restart,
    ShutDown,
    /// Into the settings of the computer's firmware, which a Mac doesn't have.
    Firmware,
}

/// What is going on: a second question would come too late.
static LEAVING: Mutex<Option<How>> = Mutex::new(None);

/// The row of the logo menu, with the user's name as there.
pub fn item(how: How) -> Item {
    let label = match how {
        How::LogOut => format!("Log Out {}…", user()),
        How::Restart => "Restart…".into(),
        How::ShutDown => "Shut Down…".into(),
        How::Firmware => "Restart to Firmware…".into(),
    };
    Item::new(label, how.ask(false))
}
fn user() -> String {
    let name = std::env::var("USER").unwrap_or_default();
    let all = std::fs::read_to_string("/etc/passwd").unwrap_or_default();
    let full = all.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|w| w[0] == name).and_then(|w| w.get(4)?.split(',').next().map(str::to_string));
    full.filter(|f| !f.is_empty()).unwrap_or(name)
}

impl How {
    pub fn ask(self, power: bool) -> Action {
        // Only our own session opens the windows again; another desktop has its own way
        let reopen = settings::session().then(|| settings::on("session.reopen"));
        Action::Ask(Box::new(Question { reopen, ..self.question(power) }))
    }
    /// loginwindow's words. `power`: the button of the computer was pressed, and all of it can be chosen.
    pub fn question(self, power: bool) -> Question {
        let (icon, title, text, yes) = match self {
            How::LogOut => ("log-out", "Are you sure you want to quit all applications and log out now?", "If you do nothing, you will be logged out automatically in %.", "Log Out"),
            How::Restart => ("restart", "Are you sure you want to restart your computer now?", "If you do nothing, the computer will restart automatically in %.", "Restart"),
            How::ShutDown => ("shut-down", "Are you sure you want to shut down your computer now?", "If you do nothing, the computer will shut down automatically in %.", "Shut Down"),
            How::Firmware => ("restart", "Restart now, into the settings of the firmware?", "If you do nothing, the computer will restart automatically in %.", "Restart"),
        };
        let mut q = Question::new(&picture(icon), title, text, yes, Action::Leave(self, None));
        q.timed = true;
        if power {
            q.more = vec![("Sleep".into(), Action::Shell("exec systemctl suspend".into())), ("Restart".into(), Action::Leave(How::Restart, None))];
        }
        q
    }
    /// "“Kate” interrupted logout.", "To continue logging out, quit “Kate”."
    fn words(self) -> (&'static str, &'static str, &'static str) {
        match self {
            How::LogOut => ("logout", "logging out", "logged out"),
            How::Restart | How::Firmware => ("restart", "restarting", "restarted"),
            How::ShutDown => ("shut down", "shutting down", "shut down"),
        }
    }
    fn go(self) -> Result<(), String> {
        let system = |words: &[&str]| {
            let out = Command::new("systemctl").args(words).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
            if out.status.success() { Ok(()) } else { Err(String::from_utf8_lossy(&out.stderr).trim().to_string()) }
        };
        match self {
            How::LogOut => Ok(hypr::dispatch("exit()")),
            How::Restart => system(&["reboot"]),
            How::ShutDown => system(&["poweroff"]),
            How::Firmware => system(&["reboot", "--firmware-setup"]),
        }
    }
}

/// loginwindow's own, a person or an arrow in a grey disc, or what the icon theme has.
fn picture(name: &str) -> String {
    let file = crate::assets::path(format!("dialogs/{name}@2x.png"));
    if file.is_file() { file.display().to_string() } else { "system-shutdown".into() }
}

/// Another thread does it all: the windows are closed there, and nothing here waits.
pub fn start(how: How, reopen: Option<bool>, all: Vec<App>, events: Sender<Event>) {
    let already = LEAVING.lock().unwrap().replace(how);
    if let Some(before) = already {
        *LEAVING.lock().unwrap() = already;
        let title = format!("Your computer is already {}.", before.words().1);
        let told = Question { cancel: false, ..Question::new(&picture("shut-down"), title, "", "OK", Action::Close) };
        return drop(events.send(Event::Ask(Box::new(told))));
    }
    if let Some(on) = reopen && let Err(e) = settings::set("session.reopen", on.into()) {
        eprintln!("liquidnix-shell: {e}");
    }
    std::thread::spawn(move || {
        let kept = if reopen == Some(true) { open_now(&all) } else { json!([]) };
        while let Some((app, why)) = close_all(&all) {
            if !again(how, &app, why) {
                *LEAVING.lock().unwrap() = None;
                return;
            }
        }
        if reopen.is_some() {
            keep(&kept);
        }
        if let Err(e) = how.go() {
            *LEAVING.lock().unwrap() = None;
            let _ = std::fs::remove_file(list());
            let told = Question { cancel: false, ..Question::new(&picture("shut-down"), format!("An app has interrupted {}.", how.words().0), e, "OK", Action::Close) };
            let _ = events.send(Event::Ask(Box::new(told)));
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Why {
    /// It asked something, and somebody chose to go on working.
    Canceled,
    Failed,
}

struct Window {
    address: String,
    class: String,
    pid: i64,
}
fn windows() -> Vec<Window> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let all = hypr::json("clients");
    // The window that says who stopped it isn't asked
    all.as_array().into_iter().flatten().filter(|c| c["mapped"] == true && c["class"] != "liquidnix-ask").map(|c| Window { address: text(&c["address"]), class: text(&c["class"]), pid: c["pid"].as_i64().unwrap_or(0) }).collect()
}

/// Asks all windows to close and waits. None: they are gone. Otherwise the app that is still there.
fn close_all(all: &[App]) -> Option<(App, Why)> {
    let first = windows();
    first.iter().for_each(|w| hypr::dispatch(&format!("window.close({{ window = \"address:{}\" }})", w.address)));
    let mut judge = Judge::new(first.iter().map(|w| (w.pid, w.address.clone())));
    let start = Instant::now();
    loop {
        std::thread::sleep(Duration::from_millis(100));
        let now = windows();
        if now.is_empty() {
            return None;
        }
        if let Some((pid, why)) = judge.look(now.iter().map(|w| (w.pid, w.address.as_str())), start.elapsed()) {
            let class = now.iter().find(|w| w.pid == pid).map_or("", |w| &w.class);
            return Some((apps::find(all, class), why));
        }
    }
}

/// Finds out from its windows whether an app asks something ("Do you want to save?") and what came of it. Wayland doesn't say.
struct Judge {
    first: HashMap<i64, HashSet<String>>,
    /// They had a window more than at the start.
    asking: HashSet<i64>,
    /// Since when nobody has asked anything.
    quiet: Duration,
}
impl Judge {
    fn new(first: impl Iterator<Item = (i64, String)>) -> Self {
        let mut all: HashMap<i64, HashSet<String>> = HashMap::new();
        first.for_each(|(pid, a)| _ = all.entry(pid).or_default().insert(a));
        Self { first: all, asking: HashSet::new(), quiet: Duration::ZERO }
    }
    fn look<'a>(&mut self, now: impl Iterator<Item = (i64, &'a str)>, time: Duration) -> Option<(i64, Why)> {
        // For each program: has it one of its first windows, and has it a new one?
        let mut state: HashMap<i64, (bool, bool)> = HashMap::new();
        for (pid, address) in now {
            let old = self.first.get(&pid).is_some_and(|f| f.contains(address));
            let s = state.entry(pid).or_default();
            (s.0, s.1) = (s.0 || old, s.1 || !old);
        }
        let mut asked = false;
        for (pid, (old, new)) in &state {
            if *new {
                self.asking.insert(*pid);
                asked = true;
            } else if *old && self.asking.contains(pid) {
                return Some((*pid, Why::Canceled));
            }
        }
        if asked {
            self.quiet = time;
        }
        // An app may put its question into its window, so it could also be that
        if time - self.quiet > PATIENCE { state.keys().min().map(|p| (*p, Why::Failed)) } else { None }
    }
}

/// The window of loginwindow for it, by liquidnix-ask. True: "Try Again".
fn again(how: How, app: &App, why: Why) -> bool {
    let ((noun, doing, done), name) = (how.words(), &app.name);
    let (title, text) = match why {
        Why::Canceled => (format!("“{name}” interrupted {noun}."), format!("To continue {doing}, quit “{name}”.")),
        Why::Failed => (
            format!("“{name}” did not quit, so your computer hasn’t {done}. Quit it to continue {doing}."),
            format!("If it doesn’t answer any more, choose Force Quit in the {} menu or press Meta-Option-Esc.", "LiquidNix"),
        ),
    };
    let program = Some(crate::apps::program().with_file_name("liquidnix-ask")).filter(|p| p.is_file()).unwrap_or("liquidnix-ask".into());
    Command::new(program).args(["stopped", &title, &text, &app.icon]).status().is_ok_and(|s| s.success())
}

/// The button of the computer asks instead of shutting down at once (../session/hyprland.lua has the key). logind gives it back when this program ends.
pub fn hold_power_key() {
    std::thread::spawn(|| {
        let Ok(bus) = zbus::blocking::Connection::system() else { return }; // then nobody shuts down at the button either
        let hold = || -> zbus::Result<zbus::zvariant::OwnedFd> {
            let login = zbus::blocking::Proxy::new(&bus, "org.freedesktop.login1", "/org/freedesktop/login1", "org.freedesktop.login1.Manager")?;
            login.call("Inhibit", &("handle-power-key", "LiquidNix", "Asks what to do", "block"))
        };
        match hold() {
            Ok(fd) => std::mem::forget(fd),
            Err(e) => eprintln!("liquidnix-shell: power button: {e}"),
        }
    });
}

fn list() -> PathBuf {
    let state = std::env::var("XDG_STATE_HOME").ok().filter(|p| p.starts_with('/')).map_or_else(|| std::env::home_dir().unwrap_or_default().join(".local/state"), PathBuf::from);
    state.join("liquidnix/reopen.json")
}
/// Each app once, with the desktop of its first window: like on the Mac, which windows it opens is the app's own matter.
fn open_now(all: &[App]) -> Value {
    let mut seen = HashSet::new();
    let clients = hypr::json("clients");
    let of = |c: &Value| {
        let app = apps::find(all, c["class"].as_str()?);
        // -98 and so on are special ones: hidden or minimised
        let number = c["workspace"]["id"].as_i64().filter(|n| *n > 0);
        (app.exec.is_some() && seen.insert(app.id.clone())).then(|| json!({ "app": app.id, "workspace": number }))
    };
    Value::Array(clients.as_array().into_iter().flatten().filter_map(of).collect())
}
fn keep(apps: &Value) {
    let file = list();
    let done = file.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| std::fs::write(&file, apps.to_string()));
    if let Err(e) = done {
        eprintln!("liquidnix-shell: {}: {e}", file.display());
    }
}
/// `liquidnix-shell reopen`, once at the start of our session. The list is used up by it, so a session that breaks off doesn't open old things.
pub fn reopen() {
    let file = list();
    let Ok(text) = std::fs::read_to_string(&file) else { return };
    let _ = std::fs::remove_file(&file);
    let kept: Value = serde_json::from_str(&text).unwrap_or_default();
    let all = apps::load_apps();
    for e in kept.as_array().into_iter().flatten() {
        let Some(app) = all.iter().find(|a| e["app"] == a.id.as_str() && !apps::at_login(a)) else { continue };
        let Some(exec) = &app.exec else { continue };
        let place = e["workspace"].as_i64().map_or(String::new(), |n| format!(", {{ workspace = \"{n} silent\" }}"));
        // JSON's quotes are also Lua's
        hypr::dispatch(&format!("exec_cmd({}{place})", json!(exec)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_stopped_it() {
        let first = || Judge::new([(1, "a".to_string()), (2, "b".into()), (2, "c".into())].into_iter());
        let s = Duration::from_secs;
        // 2 closes one window, asks about the other, and is let off
        let mut j = first();
        assert_eq!(j.look([(1, "a"), (2, "b")].into_iter(), s(1)), None);
        assert_eq!(j.look([(2, "b"), (2, "new")].into_iter(), s(2)), None);
        assert_eq!(j.look([(2, "b"), (2, "new")].into_iter(), s(300)), None, "a question may stay as long as it likes");
        assert_eq!(j.look([(2, "b")].into_iter(), s(301)), Some((2, Why::Canceled)));
        // It just doesn't close
        let mut j = first();
        assert_eq!(j.look([(1, "a")].into_iter(), s(19)), None);
        assert_eq!(j.look([(1, "a")].into_iter(), s(21)), Some((1, Why::Failed)));
        // It asked, and closed then
        let mut j = first();
        assert_eq!(j.look([(1, "a"), (1, "new")].into_iter(), s(1)), None);
        assert_eq!(j.look(std::iter::empty(), s(2)), None);
    }
    #[test]
    fn its_words() {
        assert_eq!(How::ShutDown.question(true).more.len(), 2);
        assert_eq!(How::LogOut.words(), ("logout", "logging out", "logged out"));
    }
}
