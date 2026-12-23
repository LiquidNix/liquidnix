//! Hyprland's own socket: windows with their workspaces, the plugin's settings and dispatchers.
use crate::draw::Look;
use serde_json::Value;
use std::{env, io::{BufRead, BufReader, Read, Write}, os::unix::net::UnixStream, time::Duration};

pub fn request(command: &str) -> Option<String> {
    let path = format!("{}/hypr/{}/.socket.sock", env::var("XDG_RUNTIME_DIR").ok()?, env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?);
    let mut socket = UnixStream::connect(path).ok()?;
    socket.set_read_timeout(Some(Duration::from_millis(500))).ok()?;
    socket.write_all(command.as_bytes()).ok()?;
    let mut answer = String::new();
    socket.read_to_string(&mut answer).ok()?;
    Some(answer)
}

pub fn json(what: &str) -> Value {
    request(&format!("j/{what}")).and_then(|a| serde_json::from_str(&a).ok()).unwrap_or(Value::Null)
}

/// Runs a dispatcher such as `window.close()`, without the `hl.dsp.` in front.
pub fn dispatch(call: &str) {
    match request(&format!("dispatch hl.dsp.{call}")) {
        Some(a) if a.trim() == "ok" => {}
        answer => eprintln!("liquidnix-shell: {call}: {}", answer.as_deref().unwrap_or("no answer").trim()),
    }
}

pub fn eval(lua: &str) {
    request(&format!("eval {lua}"));
}

/// Gives a key such as "SUPER + A" to a command for as long as this Hyprland keeps its settings, in the place of what it had. A key that belongs
/// to a submap at the moment is left alone: a program that passes the keyboard on, for example to a virtual machine, uses one.
pub fn hold_key(key: &str, command: &str) {
    const NAME: &str = "LiquidNix look: all apps";
    let (mods, last) = key.rsplit_once('+').map_or(("", key.trim()), |(m, k)| (m, k.trim()));
    let mask: u64 = mods.split('+').map(|m| match m.trim().to_uppercase().as_str() { "SUPER" => 64, "SHIFT" => 1, "CTRL" => 4, "ALT" => 8, _ => 0 }).sum();
    let binds = json("binds");
    let same = |b: &&Value| b["modmask"] == mask && b["key"].as_str().is_some_and(|k| k.eq_ignore_ascii_case(last));
    if binds.as_array().into_iter().flatten().filter(same).any(|b| b["submap"] != "" || b["description"] == NAME) {
        return;
    }
    // {:?} quotes as Lua does, for names of keys and files
    let answer = request(&format!("eval pcall(hl.unbind, {key:?}); hl.bind({key:?}, hl.dsp.exec_cmd({command:?}), {{ description = {NAME:?} }})"));
    if answer.as_deref().map(str::trim) != Some("ok") {
        eprintln!("liquidnix-shell: can't take {key}: {}", answer.unwrap_or_default().trim());
    }
}

pub struct Monitor {
    pub name: String,
    pub look: Look,
    pub reserved_top: f64,
    pub reserved_bottom: f64,
    pub reserved_left: f64,
    pub reserved_right: f64,
}

/// The monitor with this name, or the one with the mouse.
pub fn monitor(name: Option<&str>) -> Monitor {
    let option = request("getoption plugin:liquidnix:dark").unwrap_or_default();
    let dark = !option.contains("bool: false") && !option.contains("int: 0");
    let loaded = option.contains("bool:") || option.contains("int:");
    let cursor = json("cursorpos");
    let (cx, cy) = (cursor["x"].as_f64().unwrap_or(0.), cursor["y"].as_f64().unwrap_or(0.));
    let monitors = json("monitors");
    let list = monitors.as_array().map_or(&[][..], |v| v);
    let number = |m: &Value, k: &str| m[k].as_f64().unwrap_or(0.);
    let inside = |m: &&Value| {
        let (x, y, s) = (number(m, "x"), number(m, "y"), number(m, "scale").max(0.1));
        crate::draw::rect(x, y, number(m, "width") / s, number(m, "height") / s).has((cx, cy))
    };
    let found = match name {
        Some(n) => list.iter().find(|m| m["name"] == n),
        None => list.iter().find(inside).or(list.iter().find(|m| m["focused"] == true)),
    };
    let Some(m) = found else { return Monitor { name: name.unwrap_or_default().into(), look: Look { dark, plain: true, scale: 1. }, reserved_top: 0., reserved_bottom: 0., reserved_left: 0., reserved_right: 0. } };
    let glass = request("getoption plugin:liquidnix:glass").unwrap_or_default();
    let plain = !loaded || glass.contains("bool: false") || number(m, "transform") != 0.;
    Monitor {
        name: m["name"].as_str().unwrap_or_default().into(),
        look: Look { dark, plain, scale: number(m, "scale").max(0.1) },
        reserved_top: m["reserved"][1].as_f64().unwrap_or(0.),
        reserved_bottom: m["reserved"][3].as_f64().unwrap_or(0.),
        reserved_left: m["reserved"][0].as_f64().unwrap_or(0.),
        reserved_right: m["reserved"][2].as_f64().unwrap_or(0.),
    }
}

/// The most pixels a point that a display has.
pub fn scale() -> f64 {
    json("monitors").as_array().into_iter().flatten().filter_map(|m| m["scale"].as_f64()).fold(1., f64::max)
}

/// The mouse, from the monitor's upper left corner.
pub fn mouse_on(name: &str) -> (f64, f64) {
    let (cursor, monitors) = (json("cursorpos"), json("monitors"));
    let number = |v: &Value| v.as_f64().unwrap_or(0.);
    let m = monitors.as_array().into_iter().flatten().find(|m| m["name"] == name).cloned().unwrap_or_default();
    (number(&cursor["x"]) - number(&m["x"]), number(&cursor["y"]) - number(&m["y"]))
}

/// What the dispatchers call a workspace of the user: its number, or "name:" and its name, since one with a name has no number.
pub fn workspace(w: &Value) -> Option<String> {
    match w["id"].as_i64() {
        Some(id) if id > 0 => Some(id.to_string()),
        _ if w["type"] == "special" => None,
        _ => w["name"].as_str().filter(|n| !n.starts_with("special")).map(|n| format!("name:{n}")),
    }
}

/// Hidden windows wait in this special workspace.
pub const HIDDEN: &str = "special:liquidnix-hidden";
/// Minimised ones in the plugin's (../plugin/Minimize.cpp).
const MINIMIZED: &str = "special:liquidnix-minimized";

pub struct Client {
    pub address: String,
    pub class: String,
    pub pid: u32,
    pub title: String,
    pub hidden: bool,
    pub minimized: bool,
}

pub fn clients() -> Vec<Client> {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let list = json("clients");
    let mapped = list.as_array().map_or(&[][..], |v| v).iter().filter(|c| c["mapped"] == true);
    mapped.map(|c| Client { address: text(&c["address"]), class: text(&c["class"]), pid: c["pid"].as_i64().and_then(|p| p.try_into().ok()).unwrap_or(0), title: text(&c["title"]), hidden: c["workspace"]["name"] == HIDDEN, minimized: c["workspace"]["name"] == MINIMIZED }).collect()
}

pub fn hide(c: &Client) {
    dispatch(&format!("window.move({{ workspace = \"{HIDDEN}\", follow = false, window = \"address:{}\" }})", c.address));
}

pub fn unhide(c: &Client) {
    let to = workspace(&json("activeworkspace")).unwrap_or("1".into());
    dispatch(&format!("window.move({{ workspace = {to:?}, follow = false, window = \"address:{}\" }})", c.address));
}

/// The plugin does this with its animation.
pub fn restore_address(address: &str) {
    request(&format!("liquidnix restore address:{address}"));
}

pub fn restore(c: &Client) {
    let answer = request(&format!("liquidnix restore address:{}", c.address));
    if answer.as_deref() != Some("ok") {
        unhide(c); // without the plugin
        focus(c);
    }
}

/// Number, address, monitor and size of the minimised windows, oldest first.
pub fn minimized() -> Vec<(i32, String, String, (f64, f64))> {
    let answer = request("liquidnix minimized").unwrap_or_default();
    let line = |l: &str| {
        let mut words = l.split(' ').map(String::from);
        let (id, address, monitor) = (words.next()?.parse().ok()?, words.next()?, words.next().unwrap_or_default());
        let mut number = || words.next().and_then(|w| w.parse().ok()).unwrap_or(0.);
        Some((id, address, monitor, (number(), number())))
    };
    answer.lines().filter_map(line).collect()
}

/// Lines from Hyprland's event socket, until Hyprland ends.
pub fn events() -> Option<impl Iterator<Item = String>> {
    let path = format!("{}/hypr/{}/.socket2.sock", env::var("XDG_RUNTIME_DIR").ok()?, env::var("HYPRLAND_INSTANCE_SIGNATURE").ok()?);
    let lines = BufReader::new(UnixStream::connect(path).ok()?).split(b'\n');
    Some(lines.map_while(Result::ok).map(|l| String::from_utf8_lossy(&l).into_owned()))
}

/// Everything that is hidden or minimised comes back: when the shell stops, nothing else could show it.
pub fn show_all() {
    clients().iter().filter(|c| c.hidden || c.minimized).for_each(unhide);
}

/// To the front as well: Hyprland itself leaves a floating window behind those that cover it.
pub fn focus(c: &Client) {
    dispatch(&format!("focus({{ window = \"address:{}\" }})", c.address));
    raise(Some(c));
}
/// To the front without the keyboard; without a window the one that has it.
pub fn raise(c: Option<&Client>) {
    let window = c.map_or(String::new(), |c| format!(", window = \"address:{}\"", c.address));
    dispatch(&format!("window.alter_zorder({{ mode = \"top\"{window} }})"));
}

pub fn set_dark(dark: bool) {
    if let Err(e) = crate::settings::set("look.dark", dark.into()) {
        eprintln!("liquidnix-shell: {e}");
    }
    eval(&format!("hl.config({{ plugin = {{ liquidnix = {{ dark = {dark} }} }} }})"));
}
