//! Hyprland's own options among the settings (settings::Kind::Hypr). They are set in the running Hyprland and never written into its configuration, and what
//! was there before is kept, so that a setting that is taken back leaves nothing behind.
use crate::{hypr, settings::{self, Kind}};
use serde_json::{Map, Value, json};
use std::{fs, path::PathBuf, sync::Mutex};

/// What the options were, from this Hyprland's configuration.
fn file() -> Option<PathBuf> {
    let var = |n| std::env::var(n).ok();
    Some(PathBuf::from(var("XDG_RUNTIME_DIR")?).join(format!("liquidnix-options-{}.json", var("HYPRLAND_INSTANCE_SIGNATURE")?)))
}

pub fn current(option: &str) -> Option<Value> {
    let all = hypr::json(&format!("getoption {option}"));
    let value = ["bool", "int", "float", "str", "css"].iter().find_map(|k| all.get(k)).cloned()?;
    Some(if value == "[[EMPTY]]" { json!("") } else { value }) // how Hyprland writes a text of nothing
}

fn lua(v: &Value) -> String {
    match v {
        // Gaps: top, right, bottom, left
        Value::String(s) => match &s.split(' ').map(str::parse::<i64>).collect::<Result<Vec<_>, _>>().unwrap_or_default()[..] {
            [t, r, b, l] => format!("{{ top = {t}, right = {r}, bottom = {b}, left = {l} }}"),
            _ => format!("{s:?}"),
        },
        v => v.to_string(),
    }
}

/// "input:touchpad:natural_scroll", true: { input = { touchpad = { natural_scroll = true } } }
fn table(option: &str, v: &Value) -> String {
    option.rsplit(':').fold(lua(v), |inner, name| format!("{{ {name} = {inner} }}"))
}

fn same(a: &Value, b: &Value) -> bool {
    match (a.as_f64(), b.as_f64()) {
        (Some(a), Some(b)) => (a - b).abs() < 1e-4,
        _ => a == b,
    }
}

/// What an option has to be for the value of a setting; nothing: what it was, which is `config`. Margins that are turned on, but have no size there, get
/// macOS' TiledWindowSpacing: 8, half of it on both sides between two windows.
fn wanted(option: &str, v: Value, config: &Value) -> Option<Value> {
    let none = config.as_i64() == Some(0) || config.as_str().is_some_and(|c| c.split_whitespace().all(|n| n == "0"));
    if let ("input:follow_mouse", Value::Bool(on)) = (option, &v) {
        return Some(json!(if *on { 1 } else { 2 })); // 2: typing stays with the window that was clicked, scrolling goes to the one below the mouse
    }
    match (option.starts_with("general:gaps_"), v) {
        (true, Value::Bool(true)) if none => Some(json!(if option.ends_with("_in") { "4 4 4 4" } else { "8 8 8 8" })),
        (_, Value::Null) | (true, Value::Bool(true)) => None,
        (true, _) => Some(json!("0 0 0 0")),
        (_, v) => Some(v),
    }
}

/// `fresh`: Hyprland has just read its configuration, so what is there now is what was before.
pub fn apply(fresh: bool) {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let Some(file) = file() else { return };
    let mut before: Map<String, Value> = if fresh { Map::new() } else { fs::read_to_string(&file).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default() };
    // Layouts, their variants and keys belong together: one without the others can be a keyboard that doesn't exist
    let mut keyboard = String::new();
    for (key, kind) in settings::ALL {
        let Kind::Hypr(options) = kind else { continue };
        for option in options.split(' ') {
            let Some(now) = current(option) else { continue }; // the plugin isn't there, or another version of Hyprland
            let want = match wanted(option, settings::get(key), before.get(option).unwrap_or(&now)) {
                Some(v) => {
                    before.entry(option).or_insert(now.clone());
                    v
                }
                None => match before.remove(option) {
                    Some(v) => v,
                    None => continue,
                },
            };
            if !same(&want, &now) && let Some(name) = option.strip_prefix("input:kb_") {
                keyboard += &format!("kb_{name} = {}, ", lua(&want));
            } else if !same(&want, &now) {
                hypr::eval(&format!("hl.config({})", table(option, &want)));
            }
        }
    }
    if !keyboard.is_empty() {
        hypr::eval(&format!("hl.config({{ input = {{ {keyboard} }} }})"));
    }
    let accent = json!(settings::text("look.accent"));
    if current("plugin:liquidnix:accent").is_some_and(|now| now != accent) {
        hypr::eval(&format!("hl.config({})", table("plugin:liquidnix:accent", &accent)));
    }
    if settings::session() {
        hypr::eval(&format!("if LIQUIDNIX_FLOAT then LIQUIDNIX_FLOAT:set_enabled({}) end", settings::on("windows.float"))); // ../session/windows.lua
    }
    if let Err(e) = fs::write(&file, Value::Object(before).to_string()) {
        eprintln!("liquidnix-shell: {}: {e}", file.display());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn for_lua() {
        assert_eq!(table("input:touchpad:natural_scroll", &json!(true)), "{ input = { touchpad = { natural_scroll = true } } }");
        assert_eq!(table("general:gaps_in", &json!("5 4 3 2")), "{ general = { gaps_in = { top = 5, right = 4, bottom = 3, left = 2 } } }");
        assert_eq!(lua(&json!("zoom")), "\"zoom\"");
        assert_eq!((wanted("general:gaps_in", json!(true), &json!("0 0 0 0")), wanted("general:gaps_out", json!(true), &json!(0))), (Some(json!("4 4 4 4")), Some(json!("8 8 8 8"))));
        assert_eq!((wanted("input:follow_mouse", json!(true), &json!(2)), wanted("input:follow_mouse", json!(false), &json!(1)), wanted("input:follow_mouse", Value::Null, &json!(1))), (Some(json!(1)), Some(json!(2)), None));
        assert_eq!((wanted("general:gaps_in", json!(true), &json!("5 5 5 5")), wanted("general:gaps_in", json!(false), &json!("5 5 5 5"))), (None, Some(json!("0 0 0 0"))));
    }
}
