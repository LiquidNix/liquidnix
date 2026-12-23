//! Night Shift through hyprsunset. The warmest and coldest temperature, and that half of the strength is 4100 K, are CoreBrightness' own.
//! That the rest lies on straight lines between them is a guess.
use crate::settings;
use serde_json::json;
use std::{process::Command, sync::Mutex, time::{Duration, SystemTime}};

/// In kelvin, for a strength from 0 to 1.
pub fn temperature(strength: f64) -> f64 {
    if strength < 0.5 { 6000. - (6000. - 4100.) * strength * 2. } else { 4100. - (4100. - 2700.) * (strength - 0.5) * 2. }
}

/// "22:00" in minutes.
pub fn minutes(text: &str) -> Option<u32> {
    let (h, m) = text.trim().split_once(':')?;
    let (h, m): (u32, u32) = (h.parse().ok()?, m.parse().ok()?);
    (h < 24 && m < 60).then_some(h * 60 + m)
}
/// Over midnight if it ends before it begins.
fn within(now: u32, from: u32, to: u32) -> bool {
    if from <= to { (from..to).contains(&now) } else { now >= from || now < to }
}
/// What the schedule says now, if there is one.
fn planned() -> Option<bool> {
    if settings::text("night.schedule") != "custom" {
        return None;
    }
    let now = minutes(&crate::notify::written(SystemTime::now(), "%H:%M"))?;
    Some(within(now, minutes(&settings::text("night.from"))?, minutes(&settings::text("night.to"))?))
}

static LAST: Mutex<Option<f64>> = Mutex::new(None);

/// By hand, also if something else has changed the colours meanwhile.
pub fn turn(on: bool) {
    *LAST.lock().unwrap() = Some(f64::NAN);
    if let Err(e) = settings::set("night.on", json!(on)) {
        eprintln!("liquidnix-shell: {e}");
    }
    apply();
}

/// Sets what the settings say, if that is new. In another session hyprsunset may belong to someone else, so there it is left alone until a setting changes.
pub fn apply() {
    let want = if settings::on("night.on") { temperature(settings::number("night.warmth")) } else { 6000. };
    let mut last = LAST.lock().unwrap();
    let first = last.is_none();
    if last.replace(want) == Some(want) || (first && !settings::session()) {
        return;
    }
    // Its program may have started a moment ago
    for _ in 0..if first { 20 } else { 1 } {
        if Command::new("hyprctl").args(["hyprsunset", "temperature", &format!("{want:.0}")]).output().is_ok_and(|o| String::from_utf8_lossy(&o.stdout).trim() == "ok") {
            return;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// "Until tomorrow", without a schedule: whether the morning after `since` has come. Both in minutes since some midnight here.
fn over(since: i64, now: i64, morning: u32) -> bool {
    let day = 24 * 60;
    let today = since.div_euclid(day) * day + morning as i64;
    now >= if since < today { today } else { today + day }
}
/// Minutes since 1970 by the clock on the wall.
fn wall() -> Option<i64> {
    let words = crate::notify::written(SystemTime::now(), "%s %z");
    let (seconds, zone) = words.split_once(' ')?;
    let zone: i64 = zone.parse().ok()?;
    Some(seconds.parse::<i64>().ok()? / 60 + zone / 100 * 60 + zone % 100)
}
fn put(key: &str, value: serde_json::Value) {
    if settings::get(key) != value && let Err(e) = settings::set(key, value) {
        eprintln!("liquidnix-shell: {e}");
    }
}
/// Remembers since when it is on, in the settings, so that a restart doesn't forget it.
fn tomorrow() -> Option<()> {
    if !settings::on("night.on") || settings::text("night.schedule") == "custom" {
        put("night.since", json!(""));
        return None;
    }
    let now = wall()?;
    match settings::text("night.since").parse() {
        Ok(since) if over(since, now, minutes(&settings::text("night.to"))?) => {
            put("night.since", json!(""));
            put("night.on", json!(false));
        }
        Ok(_) => {}
        Err(_) => put("night.since", json!(now.to_string())),
    }
    Some(())
}
/// hyprsunset may have been started again, and has forgotten it then. In another session it is not ours to correct.
fn check() {
    if !settings::session() || !settings::on("night.on") {
        return;
    }
    let is = Command::new("hyprctl").args(["hyprsunset", "temperature"]).output().ok().and_then(|o| String::from_utf8_lossy(&o.stdout).trim().parse::<f64>().ok());
    let lost = LAST.lock().unwrap().is_some_and(|want| is.is_some_and(|is| (is - want).abs() > 1.));
    if lost {
        *LAST.lock().unwrap() = Some(f64::NAN);
        apply();
    }
}

/// The schedule switches at its two times. In between the switch is the user's, as on the Mac.
pub fn watch() {
    let mut last = None;
    loop {
        tomorrow();
        check();
        let now = planned();
        if now != last && let Some(on) = now && on != settings::on("night.on") && let Err(e) = settings::set("night.on", json!(on)) {
            eprintln!("liquidnix-shell: {e}");
        }
        last = now;
        std::thread::sleep(Duration::from_secs(5));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_macs_temperatures() {
        assert_eq!([0., 0.5, 1.].map(temperature), [6000., 4100., 2700.]);
    }
    #[test]
    fn until_the_morning() {
        let at = |day: i64, h: i64| (day * 24 + h) * 60;
        assert_eq!([at(3, 23), at(4, 6), at(4, 7)].map(|n| over(at(3, 22), n, 420)), [false, false, true]);
        assert_eq!([at(3, 6), at(3, 8)].map(|n| over(at(3, 1), n, 420)), [false, true]);
    }
    #[test]
    fn over_midnight() {
        let (from, to) = (minutes("22:00").unwrap(), minutes("07:00").unwrap());
        assert_eq!([1319, 1320, 0, 419, 420].map(|m| within(m, from, to)), [false, true, true, true, false]);
        assert_eq!([540, 599, 600].map(|m| within(m, 540, 600)), [true, true, false]);
        assert_eq!((minutes("24:00"), minutes("7"), minutes("7:5")), (None, None, Some(425)));
    }
}
