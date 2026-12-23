//! A floating window to one half of the display, as the Mac's Window menu and Fn+Control+arrows do it, and back to the size it had.
//! The rule is WindowManager's (0x1000cb5be): TiledWindowSpacing, 8 if nothing else is set (its library, 0x25bae and 0x2983b), is free where the window meets the edge
//! of the display, and half of it where it meets another half: rounded down on its right and at its bottom, up on its left and at its top.
use crate::{hypr, options, settings};
use serde_json::Value;
use std::{collections::HashMap, sync::Mutex};

type Frame = [i64; 4];
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Half { Left, Right, Up, Down }

/// `area` is what the menu bar and the Dock leave.
pub fn frame(half: Half, [x, y, w, h]: Frame, space: i64) -> Frame {
    let (before, after) = ((space + 1) / 2, space / 2);
    // Where an odd width goes was not read: the second half gets it
    let ([x, y, w, h], [left, top, right, bottom]) = match half {
        Half::Left => ([x, y, w / 2, h], [space, space, after, space]),
        Half::Right => ([x + w / 2, y, w - w / 2, h], [before, space, space, space]),
        Half::Up => ([x, y, w, h / 2], [space, space, space, after]),
        Half::Down => ([x, y + h / 2, w, h - h / 2], [space, before, space, space]),
    };
    [x + left, y + top, w - left - right, h - top - bottom]
}

/// Where each window was put, and where it had been before.
static BEFORE: Mutex<Option<HashMap<String, (Frame, Frame)>>> = Mutex::new(None);

fn four(at: &Value, size: &Value) -> Option<Frame> {
    Some([at[0].as_i64()?, at[1].as_i64()?, size[0].as_i64()?, size[1].as_i64()?])
}
fn put(address: &str, [x, y, w, h]: Frame) {
    // Hyprland changes the size around the middle, where a half pixel makes it one too large. The second time the middle is right
    for _ in 0..2 {
        hypr::dispatch(&format!("window.resize({{ x = {w}, y = {h}, window = \"address:{address}\" }})"));
        hypr::dispatch(&format!("window.move({{ x = {x}, y = {y}, window = \"address:{address}\" }})"));
    }
}
/// What is left of the display with this number, in points of the whole desktop.
fn area(monitor: &Value) -> Option<Frame> {
    let all = hypr::json("monitors");
    let m = all.as_array()?.iter().find(|m| m["id"] == *monitor)?;
    let (n, scale) = (|v: &Value| v.as_f64().unwrap_or(0.), m["scale"].as_f64()?.max(0.1));
    let (w, h) = if n(&m["transform"]) as i64 % 2 == 1 { (n(&m["height"]), n(&m["width"])) } else { (n(&m["width"]), n(&m["height"])) };
    let r = &m["reserved"];
    let (left, top, right, bottom) = (n(&r[0]), n(&r[1]), n(&r[2]), n(&r[3]));
    Some([n(&m["x"]) + left, n(&m["y"]) + top, w / scale - left - right, h / scale - top - bottom].map(|v| v.round() as i64))
}
fn space() -> i64 {
    if !settings::get("window.margins").is_null() && !settings::on("window.margins") {
        return 0;
    }
    let gaps = options::current("general:gaps_out").unwrap_or_default();
    gaps.as_i64().or_else(|| gaps.as_str()?.split_whitespace().next()?.parse().ok()).unwrap_or(8)
}

/// The window in front: a floating one to that half, any other one place further in that direction.
pub fn go(half: Half) {
    let w = hypr::json("activewindow");
    let Some(address) = w["address"].as_str() else { return };
    if w["floating"] != true {
        let to = match half { Half::Left => "left", Half::Right => "right", Half::Up => "up", Half::Down => "down" };
        return hypr::dispatch(&format!("window.move({{ direction = \"{to}\" }})"));
    }
    if w["fullscreen"].as_i64().unwrap_or(0) != 0 {
        return;
    }
    let (Some(now), Some(area)) = (four(&w["at"], &w["size"]), area(&w["monitor"])) else { return };
    let to = frame(half, area, space());
    let mut all = BEFORE.lock().unwrap();
    let all = all.get_or_insert_default();
    let before = all.get(address).filter(|b| b.0 == now).map_or(now, |b| b.1);
    all.insert(address.into(), (to, before));
    put(address, to);
}
/// "Return to Previous Size", as long as nobody has moved it since.
pub fn back() {
    let w = hypr::json("activewindow");
    if w["fullscreen"] == 1 {
        return hypr::dispatch("window.fullscreen({ mode = \"maximized\" })");
    }
    let (Some(address), Some(now)) = (w["address"].as_str(), four(&w["at"], &w["size"])) else { return };
    let was = BEFORE.lock().unwrap().as_mut().and_then(|all| all.remove(address)).filter(|b| b.0 == now);
    if let Some((_, before)) = was {
        put(address, before);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_at_the_edges_and_between() {
        let area = [0, 30, 1920, 960];
        let (l, r) = (frame(Half::Left, area, 8), frame(Half::Right, area, 8));
        assert_eq!((l, r), ([8, 38, 948, 944], [964, 38, 948, 944]));
        assert_eq!((r[0] - l[0] - l[2], 1920 - r[0] - r[2]), (8, 8));
        assert_eq!((frame(Half::Up, area, 8), frame(Half::Down, area, 8)), ([8, 38, 1904, 468], [8, 514, 1904, 468]));
    }
    #[test]
    fn odd_ones_add_up() {
        let (l, r) = (frame(Half::Left, [0, 0, 1001, 700], 7), frame(Half::Right, [0, 0, 1001, 700], 7));
        assert_eq!((r[0] - l[0] - l[2], 1001 - r[0] - r[2]), (7, 7));
        assert_eq!(frame(Half::Down, [0, 0, 1000, 700], 0), [0, 350, 1000, 350]);
    }
}
