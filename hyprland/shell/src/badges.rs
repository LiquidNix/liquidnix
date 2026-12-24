//! What apps say about themselves for their icon: a count, and that they want attention. On the Mac an app sets its Dock tile's badge; on Linux apps send
//! `com.canonical.Unity.LauncherEntry.Update` (Telegram, Discord, Thunderbird, Firefox' downloads and others), and Hyprland tells which window asks for attention.
use crate::{Event, draw::{self, Rect, rect}};
use cairo::Context;
use calloop::channel::Sender;
use std::{collections::HashMap, thread, time::Instant};
use zbus::{MatchRule, blocking::{Connection, MessageIterator}, message::Type, zvariant::OwnedValue};

const ENTRY: &str = "com.canonical.Unity.LauncherEntry";

/// The desktop file's name without its end, from `application://NAME.desktop`.
fn id(uri: &str) -> Option<&str> {
    let name = uri.strip_prefix("application://").unwrap_or(uri).trim_start_matches('/');
    Some(name.strip_suffix(".desktop").unwrap_or(name)).filter(|n| !n.is_empty())
}

/// What one app said last. An update only has what changed.
#[derive(Clone, Debug, Default, PartialEq)]
struct Entry {
    count: i64,
    visible: bool,
    urgent: bool,
}
impl Entry {
    fn take(&mut self, said: &HashMap<String, OwnedValue>) {
        let yes = |k: &str| said.get(k).and_then(|v| bool::try_from(v).ok());
        if let Some(n) = said.get("count").and_then(|v| i64::try_from(v).ok().or_else(|| i32::try_from(v).ok().map(i64::from)).or_else(|| u32::try_from(v).ok().map(i64::from))) {
            self.count = n;
        }
        self.visible = yes("count-visible").unwrap_or(self.visible);
        self.urgent = yes("urgent").unwrap_or(self.urgent);
    }
    fn label(&self) -> Option<String> {
        (self.visible && self.count != 0).then(|| self.count.to_string())
    }
}

/// Tells of every change until nobody listens. Without a session bus there are no badges.
pub fn listen(events: Sender<Event>) {
    thread::spawn(move || {
        if let Err(e) = run(&events) {
            eprintln!("liquidnix-shell: no badges: {e}");
        }
    });
}
fn run(events: &Sender<Event>) -> zbus::Result<()> {
    let bus = Connection::session()?;
    let of = |member: &'static str| MatchRule::builder().msg_type(Type::Signal).member(member);
    let dbus = zbus::blocking::fdo::DBusProxy::new(&bus)?;
    dbus.add_match_rule(of("NameOwnerChanged")?.sender("org.freedesktop.DBus")?.build())?;
    dbus.add_match_rule(of("Update")?.interface(ENTRY)?.build())?;
    let mut all: HashMap<(String, String), Entry> = HashMap::new(); // by the sender, as an app that is gone has nothing to count
    for m in MessageIterator::from(&bus).flatten() {
        let h = m.header();
        let member = h.member().map(|n| n.as_str().to_string()).unwrap_or_default();
        if member == "NameOwnerChanged" {
            let Ok((name, _, new)) = m.body().deserialize::<(String, String, String)>() else { continue };
            if new.is_empty() {
                for (key, _) in all.extract_if(|k, _| k.0 == name) {
                    if events.send(Event::Badge(key.1, None, false)).is_err() {
                        return Ok(());
                    }
                }
            }
        } else if member == "Update" && h.interface().is_some_and(|i| i.as_str() == ENTRY) {
            let Ok((uri, said)) = m.body().deserialize::<(String, HashMap<String, OwnedValue>)>() else { continue };
            let (Some(from), Some(app)) = (h.sender(), id(&uri)) else { continue };
            let entry = all.entry((from.to_string(), app.to_string())).or_default();
            let before = entry.clone();
            entry.take(&said);
            if *entry != before && events.send(Event::Badge(app.into(), entry.label(), entry.urgent && !before.urgent)).is_err() {
                return Ok(());
            }
        }
    }
    Ok(())
}

/// Where the red shape is on an icon, and the size of one of the 128 parts that the Dock counts in (ECStatusLabelLayer `_renderBadgeImage` 0x10002cd8d,
/// 0x10014c08d, `layoutForFrame:` 0x10002ca55). `text`: the width of the text at 25.
fn place(tile: Rect, text: f64) -> Rect {
    let wide = ((text + 0.5).trunc().min(1.01 * 128.) + 20.).max(54.); // the picture with the text, 54 high
    let part = |all: f64, share: f64| (all * share).round();
    // Its middle belongs on the icon's upper right corner, but it stays inside of 1.01 to the right and 1.02 above
    let (w, h) = (wide / 128., 54. / 128.);
    let (x, up) = (part(tile.w, 1.01 - w), part(tile.h, 1.02 - h));
    let (outer_w, outer_h) = (part(tile.w, w), part(tile.h, h));
    let (inner_w, inner_h) = (part(tile.w, (wide - 4.) / 128.), part(tile.h, 50. / 128.));
    rect(tile.x + x + (outer_w - inner_w) / 2., tile.y + tile.h - up - outer_h + (outer_h - inner_h) / 2., inner_w, inner_h)
}

/// The badge of an icon that fills `tile`.
pub fn draw(c: &Context, tile: Rect, label: &str) {
    let k = tile.w / 128.;
    if k <= 0. {
        return;
    }
    let text = draw::measure(label, 25., "");
    let r = place(tile, text);
    let round = r.h / 2.;
    draw::shadow(c, r, round, 3., 1., 0.2);
    draw::shadow(c, r, round, 1.75, 0., 0.2);
    draw::fill(c, r, round, (1., 0.2314, 0.1882, 1.));
    // The line stands 4 + ⌊27 − half its ascent⌋ above the lower edge of the 54, and a lone "1" one part further left
    let ascent: f64 = 25. * 0.952; // of the system's font
    let base = r.y + r.h + 2. * k - (4. + (27. - ascent / 2.).trunc()) * k;
    let left = if label == "1" { -1. } else { 0. };
    draw::text(c, label, 25. * k, "", (r.x + r.w / 2. + (left - text / 2.) * k, base), None, (1., 1., 1., 1.));
}

/// An app that wants attention, since when.
pub struct Asking {
    pub id: String,
    pub since: Instant,
}
impl Asking {
    /// Whether it bounces now, and if not, how long until it does: 60 s, and then 3 s once every 60 s (`DockGlobals` bounceInitialDuration and the two after it).
    pub fn rest(&self) -> Option<f64> {
        rest(self.since.elapsed().as_secs_f64())
    }
    /// How far up it is.
    pub fn hop(&self, cell: f64) -> f64 {
        let t = self.since.elapsed().as_secs_f64();
        if rest(t).is_some() { 0. } else { attention(if t < 60. { t } else { (t - 60.) % 60. - 57. } * 1000., cell) }
    }
}
fn rest(t: f64) -> Option<f64> {
    let after = (t - 60.) % 60.;
    (t >= 60. && after < 57.).then(|| 57. - after)
}
/// Every 2 s three hops, each a parabola: 500, 326 and 212 ms, and 1, 1/2 and 1/4 of a tile and one point high.
fn attention(ms: f64, cell: f64) -> f64 {
    let mut x = ms.rem_euclid(2000.);
    for (long, high) in [(500., 1.), (326., 0.5), (212., 0.25)] {
        if x < long {
            return (1. - (2. * x / long - 1.).powi(2)) * high * (cell + 1.);
        }
        x -= long;
    }
    0.
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(id("application://org.telegram.desktop.desktop"), Some("org.telegram.desktop"));
        assert_eq!(id("application://firefox.desktop"), Some("firefox"));
        assert_eq!(id("application://"), None);
    }
    #[test]
    fn updates() {
        let mut e = Entry::default();
        let said = |k: &str, v: OwnedValue| HashMap::from([(k.to_string(), v)]);
        e.take(&said("count", OwnedValue::from(3i64)));
        assert_eq!(e.label(), None); // not to be seen yet
        e.take(&said("count-visible", OwnedValue::from(true)));
        assert_eq!(e.label().as_deref(), Some("3"));
        e.take(&said("count", OwnedValue::from(0i64)));
        assert_eq!(e.label(), None);
    }
    #[test]
    fn places() {
        // On an icon of 128 the numbers are the Dock's own
        let r = place(rect(0., 0., 128., 128.), 14.);
        assert_eq!((r.w, r.h), (50., 50.));
        assert_eq!((r.x + r.w, r.y), (127., -1.));
        assert!(place(rect(0., 0., 128., 128.), 60.).w == 76.);
    }
    #[test]
    fn bounces() {
        assert_eq!((attention(0., 64.), attention(250., 64.), attention(663., 64.), attention(932., 64.), attention(1500., 64.)), (0., 65., 32.5, 16.25, 0.));
        assert_eq!((rest(59.), rest(60.), rest(116.), rest(118.), rest(120.)), (None, Some(57.), Some(1.), None, Some(57.)));
    }
}
