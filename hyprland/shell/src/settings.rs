//! What can be changed, in one file: ~/.config/liquidnix/settings.json. LiquidNix Settings and `liquidnix-shell set` write it; the Dock and the panels read it
//! again when it changes. A value that is missing or makes no sense is the default, and only changed values are in the file.
use crate::apps;
use serde_json::{Map, Value, json};
use std::{fs, path::PathBuf, sync::{LazyLock, RwLock}};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Switch(bool),
    /// default, smallest, largest
    Number(f64, f64, f64),
    /// The first one is the default.
    Choice(&'static [&'static str]),
    Text(&'static str),
    /// Options of Hyprland or our plugin with one value. Nothing is set until someone changes it: what the configuration says stays (options.rs).
    Hypr(&'static str),
}
use Kind::*;

/// Every setting. The numbers' ranges are macOS's where it has the same one.
pub const ALL: &[(&str, Kind)] = &[
    ("look.dark", Hypr("plugin:liquidnix:dark")),               // AppleInterfaceStyle
    ("look.accent", Choice(&["blue", "purple", "pink", "red", "orange", "yellow", "green", "graphite"])), // AppleAccentColor
    ("look.glass", Hypr("plugin:liquidnix:glass")),             // off: Reduce transparency
    ("window.genie", Hypr("plugin:liquidnix:genie")),           // mineffect: genie or scale
    ("window.double_click", Hypr("plugin:liquidnix:double_click")), // AppleActionOnDoubleClick: zoom, minimize, none
    ("window.titlebars", Hypr("plugin:liquidnix:titlebars")),
    ("window.margins", Hypr("general:gaps_in general:gaps_out")), // Tiled windows have margins
    ("windows.float", Switch(false)),                         // new windows float, as on a Mac; only in our own session (../session/windows.lua)
    ("session.reopen", Switch(true)),                         // TALLogoutSavesState: what "Reopen windows when logging in" was the last time
    ("mouse.speed", Hypr("input:sensitivity")),               // -1 to 1
    ("mouse.natural", Hypr("input:natural_scroll")),          // com.apple.swipescrolldirection
    ("mouse.scroll", Hypr("input:scroll_factor")),
    ("mouse.left_handed", Hypr("input:left_handed")),         // the primary button is the right one
    ("mouse.focus", Hypr("input:follow_mouse")),              // the window below the mouse gets the keyboard, without a click
    ("trackpad.tap", Hypr("input:touchpad:tap_to_click")),
    ("trackpad.natural", Hypr("input:touchpad:natural_scroll")),
    ("trackpad.scroll", Hypr("input:touchpad:scroll_factor")),
    ("trackpad.two_fingers", Hypr("input:touchpad:clickfinger_behavior")), // the secondary click
    ("keyboard.rate", Hypr("input:repeat_rate")),             // KeyRepeat, here in keys per second
    ("keyboard.layouts", Hypr("input:kb_layout")),            // AppleEnabledInputSources
    ("keyboard.variants", Hypr("input:kb_variant")),
    ("keyboard.switch", Hypr("input:kb_options")),            // the keys for the next one
    ("keyboard.delay", Hypr("input:repeat_delay")),           // InitialKeyRepeat, in ms
    ("clock.weekday", Switch(true)),                          // ShowDayOfWeek
    ("clock.date", Switch(true)),                             // ShowDate
    ("clock.ampm", Switch(true)),                             // ShowAMPM
    ("clock.seconds", Switch(false)),                         // ShowSeconds
    ("clock.24h", Switch(false)),                             // AppleICUForce24HourTime
    ("icons.glass", Switch(false)),           // flat icons get macOS's tile (glass_icon.rs); the rest of the text: the names of icons that stay as they are
    ("icons.original", Text("")),
    ("dock.size", Number(64., 16., 128.)),       // tilesize
    ("dock.magnification", Switch(true)),
    ("dock.magnified", Number(96., 16., 128.)),  // largesize
    ("dock.position", Choice(&["bottom", "left", "right"])), // orientation
    ("dock.monitors", Text("")),                 // names; "all"; nothing: the one with the mouse when the Dock starts
    ("dock.hide", Switch(false)),                // autohide
    ("dock.dots", Switch(true)),                 // show-process-indicators
    ("dock.bounce", Switch(true)),               // launchanim
    ("bar.size", Number(0., 0., 24.)), // 0: HyDE's WAYBAR_SCALE, or the Mac's 13
    ("bar.battery-percent", Switch(false)), // the number beside the battery, in our own menu bar
    ("displays.list", Switch(false)),  // sizes in pixels and percent instead of five pictures
    ("updates.check", Switch(true)), // read by `liquidnix check --session`
    ("night.on", Switch(false)),
    ("night.warmth", Number(0.5, 0., 1.)), // BlueLightReductionCCTStrength
    ("night.schedule", Choice(&["off", "custom"])),
    ("night.since", Text("")), // minutes, written by the shell: "until tomorrow" ends with the next morning
    ("night.from", Text("22:00")),
    ("night.to", Text("07:00")),
    ("bar.own", Switch(false)),        // our own menu bar (menubar.rs) instead of Waybar; always in our own session
    ("bar.menus", Switch(true)),       // the logo and the app's menus, always first on the left
    ("bar.app-menus", Switch(true)),   // the app's own menus in our own bar, if it hands them out
    ("wallpaper.picture", Text("")),             // nothing: the Mac's own, or one drawn by us (wallpaper.rs)
    ("wallpaper.monitors", Text("")),            // those with another one, a line for each: NAME=FILE
    ("wallpaper.added", Text("")),               // files that were chosen, a line for each
    ("wallpaper.fit", Choice(&["fill", "fit", "stretch", "center"])),
    // Minutes until the screen goes off and the computer sleeps, 0: never. The Mac's times, but on mains ours never sleeps by itself
    ("energy.screen_battery", Number(2., 0., 180.)),
    ("energy.screen_mains", Number(10., 0., 180.)),
    ("energy.sleep_battery", Number(3., 0., 180.)),
    ("energy.sleep_mains", Number(0., 0., 180.)),
    ("lock.after", Number(0., -1., 28800.)), // askForPasswordDelay: seconds after the screen went off, -1: never
    ("lock.clock", Switch(true)),            // UsesLargeDateTime
    ("lock.message", Text("")),              // LoginwindowText
    ("lock.user", Switch(true)),             // Show user name and photo
    ("focus.on", Switch(false)),             // Do Not Disturb
    ("notifications.apps", Text("")),        // names of those that have sent one, a line for each, written by the panels
    ("notifications.off", Text("")),         // those that may not
    ("notifications.center", Text("")),      // those that go to Notification Center only
    ("notifications.stay", Text("")),        // those that stay until they are closed
    ("sound.effects", Switch(true)),         // screenshots, the Trash and the like
    ("sound.alert", Choice(&["Tink", "Blow", "Pop", "Glass", "Funk", "Hero", "Frog", "Basso", "Bottle", "Purr", "Morse", "Ping", "Sosumi", "Submarine", "None"])),
    ("sound.feedback", Switch(false)),       // a sound for every step of the volume, as on the Mac off at first
    ("spotlight.files", Switch(true)),
    ("spotlight.actions", Switch(true)),
    ("spotlight.web", Switch(true)),
    ("spotlight.clipboard", Switch(true)),
    ("lock.screen", Choice(&["system", "macos"])), // system: hyprlock, or what HyDE uses
    ("keys.on", Switch(false)),        // the shortcuts of shortcuts.rs
    ("keys.apps", Switch(false)),      // Meta+C in an app is Control+C
    ("keys.set", Text("")),            // those that were changed, a line for each: id=KEY
    ("keys.off", Text("")),            // the ids of those that are off, a line for each; they keep their keys
    ("keys.previous", Switch(false)),  // our own session: also those of the person's own Hyprland configuration
    ("keys.previous.set", Text("")),   // what was changed there, a line for each: KEY=on or KEY=off
    // Ids of apps with an icon in the tray, a line for each. New ones come at the end by themselves
    ("tray.order", Text("")),
    ("tray.hidden", Text("")),
    // Names from ITEMS
    ("bar.left", Text("workspaces")),
    ("bar.center", Text("cpu memory cpu-temperature gpu-temperature")),
    ("bar.right", Text("updates clipboard hyde privacy tray battery volume awake network search control-center clock")),
];

/// What can be in the native bar: name in the settings, name on the screen, Waybar's module.
pub const ITEMS: [(&str, &str, &str); 24] = [
    ("workspaces", "Desktops", "hyprland/workspaces"),
    ("window", "Window Title", "hyprland/window"),
    ("cpu", "CPU Load", "cpu"),
    ("memory", "Memory", "memory"),
    ("cpu-temperature", "CPU Temperature", "custom/cpuinfo"),
    ("gpu-temperature", "GPU Temperature", "custom/gpuinfo"),
    ("updates", "Updates", "custom/updates"),
    ("clipboard", "Clipboard History", "custom/cliphist"),
    ("hyde", "HyDE", "custom/hyde-menu"),
    ("wallpaper", "Wallpaper", "custom/wallchange"),
    ("theme", "Theme", "custom/theme"),
    ("bars", "Bar Layouts", "custom/wbar"),
    ("keys", "Keyboard Shortcuts", "custom/keybindhint"),
    ("awake", "Keep Awake", "idle_inhibitor"),
    ("privacy", "Screen and Microphone in Use", "privacy"),
    ("tray", "Apps in the Tray", "tray"),
    ("battery", "Battery", "battery"),
    ("brightness", "Brightness", "backlight"),
    ("mic", "Microphone", "pulseaudio#microphone"),
    ("volume", "Sound", "pulseaudio"),
    ("network", "Wi-Fi", "network"),
    ("search", "Spotlight", "custom/search"),
    ("control-center", "Control Center", "custom/control-center"),
    ("clock", "Clock", "custom/clock"),
];

/// What only HyDE's scripts can do. Our own session has them neither in the bar nor in Settings.
const HYDE: [&str; 4] = ["hyde", "wallpaper", "theme", "bars"];
/// Our own bar reads these itself, but Waybar asks HyDE for them.
const HYDE_IN_WAYBAR: [&str; 3] = ["cpu-temperature", "gpu-temperature", "updates"];
pub fn items() -> impl Iterator<Item = &'static (&'static str, &'static str, &'static str)> {
    let (session, own) = (session(), on("bar.own"));
    ITEMS.iter().filter(move |i| !(session && (HYDE.contains(&i.0) || !own && HYDE_IN_WAYBAR.contains(&i.0))))
}

static NOW: LazyLock<RwLock<Map<String, Value>>> = LazyLock::new(|| RwLock::new(read()));

pub fn file() -> PathBuf {
    apps::config_dir().join("liquidnix/settings.json")
}
fn read() -> Map<String, Value> {
    let text = fs::read_to_string(file()).unwrap_or_default();
    match serde_json::from_str(&text) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}
/// Whether something is different now.
pub fn reload() -> bool {
    let new = read();
    let mut now = NOW.write().unwrap();
    let changed = *now != new;
    *now = new;
    changed
}

static FORCED: RwLock<Vec<(&'static str, Value)>> = RwLock::new(vec![]);
/// For this process only, from its command line: goes before the file.
pub fn force(key: &'static str, value: Value) {
    FORCED.write().unwrap().push((key, value));
}

pub fn kind(key: &str) -> Option<Kind> {
    ALL.iter().find(|s| s.0 == key).map(|s| s.1)
}
fn valid(kind: Kind, v: &Value) -> bool {
    match kind {
        Switch(_) => v.is_boolean(),
        Number(_, low, high) => v.as_f64().is_some_and(|v| (low..=high).contains(&v)),
        Choice(of) => v.as_str().is_some_and(|v| of.contains(&v)),
        Text(_) => v.is_string(),
        Hypr(_) => v.is_null() || v.is_boolean() || v.is_number() || v.is_string(),
    }
}
/// Another desktop keeps its own keys and lock screen until somebody asks for ours. In our own session (../session) there are no others.
pub fn session() -> bool {
    std::env::var_os("LIQUIDNIX_SESSION").is_some()
}
pub fn default(key: &str) -> Value {
    if session() {
        match key {
            "keys.on" => return json!(true),
            "lock.screen" => return json!("macos"),
            "bar.right" => return json!("clipboard privacy tray battery volume awake network search control-center clock"), // without what needs HyDE
            "bar.center" => return json!("cpu memory"),
            _ => {}
        }
    }
    let Some(kind) = kind(key) else { return Value::Null };
    match kind {
        Switch(v) => json!(v),
        Number(v, ..) => json!(v),
        Choice(of) => json!(of[0]),
        Text(v) => json!(v),
        Hypr(_) => Value::Null,
    }
}
pub fn get(key: &str) -> Value {
    let Some(kind) = kind(key) else { panic!("no setting {key}") };
    if let Some((_, v)) = FORCED.read().unwrap().iter().find(|f| f.0 == key) {
        return v.clone();
    }
    if key == "bar.own" && session() {
        return json!(true); // there is no Waybar in it
    }
    NOW.read().unwrap().get(key).filter(|v| valid(kind, v)).cloned().unwrap_or_else(|| default(key))
}
pub fn on(key: &str) -> bool {
    get(key).as_bool().unwrap_or_default()
}
pub fn number(key: &str) -> f64 {
    get(key).as_f64().unwrap_or_default()
}
/// Whether a text of lines has this one.
pub fn listed(key: &str, line: &str) -> bool {
    text(key).lines().any(|l| l == line)
}
pub fn text(key: &str) -> String {
    get(key).as_str().unwrap_or_default().into()
}

/// Keeps what other programs wrote meanwhile. The default isn't written.
pub fn set(key: &str, value: Value) -> Result<(), String> {
    let kind = kind(key).ok_or_else(|| format!("there is no setting {key}"))?;
    if !valid(kind, &value) {
        return Err(match kind {
            Switch(_) => format!("{key} is true or false"),
            Number(_, low, high) => format!("{key} is a number from {low} to {high}"),
            Choice(of) => format!("{key} is one of: {}", of.join(", ")),
            Text(_) => format!("{key} is a text"),
            Hypr(_) => format!("{key} is a number, true, false or a word"),
        });
    }
    let path = file();
    let mut all = read();
    if value == default(key) { all.remove(key) } else { all.insert(key.into(), value) };
    let write = || -> std::io::Result<()> {
        fs::create_dir_all(path.parent().unwrap())?;
        let new = path.with_extension("new");
        fs::write(&new, serde_json::to_string_pretty(&all)? + "\n")?;
        fs::rename(new, &path)
    };
    write().map_err(|e| format!("{}: {e}", path.display()))?;
    reload();
    Ok(())
}

/// Calls `changed` whenever something is different in the file, also if this process has written it.
pub fn watch(changed: impl Fn() + Send + 'static) {
    std::thread::spawn(move || {
        let time = || fs::metadata(file()).and_then(|m| m.modified()).ok();
        let mut last = time();
        let mut seen = read();
        loop {
            std::thread::sleep(std::time::Duration::from_millis(250));
            let now = time();
            if now != last {
                last = now;
                reload();
                let new = NOW.read().unwrap().clone();
                if new != seen {
                    seen = new;
                    changed();
                }
            }
        }
    });
}

/// From a command line: 64, true, left.
pub fn parse(key: &str, text: &str) -> Value {
    match kind(key) {
        Some(Switch(_)) => match text { "true" | "on" | "yes" => json!(true), "false" | "off" | "no" => json!(false), _ => json!(text) },
        Some(Hypr(_)) if text == "default" => Value::Null,
        Some(Hypr(_)) => serde_json::from_str(text).unwrap_or(json!(text)),
        Some(Number(..)) => text.parse::<f64>().map_or(json!(text), |v| json!(v)),
        _ => json!(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_valid_and_keys_unique() {
        for (i, (key, kind)) in ALL.iter().enumerate() {
            assert!(valid(*kind, &default(key)), "{key}");
            assert!(!key.starts_with("bar.") || !default(key).is_string() || default(key).as_str().unwrap().split(' ').all(|n| items().any(|i| i.0 == n)), "{key}");
            assert!(!ALL[..i].iter().any(|s| s.0 == *key), "{key} twice");
        }
        assert!(!valid(Number(1., 0., 2.), &json!(3)) && !valid(Choice(&["a"]), &json!("b")) && !valid(Switch(true), &json!("on")));
    }
}
