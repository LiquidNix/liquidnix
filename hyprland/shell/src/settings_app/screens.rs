//! The Displays page's half that talks to Hyprland: what is connected, which sizes a display can have, where it stands beside the others, and a change that takes itself
//! back. A display that shows nothing can't be used to press "Revert", so a program of its own waits for that and doesn't need this window (see `wait_and_revert`).
use crate::{hypr, settings};
use std::{path::PathBuf, process::Command, time::Duration};

/// DisplaysExt.appex: "wait 15 seconds".
pub const TRIAL: u64 = 15;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Screen {
    pub name: String,
    /// Maker, model and number: with it the settings follow the display to another plug.
    pub about: String,
    pub model: String,
    /// In its own pixels, before it is turned.
    pub size: (i32, i32),
    pub rate: f64,
    pub at: (i32, i32),
    pub scale: f64,
    /// Quarters of a turn.
    pub turn: u8,
    pub modes: Vec<(i32, i32, f64)>,
    /// The name of the one that it shows.
    pub mirrors: Option<String>,
    /// Pixels in an inch, 0 if it doesn't say its size.
    pub dense: f64,
    pub can_hdr: bool,
    pub hdr: bool,
    /// What the user's own configuration may have set, which a change must not lose.
    pub deep: bool,
}

/// None: there is no Hyprland.
pub fn read() -> Option<Vec<Screen>> {
    let all = hypr::json("monitors all");
    let mut list: Vec<Screen> = all.as_array()?.iter().filter(|m| m["disabled"] != true).map(screen).collect();
    // Hyprland answers with the number of the display, and wants its name
    let name = |id: &str| all.as_array()?.iter().find(|m| m["id"].to_string() == id)?["name"].as_str().map(str::to_string);
    for s in &mut list {
        s.mirrors = s.mirrors.take().map(|m| name(&m).unwrap_or(m));
    }
    list.sort_by_key(|s| s.at);
    Some(list)
}
fn screen(m: &serde_json::Value) -> Screen {
    let text = |k: &str| m[k].as_str().unwrap_or_default().to_string();
    let whole = |k: &str| m[k].as_i64().unwrap_or(0) as i32;
    let size = (whole("width"), whole("height"));
    let wide = m["physicalWidth"].as_f64().unwrap_or(0.) / 25.4;
    let largest = m["availableModes"].as_array().into_iter().flatten().filter_map(|m| mode(m.as_str()?)).collect::<Vec<_>>();
    let full = largest.iter().map(|m| m.0).max().unwrap_or(size.0);
    let mut modes = largest;
    modes.sort_by(|a, b| (b.0 * b.1, b.0).cmp(&(a.0 * a.1, a.0)).then(b.2.total_cmp(&a.2)));
    modes.dedup();
    Screen {
        name: text("name"),
        about: text("description"),
        model: text("model"),
        size,
        rate: m["refreshRate"].as_f64().unwrap_or(60.),
        at: (whole("x"), whole("y")),
        scale: m["scale"].as_f64().unwrap_or(1.),
        turn: whole("transform") as u8,
        modes,
        mirrors: m["mirrorOf"].as_str().filter(|n| *n != "none" && !n.is_empty()).map(Into::into),
        dense: if wide > 1. { full as f64 / wide } else { 0. },
        can_hdr: m["hardwareDetails"]["hdr"] == true,
        hdr: m["colorManagementPreset"].as_str().is_some_and(|p| p.starts_with("hdr")),
        deep: m["currentFormat"].as_str().is_some_and(|f| f.contains("2101010")),
    }
}
/// "1920x1080@60.00Hz"
fn mode(text: &str) -> Option<(i32, i32, f64)> {
    let (size, rate) = text.trim_end_matches("Hz").split_once('@')?;
    let (w, h) = size.split_once('x')?;
    Some((w.parse().ok()?, h.parse().ok()?, rate.parse().ok()?))
}

impl Screen {
    /// What fits on it, in points.
    pub fn points(&self) -> (i32, i32) {
        let (w, h) = ((self.size.0 as f64 / self.scale).round() as i32, (self.size.1 as f64 / self.scale).round() as i32);
        if self.turn % 2 == 1 { (h, w) } else { (w, h) }
    }
    pub fn title(&self) -> String {
        if self.name.starts_with("eDP") || self.name.starts_with("LVDS") { "Built-in Display".into() } else if self.model.is_empty() { self.name.clone() } else { self.model.clone() }
    }
    /// The scales that leave whole points, the only ones Hyprland takes: it counts in 120ths.
    pub fn whole(&self) -> Vec<f64> {
        (120..=480).filter(|n| self.size.0 * 120 % n == 0 && self.size.1 * 120 % n == 0).map(|n| n as f64 / 120.).collect()
    }
    /// The one it would have by itself.
    pub fn usual(&self) -> f64 {
        let want = if self.dense >= 192. { 2. } else if self.dense >= 144. { 1.5 } else { 1. };
        nearest(&self.whole(), want)
    }
    /// Up to five, larger text first, as the Mac offers them. At least 800 points are left.
    pub fn scales(&self) -> Vec<f64> {
        let (whole, usual) = (self.whole(), self.usual());
        let mut all: Vec<f64> = [1.5, 1.25, 1., 0.8, 2. / 3.].iter().map(|f| f * usual).filter(|w| *w >= 0.99).map(|w| nearest(&whole, w)).filter(|s| *s == usual || self.size.0 as f64 / s >= 800.).collect();
        all.dedup();
        all
    }
    /// Different sizes in pixels, the largest first.
    pub fn sizes(&self) -> Vec<(i32, i32)> {
        let mut all: Vec<_> = self.modes.iter().map(|m| (m.0, m.1)).collect();
        all.dedup();
        all
    }
    /// Of the size it has now, the quickest first, without those that would be written the same.
    pub fn rates(&self) -> Vec<f64> {
        let mut all: Vec<f64> = self.modes.iter().filter(|m| (m.0, m.1) == self.size).map(|m| m.2).collect();
        all.dedup_by(|a, b| (*a - *b).abs() < 0.02);
        all
    }
    /// With this size, as quick as it goes up to what it has now.
    pub fn sized(&self, size: (i32, i32)) -> Self {
        let rates = || self.modes.iter().filter(|m| (m.0, m.1) == size).map(|m| m.2);
        let rate = rates().filter(|r| *r <= self.rate + 0.5).fold(0., f64::max);
        let mut new = Self { size, rate: if rate > 0. { rate } else { rates().fold(0., f64::max) }, ..self.clone() };
        new.scale = nearest(&new.whole(), self.scale);
        new
    }
    fn output(&self, all: &[Screen]) -> String {
        // Two displays of a kind without a number can only be told apart by their plugs
        if self.about.is_empty() || all.iter().filter(|s| s.about == self.about).count() > 1 { self.name.clone() } else { format!("desc:{}", self.about) }
    }
    /// {:?} quotes as Lua does.
    fn lua(&self, all: &[Screen]) -> String {
        let mut line = format!("hl.monitor({{ output = {:?}, mode = \"{}x{}@{:.2}\", position = \"{}x{}\", scale = {:.6}, transform = {}", self.output(all), self.size.0, self.size.1, self.rate, self.at.0, self.at.1, self.scale, self.turn);
        // An empty one ends a mirroring
        line += &format!(", mirror = {:?}", self.mirrors.as_deref().unwrap_or(""));
        line += &format!(", bitdepth = {}, cm = \"{}\" }})", if self.deep || self.hdr { 10 } else { 8 }, if self.hdr { "hdr" } else { "srgb" });
        line
    }
}
fn nearest(all: &[f64], want: f64) -> f64 {
    all.iter().copied().min_by(|a, b| (a - want).abs().total_cmp(&(b - want).abs())).unwrap_or(1.)
}

/// All displays after one has changed. Those to its right or below move with its edge, so nothing overlaps and no gap opens that the mouse can't cross.
pub fn with(all: &[Screen], new: Screen) -> Vec<Screen> {
    let Some(old) = all.iter().find(|s| s.name == new.name) else { return all.to_vec() };
    let ((ow, oh), (nw, nh)) = (old.points(), new.points());
    let (right, below, x) = (old.at.0 + ow, old.at.1 + oh, old.at.1);
    let mut list: Vec<Screen> = all.iter().map(|s| {
        if s.name == new.name {
            return new.clone();
        }
        let mut s = s.clone();
        if s.at.0 >= right {
            s.at.0 += nw - ow;
        } else if s.at.1 >= below && x <= s.at.1 {
            s.at.1 += nh - oh;
        }
        s
    }).collect();
    // A display that has become shorter may not touch its neighbour any more
    for i in 0..list.len() {
        if list[i].mirrors.is_none() && !alone(&list) && !list.iter().enumerate().any(|(j, o)| j != i && touch(&list[i], o)) && list[i].name != new.name {
            let at = list[i].at;
            list = place(&list, i, at);
        }
    }
    zeroed(list)
}
fn alone(all: &[Screen]) -> bool {
    all.iter().filter(|s| s.mirrors.is_none()).count() < 2
}
/// The left and upper edges are at 0.
fn zeroed(mut all: Vec<Screen>) -> Vec<Screen> {
    let shown = || all.iter().filter(|s| s.mirrors.is_none());
    let (x, y) = (shown().map(|s| s.at.0).min().unwrap_or(0), shown().map(|s| s.at.1).min().unwrap_or(0));
    all.iter_mut().for_each(|s| s.at = (s.at.0 - x, s.at.1 - y));
    all
}
fn overlap(a: &Screen, b: &Screen) -> bool {
    let ((aw, ah), (bw, bh)) = (a.points(), b.points());
    a.mirrors.is_none() && b.mirrors.is_none() && a.at.0 < b.at.0 + bw && b.at.0 < a.at.0 + aw && a.at.1 < b.at.1 + bh && b.at.1 < a.at.1 + ah
}
/// Whether the mouse can go from one to the other.
fn touch(a: &Screen, b: &Screen) -> bool {
    let ((aw, ah), (bw, bh)) = (a.points(), b.points());
    let along = |p: i32, l: i32, q: i32, m: i32| p < q + m && q < p + l;
    b.mirrors.is_none() && !overlap(a, b)
        && ((a.at.0 + aw == b.at.0 || b.at.0 + bw == a.at.0) && along(a.at.1, ah, b.at.1, bh) || (a.at.1 + ah == b.at.1 || b.at.1 + bh == a.at.1) && along(a.at.0, aw, b.at.0, bw))
}
/// After one was let go at this place: at the edge of another that is nearest, and level with it if it nearly was.
pub fn place(all: &[Screen], which: usize, at: (i32, i32)) -> Vec<Screen> {
    let (one, (w, h)) = (&all[which], all[which].points());
    let mut best: Option<(i64, Vec<Screen>)> = None;
    let level = |v: i32, l: i32, from: i32, m: i32| {
        // At least a tenth of the edge has to touch
        let v = v.clamp(from - l + l / 10, from + m - l / 10);
        let near = m / 12;
        if (v - from).abs() < near { from } else if (v + l - from - m).abs() < near { from + m - l } else { v }
    };
    for (_, o) in all.iter().enumerate().filter(|(i, o)| *i != which && o.mirrors.is_none()) {
        let (ow, oh) = o.points();
        let (x, y) = (level(at.0, w, o.at.0, ow), level(at.1, h, o.at.1, oh));
        for p in [(o.at.0 - w, y), (o.at.0 + ow, y), (x, o.at.1 - h), (x, o.at.1 + oh)] {
            let mut list = all.to_vec();
            list[which].at = p;
            let far = (p.0 - at.0) as i64 * (p.0 - at.0) as i64 + (p.1 - at.1) as i64 * (p.1 - at.1) as i64;
            if !list.iter().any(|s| s.name != one.name && overlap(&list[which], s)) && best.as_ref().is_none_or(|b| far < b.0) {
                best = Some((far, list));
            }
        }
    }
    zeroed(best.map_or(all.to_vec(), |b| b.1))
}

// ---- Changes ----

fn note() -> PathBuf {
    PathBuf::from(std::env::var("XDG_RUNTIME_DIR").unwrap_or("/tmp".into())).join(format!("liquidnix-displays-{}", std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()))
}
fn lines(all: &[Screen], only: &[Screen]) -> Vec<String> {
    all.iter().filter(|s| only.iter().any(|o| o.name == s.name)).map(|s| s.lua(all)).collect()
}
fn run(lines: &[String]) -> Result<(), String> {
    // A display that changes its mode can take longer to answer than we wait
    match hypr::request(&format!("eval {}", lines.join("; "))) {
        Some(a) if !a.trim().is_empty() && a.trim() != "ok" => Err(a.trim().into()),
        _ => Ok(()),
    }
}
/// Only what differs is said to Hyprland, so the rest keeps what its own configuration says. With `trial` it goes back by itself unless `keep` comes in time.
pub fn change(new: &[Screen], trial: bool) -> Result<(), String> {
    let old = read().ok_or("Hyprland does not answer.")?;
    let changed: Vec<Screen> = new.iter().filter(|n| old.iter().any(|o| o.name == n.name && o != *n)).cloned().collect();
    if changed.is_empty() {
        return Ok(());
    }
    if trial {
        std::fs::write(note(), lines(&old, &changed).join("\n")).map_err(|e| e.to_string())?;
        let me = crate::apps::program();
        // Before the change, and in a session of its own: it has to outlive this window
        Command::new("setsid").arg("-f").arg(me).arg("--revert").status().map_err(|e| e.to_string())?;
    }
    if let Err(e) = run(&lines(new, &changed)) {
        let _ = std::fs::remove_file(note());
        return Err(e);
    }
    // Hyprland makes some of it with its next picture, and what it says is what is kept
    let there = |now: &[Screen]| changed.iter().all(|c| now.iter().any(|n| n.name == c.name && n.mirrors == c.mirrors && (c.mirrors.is_some() || (n.at, n.turn) == (c.at, c.turn))));
    for _ in 0..20 {
        if read().is_some_and(|now| there(&now)) {
            break;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    if changed.iter().any(|s| s.mirrors.is_some()) {
        // This window may have been on it, and its workspace is behind another one now
        std::thread::sleep(Duration::from_millis(300));
        hypr::dispatch("focus({ window = 'class:liquidnix-settings' })");
    }
    if trial { Ok(()) } else { save() }
}
/// The change stays.
pub fn keep() -> Result<(), String> {
    std::fs::remove_file(note()).map_err(|_| "The time was over, so the display has its previous setting again.".to_string())?;
    save()
}
/// Whoever moves the note away first does it, so it happens once.
pub fn revert() -> Result<(), String> {
    let mine = note().with_extension("back");
    if std::fs::rename(note(), &mine).is_err() {
        return Ok(());
    }
    let text = std::fs::read_to_string(&mine).unwrap_or_default();
    let _ = std::fs::remove_file(&mine);
    run(&text.lines().map(Into::into).collect::<Vec<_>>())
}
/// `liquidnix-settings --revert`
pub fn wait_and_revert() {
    let made = |p: &PathBuf| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    let mine = made(&note());
    std::thread::sleep(Duration::from_secs(TRIAL));
    // Not a later one's
    if mine.is_some() && made(&note()) == mine {
        let _ = revert();
    }
}

/// In our own session the configuration reads this file (session/hyprland.lua). In another one the displays belong to its configuration, so a change lasts until that is read again.
fn save() -> Result<(), String> {
    if !settings::session() {
        return Ok(());
    }
    let all = read().ok_or("Hyprland does not answer.")?;
    let file = crate::apps::config_dir().join("liquidnix/monitors.lua");
    let text = merged(&std::fs::read_to_string(&file).unwrap_or_default(), &all);
    let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
    let new = file.with_extension("new");
    std::fs::write(&new, text).and_then(|_| std::fs::rename(&new, &file)).map_err(|e| e.to_string())
}
/// With those that aren't connected now, as they were.
fn merged(old: &str, all: &[Screen]) -> String {
    let key = |l: &str| l.split_once("output = \"").and_then(|l| l.1.split_once("\", ")).map(|l| l.0.to_string());
    let new: Vec<String> = all.iter().map(|s| s.lua(all)).collect();
    let here: Vec<Option<String>> = new.iter().map(|l| key(l)).collect();
    let kept = old.lines().filter(|l| l.starts_with("hl.monitor(") && !here.contains(&key(l))).map(str::to_string);
    let mut text = "-- Written by LiquidNix Settings, Displays. One line for each display it has seen.\n".to_string();
    kept.chain(new).for_each(|l| text += &(l + "\n"));
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    fn one(name: &str, size: (i32, i32), at: (i32, i32), scale: f64) -> Screen {
        Screen { name: name.into(), about: format!("Maker {name}"), size, at, scale, rate: 60., dense: 100., modes: vec![(size.0, size.1, 120.), (size.0, size.1, 60.), (1280, 720, 60.)], ..Default::default() }
    }
    #[test]
    fn scales_leave_whole_points() {
        for (size, dense, all) in [((1920, 1080), 92., vec![1.5, 1.25, 1.]), ((3840, 2160), 163., vec![2.4, 1.875, 1.5, 1.2, 1.]), ((2880, 1800), 221., vec![3., 2.5, 2., 1.6, 1.3333])] {
            let s = Screen { dense, ..one("a", size, (0, 0), 1.) };
            let made = s.scales();
            assert_eq!(made.iter().map(|s| (s * 1e4).round() / 1e4).collect::<Vec<_>>(), all, "{size:?}");
            assert!(made.iter().all(|k| (size.0 as f64 / k).fract().abs() < 1e-6 && (size.1 as f64 / k).fract().abs() < 1e-6));
        }
    }
    #[test]
    fn neighbours_follow() {
        let all = [one("a", (1920, 1080), (0, 240), 1.), one("b", (2560, 1440), (1920, 0), 1.)];
        let new = with(&all, Screen { scale: 1.5, ..all[0].clone() });
        assert_eq!((new[0].at, new[1].at), ((0, 240), (1280, 0)));
        assert!(touch(&new[0], &new[1]));
        // Turned, it is narrower
        assert_eq!(with(&all, Screen { turn: 1, ..all[0].clone() })[1].at, (1080, 0));
    }
    #[test]
    fn a_dragged_display_ends_at_an_edge() {
        let all = [one("a", (1920, 1080), (0, 0), 1.), one("b", (2560, 1440), (1920, 0), 1.)];
        let new = place(&all, 1, (-2300, 40));
        assert_eq!((new[0].at, new[1].at), ((2560, 0), (0, 0)), "left of it and level");
        let new = place(&all, 1, (300, 900));
        assert_eq!((new[0].at, new[1].at), ((0, 0), (300, 1080)), "below");
        for at in [(0, 0), (500, 300), (-9000, 9000), (1900, 1070)] {
            let new = place(&all, 1, at);
            assert!(touch(&new[0], &new[1]), "{at:?}: {:?}", new[1].at);
        }
    }
    #[test]
    fn the_file_keeps_absent_displays() {
        let (a, b) = (one("a", (1920, 1080), (0, 0), 1.), one("b", (2560, 1440), (1920, 0), 1.25));
        let first = merged("", &[a.clone(), b.clone()]);
        let second = merged(&first, &[Screen { scale: 1.5, ..a }]);
        assert_eq!(second.lines().count(), 3);
        assert!(second.contains(&b.lua(std::slice::from_ref(&b))) && second.contains("scale = 1.500000") && !second.contains("scale = 1.000000"));
    }
}
