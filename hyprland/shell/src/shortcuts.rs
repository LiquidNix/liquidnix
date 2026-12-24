//! Keyboard shortcuts: what each does, macOS' key for it or ours, and what the user has changed. They are bindings of the running
//! Hyprland, never written into its configuration. What else has the same key there is paused by the plugin (../plugin/Shortcuts.cpp) and comes back.
use crate::{hypr, settings};
use std::{path::PathBuf, sync::Mutex};

#[derive(Clone, Copy)]
pub enum Does {
    /// A message to our own panels.
    Panel(&'static str),
    /// Our own program with these words.
    Own(&'static str),
    Run(&'static str),
    /// A dispatcher of Hyprland.
    Call(&'static str),
    /// The same with this number in place of the %.
    Number(&'static str, u32),
    Lock,
    /// A page of LiquidNix Settings.
    Page(&'static str),
}
use Does::*;

pub struct Shortcut {
    pub id: &'static str,
    pub title: &'static str,
    /// As Hyprland reads it. "code:12" is a place on the keyboard: the digits and the key left of 1 are the same keys on every keyboard, as on the Mac.
    pub key: &'static str,
    does: Does,
    /// Goes on while the key is held.
    repeats: bool,
}
const fn one(id: &'static str, title: &'static str, key: &'static str, does: Does) -> Shortcut {
    Shortcut { id, title, key, does, repeats: false }
}
const fn held(id: &'static str, title: &'static str, key: &'static str, does: Does) -> Shortcut {
    Shortcut { id, title, key, does, repeats: true }
}

const GO: &str = "focus({ workspace = % })";
const TAKE: &str = "window.move({ workspace = % })";
/// Groups in System Settings' order, with their name there or ours.
pub const GROUPS: &[(&str, &[Shortcut])] = &[
    ("Spotlight & Panels", &[
        one("spotlight", "Show Spotlight search", "SUPER + SPACE", Panel("spotlight")),
        one("apps", "Show Apps", "SUPER", Panel("apps")),
        one("clipboard", "Show clipboard history", "CTRL + ALT + V", Panel("do clipboard")),
        one("control-center", "Show Control Center", "", Panel("control-center")),
        one("notifications", "Show Notification Center", "", Panel("notifications")),
        one("dock", "Turn Dock hiding on/off", "ALT + SUPER + D", Panel("do dock-hiding")),
        one("quiet", "Turn Do Not Disturb on/off", "", Panel("do-not-disturb")),
        one("terminal", "Open a terminal", "CTRL + ALT + Return", Run("command -v xdg-terminal-exec >/dev/null && exec xdg-terminal-exec || exec ${TERMINAL:-kitty}")),
        one("shortcuts", "Show these shortcuts", "CTRL + ALT + K", Page("shortcuts")),
    ]),
    ("Mission Control", &[
        one("mission", "Mission Control", "CTRL + Up", Run("hyprctl liquidnix mission-control")),
        one("space-left", "Move left a space", "CTRL + Left", Call("focus({ workspace = \"r-1\" })")),
        one("space-right", "Move right a space", "CTRL + Right", Call("focus({ workspace = \"r+1\" })")),
        one("take-left", "Take the window left a space", "CTRL + SUPER + Left", Call("window.move({ workspace = \"r-1\" })")),
        one("take-right", "Take the window right a space", "CTRL + SUPER + Right", Call("window.move({ workspace = \"r+1\" })")),
        one("scratchpad", "Show or hide the scratchpad", "CTRL + ALT + S", Call("workspace.toggle_special()")),
        one("scratchpad-take", "Take the window to the scratchpad", "CTRL + ALT + SHIFT + S", Call("window.move({ workspace = \"special\" })")),
        one("space-1", "Switch to Desktop 1", "CTRL + code:10", Number(GO, 1)),
        one("space-2", "Switch to Desktop 2", "CTRL + code:11", Number(GO, 2)),
        one("space-3", "Switch to Desktop 3", "CTRL + code:12", Number(GO, 3)),
        one("space-4", "Switch to Desktop 4", "CTRL + code:13", Number(GO, 4)),
        one("space-5", "Switch to Desktop 5", "CTRL + code:14", Number(GO, 5)),
        one("space-6", "Switch to Desktop 6", "CTRL + code:15", Number(GO, 6)),
        one("space-7", "Switch to Desktop 7", "CTRL + code:16", Number(GO, 7)),
        one("space-8", "Switch to Desktop 8", "CTRL + code:17", Number(GO, 8)),
        one("space-9", "Switch to Desktop 9", "CTRL + code:18", Number(GO, 9)),
        one("space-10", "Switch to Desktop 10", "CTRL + code:19", Number(GO, 10)),
        one("take-1", "Take the window to Desktop 1", "CTRL + SHIFT + code:10", Number(TAKE, 1)),
        one("take-2", "Take the window to Desktop 2", "CTRL + SHIFT + code:11", Number(TAKE, 2)),
        one("take-3", "Take the window to Desktop 3", "CTRL + SHIFT + code:12", Number(TAKE, 3)),
        one("take-4", "Take the window to Desktop 4", "CTRL + SHIFT + code:13", Number(TAKE, 4)),
        one("take-5", "Take the window to Desktop 5", "CTRL + SHIFT + code:14", Number(TAKE, 5)),
        one("take-6", "Take the window to Desktop 6", "CTRL + SHIFT + code:15", Number(TAKE, 6)),
        one("take-7", "Take the window to Desktop 7", "CTRL + SHIFT + code:16", Number(TAKE, 7)),
        one("take-8", "Take the window to Desktop 8", "CTRL + SHIFT + code:17", Number(TAKE, 8)),
        one("take-9", "Take the window to Desktop 9", "CTRL + SHIFT + code:18", Number(TAKE, 9)),
        one("take-10", "Take the window to Desktop 10", "CTRL + SHIFT + code:19", Number(TAKE, 10)),
    ]),
    ("Apps", &[
        one("switcher", "Next app", "SUPER + Tab", Panel("switcher")),
        one("switcher-back", "Previous app", "SHIFT + SUPER + Tab", Panel("switcher-back")),
        one("app-window", "Move focus to next window", "SUPER + code:49", Panel("do next-window")),
        one("app-window-back", "Move focus to previous window", "SHIFT + SUPER + code:49", Panel("do previous-window")),
        one("quit", "Quit the app", "SUPER + Q", Panel("do quit")),
        one("hide", "Hide the app", "SUPER + H", Panel("do hide")),
        one("hide-others", "Hide the other apps", "ALT + SUPER + H", Panel("do hide-others")),
        one("force-quit", "Force Quit", "ALT + SUPER + Escape", Panel("do force-quit")),
    ]),
    ("Windows", &[
        one("close", "Close the window", "SUPER + W", Run("hyprctl liquidnix shortcuts close")),
        one("minimize", "Minimize", "SUPER + M", Run("hyprctl liquidnix minimize")),
        one("minimize-all", "Minimize all windows of the app", "ALT + SUPER + M", Panel("do minimize-all")),
        one("full-screen", "Full screen", "CTRL + SUPER + F", Call("window.fullscreen({ mode = \"fullscreen\" })")),
        one("fill", "Fill, and back to the size before", "CTRL + ALT + F", Call("window.fullscreen({ mode = \"maximized\" })")),
        one("previous-size", "Return to previous size", "CTRL + ALT + R", Panel("do previous-size")),
        one("center", "Center", "CTRL + ALT + C", Call("window.center()")),
        one("float", "Tiled or floating", "CTRL + ALT + T", Call("window.float({ action = \"toggle\" })")),
        one("split", "Side by side or one above the other", "CTRL + ALT + J", Call("layout(\"togglesplit\")")),
        one("group", "Group windows", "CTRL + ALT + G", Call("group.toggle()")),
        one("pin", "Keep on top on all desktops", "CTRL + ALT + P", Call("window.pin()")),
        one("go-left", "Go to the window on the left", "CTRL + ALT + Left", Call("focus({ direction = \"left\" })")),
        one("go-right", "Go to the window on the right", "CTRL + ALT + Right", Call("focus({ direction = \"right\" })")),
        one("go-up", "Go to the window above", "CTRL + ALT + Up", Call("focus({ direction = \"up\" })")),
        one("go-down", "Go to the window below", "CTRL + ALT + Down", Call("focus({ direction = \"down\" })")),
        one("move-left", "Move the window left, a floating one to that half", "CTRL + ALT + SHIFT + Left", Panel("do move-left")),
        one("move-right", "Move the window right, a floating one to that half", "CTRL + ALT + SHIFT + Right", Panel("do move-right")),
        one("move-up", "Move the window up, a floating one to that half", "CTRL + ALT + SHIFT + Up", Panel("do move-up")),
        one("move-down", "Move the window down, a floating one to that half", "CTRL + ALT + SHIFT + Down", Panel("do move-down")),
        held("narrower", "Make the window narrower", "CTRL + ALT + SUPER + Left", Call("window.resize({ x = -30, y = 0, relative = true })")),
        held("wider", "Make the window wider", "CTRL + ALT + SUPER + Right", Call("window.resize({ x = 30, y = 0, relative = true })")),
        held("shorter", "Make the window shorter", "CTRL + ALT + SUPER + Up", Call("window.resize({ x = 0, y = -30, relative = true })")),
        held("taller", "Make the window taller", "CTRL + ALT + SUPER + Down", Call("window.resize({ x = 0, y = 30, relative = true })")),
    ]),
    ("Input Sources", &[
        one("input-previous", "Select the previous input source", "CTRL + SPACE", Run("hyprctl switchxkblayout all prev")),
        one("input-next", "Select next source in Input menu", "CTRL + ALT + SPACE", Run("hyprctl switchxkblayout all next")),
    ]),
    ("Screenshots", &[
        one("shot", "Save picture of screen as a file", "SHIFT + SUPER + code:12", Own("capture screen")),
        one("shot-copy", "Copy picture of screen to the clipboard", "CTRL + SHIFT + SUPER + code:12", Own("capture screen copy")),
        one("part", "Save picture of selected area as a file", "SHIFT + SUPER + code:13", Own("capture part")),
        one("part-copy", "Copy picture of selected area to the clipboard", "CTRL + SHIFT + SUPER + code:13", Own("capture part copy")),
    ]),
    ("Session", &[
        one("lock", "Lock Screen", "CTRL + SUPER + Q", Lock),
        one("log-out", "Log Out", "SHIFT + SUPER + Q", Panel("do log-out")),
    ]),
];

pub fn all() -> impl Iterator<Item = &'static Shortcut> {
    GROUPS.iter().flat_map(|g| g.1)
}

/// What they send to the panels.
pub fn messages() -> impl Iterator<Item = &'static str> {
    all().filter_map(|s| if let Panel(m) = s.does { Some(m) } else { None })
}

/// The key that counts now, or nothing. "keys.set" has a line for each one that was changed: id=KEY.
pub fn key(id: &str) -> String {
    let set = settings::text("keys.set");
    let changed = set.lines().find_map(|l| l.split_once('=').filter(|l| l.0 == id)).map(|l| l.1.to_string());
    changed.unwrap_or_else(|| all().find(|s| s.id == id).map_or(String::new(), |s| s.key.into()))
}
/// "keys.set" with this one changed.
pub fn with(id: &str, key: &str) -> String {
    let set = settings::text("keys.set");
    let mut lines: Vec<String> = set.lines().filter(|l| l.split_once('=').is_some_and(|l| l.0 != id)).map(Into::into).collect();
    if all().any(|s| s.id == id && s.key != key) {
        lines.push(format!("{id}={key}"));
    }
    lines.join("\n")
}
pub fn off(id: &str) -> bool {
    settings::text("keys.off").lines().any(|l| l == id)
}
/// "keys.off" with this one the other way round.
pub fn turned(id: &str) -> String {
    let set = settings::text("keys.off");
    let mut lines: Vec<&str> = set.lines().filter(|l| *l != id && !l.is_empty()).collect();
    if !off(id) {
        lines.push(id);
    }
    lines.join("\n")
}
/// Another shortcut with the same key.
pub fn twin(id: &str) -> Option<&'static str> {
    let mine = key(id);
    all().find(|s| s.id != id && !off(id) && !off(s.id) && !mine.is_empty() && key(s.id).eq_ignore_ascii_case(&mine)).map(|s| s.title)
}

// ---- Those of the configuration from before ----

/// One of them, as previous.lua has read it.
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    /// Its keys, in our order.
    pub id: String,
    pub on: bool,
    pub text: String,
}
/// What Hyprland reads if it is started without us. In another session it is running already.
pub fn before_file() -> Option<PathBuf> {
    Some(crate::apps::config_dir().join("hypr/hyprland.lua")).filter(|p| settings::session() && p.is_file())
}
fn before_list() -> PathBuf {
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())).join(format!("liquidnix-previous-{}", std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()))
}
/// What was wrong with the file, and what was found until then.
pub fn before() -> (String, Vec<Before>) {
    listed(&std::fs::read_to_string(before_list()).unwrap_or_default())
}
fn listed(text: &str) -> (String, Vec<Before>) {
    let mut lines = text.lines();
    let problem = lines.next().unwrap_or_default().to_string();
    let mut all: Vec<Before> = vec![];
    for l in lines {
        let mut parts = l.splitn(3, '\t');
        let (Some(id), Some(on), Some(text)) = (parts.next(), parts.next(), parts.next()) else { continue };
        // The same keys twice are one choice
        match all.iter_mut().find(|b| b.id == id) {
            Some(b) => b.text += &format!(", {text}"),
            None => all.push(Before { id: id.into(), on: on == "on", text: text.into() }),
        }
    }
    (problem, all)
}
/// "keys.previous.set" with these on or off.
pub fn before_with(ids: &[String], on: bool) -> String {
    let set = settings::text("keys.previous.set");
    let mut lines: Vec<String> = set.lines().filter(|l| l.rsplit_once('=').is_some_and(|l| !ids.iter().any(|i| i == l.0))).map(Into::into).collect();
    lines.extend(ids.iter().map(|i| format!("{i}={}", if on { "on" } else { "off" })));
    lines.join("\n")
}
/// Digits and the key left of 1 are places in our list and letters in others.
fn same(ours: &str, theirs: &str) -> bool {
    let at = |k: &str| k.split(" + ").map(|p| match p.to_uppercase().as_str() {
        "0" => "CODE:19".to_string(),
        "GRAVE" => "CODE:49".into(),
        d if d.len() == 1 && d.as_bytes()[0].is_ascii_digit() => format!("CODE:{}", d.as_bytes()[0] - b'0' + 9),
        p => p.into(),
    }).collect::<Vec<_>>();
    !ours.is_empty() && at(ours) == at(theirs)
}
/// The Mac's shortcut that has these keys. It goes first.
pub fn above(theirs: &str) -> Option<&'static Shortcut> {
    all().find(|s| !off(s.id) && same(&key(s.id), theirs))
}
/// "keys.off" so that none of the Mac's takes keys from those of before.
pub fn only_free(before: &[Before]) -> String {
    all().filter(|s| off(s.id) || before.iter().any(|b| b.on && same(&key(s.id), &b.id))).map(|s| s.id).collect::<Vec<_>>().join("\n")
}
/// Takes them into the running Hyprland, or away.
fn take_before(on: bool, say: impl Fn(&str)) {
    const CODE: &str = include_str!("previous.lua");
    let (list, file) = (before_list(), before_file());
    let Some(file) = file.filter(|_| on) else {
        let _ = std::fs::remove_file(&list);
        // Nothing was ever read, so there is nothing to take away
        return say("for _, b in ipairs(LIQUIDNIX_PREVIOUS_KEYS or {}) do pcall(function() b:remove() end) end; LIQUIDNIX_PREVIOUS_KEYS = {}; for _, b in pairs(LIQUIDNIX_BASE or {}) do pcall(function() b:set_enabled(true) end) end");
    };
    let code = list.with_extension("lua");
    if let Err(e) = std::fs::write(&code, CODE) {
        return eprintln!("liquidnix-shell: shortcuts: {e}");
    }
    say(&format!("dofile({:?})(true, {:?}, {:?}, {:?})", code.to_string_lossy(), file.to_string_lossy(), settings::text("keys.previous.set"), list.to_string_lossy()));
}

const MODIFIERS: [(&str, &str); 4] = [("CTRL", "Control"), ("ALT", "Option"), ("SHIFT", "Shift"), ("SUPER", "Meta")];
/// From the modifiers of a keyboard, in the Mac's order, and the name of a key.
pub fn write(control: bool, option: bool, shift: bool, meta: bool, key: &str) -> String {
    let down = [control, option, shift, meta];
    let mut parts: Vec<&str> = MODIFIERS.iter().zip(down).filter(|m| m.1).map(|m| m.0.0).collect();
    if !key.is_empty() {
        parts.push(key);
    }
    parts.join(" + ")
}
/// For people: "Control+Shift+Meta+3".
pub fn words(key: &str) -> String {
    let word = |part: &str| -> String {
        if let Some(m) = MODIFIERS.iter().find(|m| m.0 == part) {
            return m.1.into();
        }
        if let Some(code) = part.strip_prefix("code:").and_then(|c| c.parse::<u32>().ok()) {
            return match code { 10..=18 => (code - 9).to_string(), 19 => "0".into(), 49 => "`".into(), _ => part.into() };
        }
        match part {
            "SPACE" => "Space".into(),
            "Prior" => "Page Up".into(),
            "Next" => "Page Down".into(),
            "BackSpace" => "Delete".into(),
            "Delete" => "Forward Delete".into(),
            // Hyprland takes names in any case, and some configurations have them all large
            _ if part.starts_with("mouse") => match part { "mouse:272" => "Click".into(), "mouse:273" => "Right Click".into(), "mouse_up" => "Scroll Up".into(), "mouse_down" => "Scroll Down".into(), _ => part.replace(':', " ") },
            _ if part.len() > 3 && part.chars().all(|c| c.is_ascii_uppercase()) => match part {
                "BACKSPACE" => "Delete".into(), "DELETE" => "Forward Delete".into(), "PRIOR" => "Page Up".into(), "NEXT" => "Page Down".into(),
                _ => part[..1].to_string() + &part[1..].to_lowercase(),
            },
            _ => part.strip_prefix("XF86").unwrap_or(part).replace('_', " "),
        }
    };
    key.split(" + ").filter(|p| !p.is_empty()).map(word).collect::<Vec<_>>().join("+")
}
/// Why this can't be one: nobody could type any more.
pub fn refused(key: &str) -> bool {
    let parts: Vec<&str> = key.split(" + ").collect();
    let last = parts.last().copied().unwrap_or_default();
    let alone = !parts.iter().any(|p| ["CTRL", "ALT", "SUPER"].contains(p));
    let harmless = last.starts_with("XF86") || matches!(last, "Print" | "Pause" | "Menu") || last.strip_prefix('F').is_some_and(|n| n.parse::<u32>().is_ok());
    alone && !harmless
}

/// What begins the description of our bindings, by which the plugin knows them.
const MARK: &str = "LiquidNix: ";

fn lua(s: &Shortcut, key: &str, shell: &str, lock: &str, page: impl Fn(&str) -> String) -> String {
    let run = |command: &str| format!("hl.dsp.exec_cmd({command:?})");
    let call = match s.does {
        Panel(message) => run(&format!("{shell} msg {message}")),
        Own(words) => run(&format!("{shell} {words}")),
        Run(command) => run(command),
        Call(call) => format!("hl.dsp.{call}"),
        Number(call, n) => format!("hl.dsp.{}", call.replace('%', &n.to_string())),
        Lock => run(lock),
        Page(name) => run(&page(name)),
    };
    // Meta by itself: when it is let go, and nothing else was pressed with it
    let one = |key: &str, release: bool| format!("add({key:?}, {call}, {{ description = {:?}, repeating = {}, release = {release} }})", format!("{MARK}{}", s.title), s.repeats);
    if key == "SUPER" { ["SUPER + SUPER_L", "SUPER + SUPER_R"].map(|k| one(k, true)).join("; ") } else { one(key, false) }
}

/// Whether there is another keyboard layout to go to. Without one these keys stay with the apps, where Control+Space completes words.
fn several_layouts() -> bool {
    let own = settings::text("keyboard.layouts");
    let all = if own.is_empty() { crate::options::current("input:kb_layout").and_then(|v| v.as_str().map(String::from)).unwrap_or_default() } else { own };
    all.split(',').filter(|l| !l.trim().is_empty()).count() > 1
}

/// Binds them, or takes them away. `fresh`: Hyprland has read its configuration again, and nothing of ours is left.
pub fn apply(fresh: bool, shell: &str, lock: &str, page: impl Fn(&str) -> String) {
    static LAST: Mutex<Option<String>> = Mutex::new(None);
    let mut last = LAST.lock().unwrap();
    // Without the plugin a key would do two things
    let on = settings::on("keys.on") && ready();
    let several = on && several_layouts();
    let before = settings::on("keys.previous") && before_file().is_some();
    let mut now = if on { format!("{}\n{}\n{lock}\n{several}", settings::text("keys.set"), settings::text("keys.off")) } else { String::new() };
    if before {
        now += &format!("\nbefore\n{}", settings::text("keys.previous.set"));
    }
    if !fresh && last.as_ref() == Some(&now) {
        return again(); // the plugin may be a new one, which knows nothing of the last
    }
    let say = |code: &str| match hypr::request(&format!("eval {code}")) {
        Some(a) if a.trim() == "ok" => {}
        a => eprintln!("liquidnix-shell: shortcuts: {}", a.as_deref().unwrap_or("no answer").trim()),
    };
    say("for _, b in ipairs(LIQUIDNIX_KEYS or {}) do pcall(function() b:remove() end) end; LIQUIDNIX_KEYS = {}");
    if settings::session() {
        take_before(before, say);
    }
    if on {
        let add = "local function add(key, call, options) local ok, b = pcall(hl.bind, key, call, options); if ok then table.insert(LIQUIDNIX_KEYS, b) else error(key .. ' ' .. tostring(b)) end end; ";
        let mut lines: Vec<String> = all().filter(|s| (several || !s.id.starts_with("input-")) && !off(s.id)).filter_map(|s| Some(key(s.id)).filter(|k| !k.is_empty()).map(|k| lua(s, &k, shell, lock, &page))).collect();
        // The mouse: a Mac has nothing like it, and Meta and a click belong to the apps
        lines.extend([("272", "drag"), ("273", "resize")].map(|(b, does)| format!("add(\"CTRL + ALT + mouse:{b}\", hl.dsp.window.{does}(), {{ description = \"{MARK}Mouse\", mouse = true }})")));
        for some in lines.chunks(12) {
            say(&(add.to_string() + &some.join("; ")));
        }
    }
    again();
    *last = Some(now);
}
/// Tells the plugin which keys are ours and the apps' now. Also when another keyboard or layout makes others the same.
pub fn again() {
    let what = if settings::on("keys.apps") { "apps" } else if settings::on("keys.on") { "take" } else { "give" };
    hypr::request(&format!("liquidnix shortcuts {what}"));
}
/// Whether the plugin that runs can do its part.
pub fn ready() -> bool {
    hypr::request("liquidnix shortcuts").as_deref() == Some("ok")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_different_and_readable() {
        for (i, s) in all().enumerate() {
            assert!(!all().take(i).any(|o| o.id == s.id || !s.key.is_empty() && o.key == s.key), "{} twice", s.id);
            assert!(s.key.is_empty() || s.key == "SUPER" || !refused(s.key), "{}", s.id);
            // Always in the order in which a new one is written
            let part = |p| s.key.split(" + ").any(|k| k == p);
            let last = s.key.split(" + ").last().filter(|l| !MODIFIERS.iter().any(|m| m.0 == *l)).unwrap_or_default();
            assert_eq!(write(part("CTRL"), part("ALT"), part("SHIFT"), part("SUPER"), last), s.key);
        }
    }
    #[test]
    fn meta_not_command() {
        assert_eq!(words("CTRL + ALT + SHIFT + SUPER + code:12"), "Control+Option+Shift+Meta+3");
        assert_eq!((words("SUPER"), words("SUPER + SPACE"), words("")), ("Meta".into(), "Meta+Space".into(), String::new()));
    }
    #[test]
    fn those_from_before() {
        let (problem, all) = listed("\nSUPER + Q\ton\t[Windows] close\nSUPER + 3\toff\tgo\nSUPER + Q\ton\tand tell\nnonsense\n");
        assert_eq!((problem.as_str(), all.len()), ("", 2));
        assert_eq!(all[0], Before { id: "SUPER + Q".into(), on: true, text: "[Windows] close, and tell".into() });
        assert!(same("CTRL + code:12", "CTRL + 3") && same("SUPER + Tab", "SUPER + TAB") && same("SUPER + code:49", "SUPER + GRAVE") && !same("", "") && !same("SUPER + Q", "SUPER + W"));
        assert_eq!((words("SUPER + SHIFT + SLASH"), words("SUPER + mouse:272"), words("SUPER + F4"), words("XF86AudioMute")), ("Meta+Shift+Slash".into(), "Meta+Click".into(), "Meta+F4".into(), "AudioMute".into()));
    }
    #[test]
    fn plain_letters_are_refused() {
        assert!(refused("Q") && refused("SHIFT + Q") && refused("Return"));
        assert!(!refused("F5") && !refused("XF86Tools") && !refused("SUPER + Q") && !refused("SHIFT + F5") && refused("Forward"));
    }
    #[test]
    fn for_hyprland() {
        let s = all().find(|s| s.id == "space-3").unwrap();
        assert_eq!(lua(s, "CTRL + code:12", "x", "", |_| String::new()), r#"add("CTRL + code:12", hl.dsp.focus({ workspace = 3 }), { description = "LiquidNix: Switch to Desktop 3", repeating = false, release = false })"#);
    }
}
