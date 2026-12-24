//! Notifications: the freedesktop D-Bus service, banners and Notification Center.
use crate::{Event, apps::Icons, draw::{self, Look, Rect, Text, rect}, motion::Spring, overlay::{Recipe, Scene}, symbols::{Symbol, Weight, weighted}};
use cairo::{Context, Format, ImageSurface};
use calloop::channel::Sender;
use std::{collections::{HashMap, HashSet}, ffi::{c_char, c_int, c_long}, sync::atomic::{AtomicU32, Ordering}, time::{Duration, Instant, SystemTime}};
use zbus::{blocking::{Connection, connection}, interface, zvariant::{OwnedValue, Value}};

const PATH: &str = "/org/freedesktop/Notifications";
const NAME: &str = "org.freedesktop.Notifications";

pub struct Image {
    pub width: i32,
    pub height: i32,
    pub argb: Vec<u8>,
}

pub struct Note {
    pub id: u32,
    pub app: String,
    pub icon: String,
    pub image: Option<Image>,
    pub title: String,
    pub body: String,
    pub actions: Vec<(String, String)>,
    pub critical: bool,
    pub transient: bool,
    /// Milliseconds; 0 stays until closed.
    pub timeout: u64,
    pub progress: Option<f64>,
    /// The app asks for a sound, and doesn't make its own.
    pub sound: bool,
}

struct Server {
    events: Sender<Event>,
    ids: AtomicU32,
}

#[interface(name = "org.freedesktop.Notifications")]
impl Server {
    #[allow(clippy::too_many_arguments)]
    fn notify(&self, app_name: String, replaces_id: u32, app_icon: String, summary: String, body: String, actions: Vec<String>, hints: HashMap<String, OwnedValue>, expire_timeout: i32) -> u32 {
        let id = if replaces_id > 0 { replaces_id } else { self.ids.fetch_add(1, Ordering::Relaxed) };
        let _ = self.events.send(Event::Notify(Box::new(note(id, app_name, app_icon, summary, body, actions, &hints, expire_timeout))));
        id
    }
    fn close_notification(&self, id: u32) {
        let _ = self.events.send(Event::CloseNote(id));
    }
    fn get_capabilities(&self) -> Vec<&str> {
        vec!["actions", "body", "icon-static", "persistence", "sound"]
    }
    fn get_server_information(&self) -> (&str, &str, &str, &str) {
        ("liquidnix", "liquidnix", env!("CARGO_PKG_VERSION"), "1.2")
    }
}

#[allow(clippy::too_many_arguments)]
fn note(id: u32, app: String, icon: String, title: String, body: String, actions: Vec<String>, hints: &HashMap<String, OwnedValue>, timeout: i32) -> Note {
    let text = |k: &str| hints.get(k).and_then(|v| <&str>::try_from(v).ok()).map(String::from);
    let number = |k: &str| hints.get(k).and_then(|v| match **v {
        Value::I32(n) => Some(n as f64),
        Value::U32(n) => Some(n as f64),
        Value::U8(n) => Some(n as f64),
        _ => None,
    });
    let truth = |k: &str| hints.get(k).is_some_and(|v| matches!(**v, Value::Bool(true)));
    let critical = number("urgency") == Some(2.);
    let picture = ["image-path", "image_path"].iter().find_map(|k| text(k)).filter(|p| !p.is_empty());
    let icon = picture.or(Some(icon).filter(|i| !i.is_empty())).or(text("desktop-entry")).unwrap_or(app.clone());
    Note {
        id,
        icon: icon.strip_prefix("file://").map_or(icon.clone(), String::from),
        image: ["image-data", "image_data", "icon_data"].iter().find_map(|k| hints.get(*k)).and_then(|v| image(v)),
        app,
        title: plain(&title),
        body: plain(&body),
        actions: actions.chunks_exact(2).map(|a| (a[0].clone(), a[1].clone())).collect(),
        critical,
        transient: truth("transient") || hints.contains_key("x-canonical-private-synchronous"),
        timeout: match timeout { _ if critical && timeout <= 0 => 0, t if t < 0 => 5000, t => t as u64 },
        progress: number("value").map(|v| (v / 100.).clamp(0., 1.)),
        sound: !truth("suppress-sound") && ["sound-name", "sound-file"].iter().any(|k| hints.contains_key(*k)),
    }
}

/// (width, height, stride, alpha, bits, channels, data), checked, because any program can send it.
fn image(v: &OwnedValue) -> Option<Image> {
    let Value::Structure(s) = &**v else { return None };
    let f = s.fields();
    let int = |i: usize| if let Some(Value::I32(n)) = f.get(i) { usize::try_from(*n).ok() } else { None };
    let (w, h, stride, bits, channels) = (int(0)?, int(1)?, int(2)?, int(4)?, int(5)?);
    let Some(Value::Array(data)) = f.get(6) else { return None };
    let data: Vec<u8> = data.iter().filter_map(|b| if let Value::U8(b) = b { Some(*b) } else { None }).collect();
    if bits != 8 || !(3..=4).contains(&channels) || w == 0 || h == 0 || w > 2048 || h > 2048 || stride < w * channels || data.len() < stride * (h - 1) + w * channels {
        return None;
    }
    let mut argb = Vec::with_capacity(w * h * 4);
    for y in 0..h {
        for p in data[y * stride..y * stride + w * channels].chunks_exact(channels) {
            let a = if channels == 4 { p[3] as u32 } else { 255 };
            let m = |v: u8| (v as u32 * a / 255) as u8;
            argb.extend([m(p[2]), m(p[1]), m(p[0]), a as u8]);
        }
    }
    Some(Image { width: w as i32, height: h as i32, argb })
}

/// Text without the simple markup that some apps send anyway.
fn plain(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(i) = rest.find('<') {
        let tag = &rest[i + 1..];
        let known = ["b>", "/b>", "i>", "/i>", "u>", "/u>", "a ", "/a>", "img ", "br>", "br/>", "span", "/span>"].iter().any(|t| tag.starts_with(t));
        out += &rest[..i];
        match tag.find('>').filter(|_| known) {
            Some(end) => {
                if tag.starts_with("br") {
                    out.push('\n');
                }
                rest = &tag[end + 1..];
            }
            None => {
                out.push('<');
                rest = tag;
            }
        }
    }
    out += rest;
    [("&lt;", "<"), ("&gt;", ">"), ("&quot;", "\""), ("&apos;", "'"), ("&#39;", "'"), ("&amp;", "&")].iter().fold(out, |s, (a, b)| s.replace(a, b))
}

/// Fails if another notification program is running: it is never replaced.
pub fn serve(events: Sender<Event>) -> zbus::Result<Connection> {
    connection::Builder::session()?.serve_at(PATH, Server { events, ids: AtomicU32::new(1) })?.name(NAME)?.build()
}

pub fn closed(bus: &Option<Connection>, id: u32, reason: u32) {
    if let Some(b) = bus {
        let _ = b.emit_signal(None::<&str>, PATH, NAME, "NotificationClosed", &(id, reason));
    }
}

pub fn invoked(bus: &Option<Connection>, id: u32, action: &str) {
    if let Some(b) = bus {
        let _ = b.emit_signal(None::<&str>, PATH, NAME, "ActionInvoked", &(id, action));
    }
}

// The views and lists of the NotificationCenter program.
const WIDTH: f64 = 344.;
/// At both sides of a card, above the first one, and around an open group.
const PAD: f64 = 16.;
const GAP: f64 = 6.;
/// Everything comes from this far to the right, and leaves to there.
const AWAY: f64 = WIDTH + 2. * PAD;
const RADIUS: f64 = 20.;
const LEAST: f64 = 57.;
const ICON: f64 = 29.; // its middle
const TEXT: f64 = 58.;
const TEXT_WIDTH: f64 = 274.;
/// From the top to the title's baseline, from line to line, and from the last baseline to the bottom.
const FIRST: f64 = 25.;
const LINE: f64 = 16.;
const LAST: f64 = 16.;
const MOST_LINES: i32 = 5;
/// The cards of a closed group: each one below the first takes 2, and the gap, and is 2 * 10 narrower.
const BEHIND: f64 = 2.;
const NARROWER: f64 = 20.;
const STACK: usize = 3;
/// A banner's time, and its time when another one waits.
const STAY: Duration = Duration::from_secs(5);
const HURRY: Duration = Duration::from_secs(1);
const CONFIRM: f64 = 0.15;
const MOST: usize = 100;

pub struct Banner {
    pub note: Note,
    pictures: Vec<ImageSurface>,
    pub when: SystemTime,
    /// None: stays until it is closed, like an alert on the Mac.
    stay: Option<Duration>,
    pub banner: bool,
    /// Its turn comes when the banner before it leaves.
    waiting: bool,
    since: Instant,
    until: Instant,
    /// Not in place yet: it slides in.
    arrives: bool,
    /// Notification Center was open since: it belongs to the older ones below the heading.
    seen: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum Key {
    Card(u32),
    /// Of an open group, among the older ones or not.
    Group(bool, String),
    History,
    Empty,
}

#[derive(Clone, Debug)]
struct Place {
    key: Key,
    y: f64,
    w: f64,
    h: f64,
    /// In a closed group, 0 is the card in front.
    depth: usize,
    /// How many notifications it stands for.
    count: usize,
}

/// NotificationCenter gives all changes of its list to SwiftUI with one animation, spring(duration: 0.3, bounce: -0.2) (0x100146001).
struct Motion {
    place: Place,
    y: Spring,
    w: Spring,
    away: Spring,
    shown: Spring,
    front: Spring,
    hover: Spring,
    /// A banner whose time is over slides away; one that somebody closes fades.
    fades: bool,
    /// It was dragged and let go, and is on its way back.
    back: bool,
}

/// The mouse is down on a card.
struct Grab {
    id: u32,
    from: (f64, f64),
    /// A DragGesture begins 5 away; until then it can still be a click.
    follows: bool,
    /// The last two places and the time between them give the speed (0x1001895e7).
    last: (Instant, f64),
    speed: f64,
}

impl Motion {
    fn new(p: &Place, away: f64, shown: f64) -> Self {
        let front = if p.depth == 0 { 1. } else { 0. };
        Self { place: p.clone(), y: Spring::new(p.y), w: Spring::new(p.w), away: Spring::new(away), shown: Spring::new(shown), front: Spring::new(front), hover: Spring::new(0.), fades: true, back: false }
    }
    fn all(&mut self) -> [&mut Spring; 6] {
        [&mut self.y, &mut self.w, &mut self.away, &mut self.shown, &mut self.front, &mut self.hover]
    }
    fn gone(&self) -> bool {
        self.away.x > 0.998 || self.shown.x < 0.004
    }
}

fn list_spring(s: &mut Spring, target: f64) {
    s.response(target, 0.3, 1.25);
}

pub struct Notes {
    /// Newest first.
    pub list: Vec<Banner>,
    /// Removed, but still leaving the screen.
    ghosts: Vec<Banner>,
    motions: HashMap<Key, Motion>,
    open_groups: HashSet<(bool, String)>,
    hover: Option<Key>,
    /// The button that says what it does before it does it.
    confirm: Option<(Key, Instant)>,
    scroll: f64,
    /// How far Notification Center is open.
    open: Spring,
    grab: Option<Grab>,
    drawn: Option<Instant>,
}

impl Default for Notes {
    fn default() -> Self {
        Self { list: vec![], ghosts: vec![], motions: HashMap::new(), open_groups: HashSet::new(), hover: None, confirm: None, scroll: 0., open: Spring::new(0.), grab: None, drawn: None }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Body,
    Cross,
    Options,
    Less,
}

/// What a click asks for.
pub enum Click {
    Drop(Vec<u32>),
    Open(u32),
    Options(u32),
    Redraw,
}

impl Notes {
    pub fn add(&mut self, note: Note, show: bool) {
        let pictures = note.image.as_ref().and_then(|i| ImageSurface::create_for_data(i.argb.clone(), Format::ARgb32, i.width, i.height, i.width * 4).ok()).into_iter().collect();
        let now = Instant::now();
        let stay = (note.timeout > 0).then(|| if note.timeout == 5000 { STAY } else { Duration::from_millis(note.timeout).max(HURRY) });
        let old = self.list.iter().position(|b| b.note.id == note.id).map(|i| self.list.remove(i));
        // One that takes the place of another doesn't slide in again.
        let there = old.is_some_and(|b| b.banner && !b.waiting) && show;
        if !there && show && stay.is_some() {
            for b in self.list.iter_mut().filter(|b| b.banner && !b.waiting && b.stay.is_some()) {
                b.until = b.until.min(b.since + HURRY);
            }
        }
        let until = now + stay.unwrap_or_default();
        self.list.insert(0, Banner { note, pictures, when: SystemTime::now(), stay, banner: show, waiting: show && !there && stay.is_some(), since: now, until, arrives: !there, seen: false });
        self.list.truncate(MOST);
        self.next();
    }

    /// Lets the next banner in when there is none.
    fn next(&mut self) {
        if self.list.iter().any(|b| b.banner && !b.waiting && b.stay.is_some()) {
            return;
        }
        let waiting = self.list.iter().filter(|b| b.waiting).count();
        if let Some(b) = self.list.iter_mut().rev().find(|b| b.waiting) {
            let now = Instant::now();
            (b.waiting, b.since) = (false, now);
            b.until = now + if waiting > 1 { HURRY } else { b.stay.unwrap_or(STAY) };
        }
    }

    /// Ends banners whose time is over. Returns the ones that leave no trace.
    pub fn expire(&mut self) -> Vec<u32> {
        let now = Instant::now();
        let mut gone = vec![];
        for b in self.list.iter_mut().filter(|b| b.banner && !b.waiting && b.stay.is_some() && now >= b.until && self.hover != Some(Key::Card(b.note.id))) {
            b.banner = false;
            if let Some(m) = self.motions.get_mut(&Key::Card(b.note.id)) {
                m.fades = false;
            }
            if b.note.transient {
                gone.push(b.note.id);
            }
        }
        gone.iter().for_each(|id| self.haunt(*id));
        self.next();
        gone
    }

    pub fn next_change(&self) -> Option<Duration> {
        let now = Instant::now();
        let ends = self.list.iter().filter(|b| b.banner && !b.waiting && b.stay.is_some() && self.hover != Some(Key::Card(b.note.id))).map(|b| b.until);
        ends.min().map(|u| u.saturating_duration_since(now).max(Duration::from_millis(5)))
    }

    /// Whether the overlay of the banners is still needed.
    pub fn banners(&self) -> bool {
        self.list.iter().any(|b| b.banner) || !self.motions.is_empty()
    }

    pub fn hide_banners(&mut self) {
        self.list.iter_mut().for_each(|b| (b.banner, b.waiting) = (false, false));
        self.motions.clear();
        self.ghosts.clear();
        (self.hover, self.grab, self.drawn) = (None, None, None);
    }

    /// Out of the list, but on the screen until it is gone.
    fn haunt(&mut self, id: u32) {
        if let Some(i) = self.list.iter().position(|b| b.note.id == id) {
            let b = self.list.remove(i);
            self.ghosts.push(b);
        }
    }

    pub fn remove(&mut self, id: u32) -> bool {
        let there = self.list.iter().any(|b| b.note.id == id);
        self.haunt(id);
        self.next();
        there
    }

    /// Notification Center slides in with everything in its place.
    pub fn open(&mut self) {
        self.hide_banners();
        self.list.iter_mut().for_each(|b| b.arrives = false);
        (self.scroll, self.confirm) = (0., None);
        self.open_groups.clear();
        self.open = Spring::new(0.);
        self.open.response(1., 0.2, 1.); // 0x100145ebc
    }

    pub fn close(&mut self) {
        self.open.response(0., 0.2, 1.);
        self.hover = None;
    }

    pub fn closed(&mut self) -> bool {
        let closed = self.open.target == 0. && self.open.settled();
        if closed {
            self.shut();
        }
        closed
    }

    pub fn shut(&mut self) {
        self.hide_banners();
        self.list.retain(|b| !b.note.transient);
        self.list.iter_mut().for_each(|b| b.seen = true);
    }

    /// The list from its start, without scrolling.
    fn places(&self, top: f64, all: bool) -> Vec<Place> {
        let mut y = top + PAD;
        let mut out = vec![];
        let card = |b: &Banner, y: f64| Place { key: Key::Card(b.note.id), y, w: WIDTH, h: height(b), depth: 0, count: 1 };
        if !all {
            // Alerts stay above the banner, which there is only one of.
            let shown = |b: &&Banner| b.banner && !b.waiting;
            for b in self.list.iter().filter(shown).filter(|b| b.stay.is_none()).chain(self.list.iter().filter(shown).filter(|b| b.stay.is_some())) {
                let p = card(b, y);
                y += p.h + GAP;
                out.push(p);
            }
            return out;
        }
        let mut after = 0.; // an open group keeps its distance from what follows
        for seen in [false, true] {
            let mut groups: Vec<(&str, Vec<&Banner>)> = vec![];
            for b in self.list.iter().filter(|b| b.seen == seen) {
                match groups.iter_mut().find(|g| g.0 == b.note.app) {
                    Some(g) => g.1.push(b),
                    None => groups.push((&b.note.app, vec![b])),
                }
            }
            if seen && !groups.is_empty() {
                y += std::mem::take(&mut after) + 10.;
                out.push(Place { key: Key::History, y, w: WIDTH, h: 20., depth: 0, count: groups.iter().map(|g| g.1.len()).sum() });
                y += 20. + 8.;
            }
            for (app, notes) in groups {
                let group = (seen, app.to_string());
                let open = notes.len() > 1 && self.open_groups.contains(&group);
                y += if open && out.last().is_some_and(|p| p.key != Key::History) { PAD } else { std::mem::take(&mut after) };
                if open {
                    after = PAD;
                    out.push(Place { key: Key::Group(group.0, group.1), y: y + 1., w: WIDTH, h: 24., depth: 0, count: notes.len() });
                    y += 1. + 24. + 7.;
                    for b in notes {
                        let p = card(b, y);
                        y += p.h + GAP;
                        out.push(p);
                    }
                    continue;
                }
                let mut first = card(notes[0], y);
                first.count = notes.len();
                y += first.h + GAP;
                out.push(first);
                for (i, b) in notes.iter().enumerate().take(STACK).skip(1) {
                    y += BEHIND;
                    out.push(Place { key: Key::Card(b.note.id), y: y - LEAST, w: WIDTH - i as f64 * NARROWER, h: LEAST, depth: i, count: 1 });
                    y += GAP;
                }
            }
        }
        if out.is_empty() {
            out.push(Place { key: Key::Empty, y: y + 30., w: WIDTH, h: LINE, depth: 0, count: 0 });
        }
        out
    }

    pub fn scroll_by(&mut self, by: f64, size: (f64, f64), top: f64) {
        let end = self.places(top, true).last().map_or(0., |p| p.y + p.h + PAD);
        self.scroll = (self.scroll + by).clamp(0., (end - size.1).max(0.));
    }

    fn part(&self, size: (f64, f64), top: f64, all: bool, at: (f64, f64)) -> Option<(Place, Part)> {
        let at = (at.0, at.1 + if all { self.scroll } else { 0. });
        let x = size.0 - PAD - WIDTH;
        self.places(top, all).into_iter().find_map(|p| {
            let r = rect(x + (WIDTH - p.w) / 2., p.y, p.w, p.h);
            let confirm = self.confirm.as_ref().is_some_and(|c| c.0 == p.key);
            let hover = self.hover.as_ref() == Some(&p.key);
            let part = match &p.key {
                Key::Card(id) => {
                    let options = self.list.iter().find(|b| b.note.id == *id).and_then(options).map(|(_, w)| action_place(r, w));
                    if p.depth == 0 && cross(r, if confirm { "Clear All" } else { "" }, 1.).has(at) {
                        Part::Cross
                    } else if hover && options.is_some_and(|o| o.has(at)) {
                        Part::Options
                    } else if r.has(at) {
                        Part::Body
                    } else {
                        return None;
                    }
                }
                Key::History | Key::Group(..) => {
                    let label = if p.key == Key::History { "Clear All" } else { "Clear" };
                    let end = heading_cross(r, if confirm { label } else { "" }, 1.);
                    if end.has(at) {
                        Part::Cross
                    } else if matches!(p.key, Key::Group(..)) && less(end, r).has(at) {
                        Part::Less
                    } else if r.has(at) {
                        Part::Body
                    } else {
                        return None;
                    }
                }
                Key::Empty => return None,
            };
            Some((p, part))
        })
    }

    /// The mouse is there, or nowhere. Returns whether something changes.
    pub fn point(&mut self, size: (f64, f64), top: f64, all: bool, at: Option<(f64, f64)>) -> bool {
        let part = at.and_then(|at| self.part(size, top, all, at));
        let hover = part.as_ref().map(|p| p.0.key.clone());
        // Over the cross of a closed group it says that all of them go.
        let stack = part.as_ref().filter(|(p, part)| p.count > 1 && p.depth == 0 && matches!(p.key, Key::Card(_)) && *part == Part::Cross).map(|p| p.0.key.clone());
        let confirm = match &self.confirm {
            Some((k @ (Key::History | Key::Group(..)), _)) if hover.as_ref() == Some(k) => Some(k.clone()),
            _ => stack,
        };
        let changes = hover != self.hover || confirm.as_ref() != self.confirm.as_ref().map(|c| &c.0);
        if confirm.as_ref() != self.confirm.as_ref().map(|c| &c.0) {
            self.confirm = confirm.map(|k| (k, Instant::now()));
        }
        if hover != self.hover {
            // The mouse gives a banner its whole time again (0x100188756).
            let now = Instant::now();
            for b in self.list.iter_mut().filter(|b| b.banner && !b.waiting && self.hover == Some(Key::Card(b.note.id))) {
                b.until = now + STAY;
            }
            self.hover = hover;
        }
        changes
    }

    /// The button goes down. True if it is on a card, which it can drag; what a click does there then waits until it is let go.
    pub fn grab(&mut self, size: (f64, f64), top: f64, all: bool, at: (f64, f64)) -> bool {
        if let Some((Place { key: Key::Card(id), .. }, Part::Body)) = self.part(size, top, all, at).filter(|(p, _)| p.count == 1 && p.depth == 0) {
            self.grab = Some(Grab { id, from: at, follows: false, last: (Instant::now(), 0.), speed: 0. });
        }
        self.grab.is_some()
    }
    /// The pointer moves with the button down. None if it isn't dragging.
    pub fn drag(&mut self, at: (f64, f64)) -> Option<bool> {
        let g = self.grab.as_mut()?;
        let x = at.0 - g.from.0;
        g.follows |= x.hypot(at.1 - g.from.1) >= 5.;
        let now = Instant::now();
        let time = (now - g.last.0).as_secs_f64();
        if time > 0. {
            (g.speed, g.last) = ((x - g.last.1) / time, (now, x));
        }
        if let Some(m) = self.motions.get_mut(&Key::Card(g.id)).filter(|_| g.follows) {
            m.away = Spring::new(x.max(-16.) / AWAY); // 0x1001896b3
        }
        Some(g.follows)
    }
    /// The button goes up: a click, or the card goes on to the right with the pointer's speed, or back if that was to the left (0x10018996c).
    pub fn let_go(&mut self, size: (f64, f64), top: f64, all: bool, at: (f64, f64)) -> Option<Click> {
        let g = self.grab.take()?;
        if !g.follows {
            return self.click(size, top, all, at);
        }
        let speed = if g.last.0.elapsed().as_secs_f64() > 0.1 { 0. } else { g.speed };
        let m = self.motions.get_mut(&Key::Card(g.id))?;
        if speed < 0. {
            m.away.physical(0., 1., 100., 100.);
            m.away.push(speed / 100.);
            m.back = true;
            return Some(Click::Redraw);
        }
        // The list's own spring, begun with that speed (0x100146026)
        list_spring(&mut m.away, 1.);
        m.away.push((speed / 100.).max(8.));
        m.fades = false;
        Some(Click::Drop(vec![g.id]))
    }

    pub fn click(&mut self, size: (f64, f64), top: f64, all: bool, at: (f64, f64)) -> Option<Click> {
        let (p, part) = self.part(size, top, all, at)?;
        let group = |id: u32| self.list.iter().find(|b| b.note.id == id).map(|b| (b.seen, b.note.app.clone()));
        let of = |(seen, app): &(bool, String)| self.list.iter().filter(|b| b.seen == *seen && b.note.app == *app).map(|b| b.note.id).collect();
        Some(match (p.key, part) {
            (Key::Card(id), Part::Cross) if p.count == 1 => Click::Drop(vec![id]),
            (Key::Card(id), Part::Cross) => Click::Drop(of(&group(id)?)),
            (Key::Card(id), Part::Options) => Click::Options(id),
            (Key::Card(id), _) if p.count > 1 || p.depth > 0 => {
                self.open_groups.insert(group(id)?);
                Click::Redraw
            }
            (Key::Card(id), _) => Click::Open(id),
            (Key::Group(seen, app), Part::Less) => {
                self.open_groups.remove(&(seen, app));
                Click::Redraw
            }
            (key, Part::Cross) => {
                if self.confirm.as_ref().is_none_or(|c| c.0 != key) {
                    self.confirm = Some((key, Instant::now()));
                    return Some(Click::Redraw);
                }
                self.confirm = None;
                Click::Drop(match key {
                    Key::Group(seen, app) => of(&(seen, app)),
                    _ => self.list.iter().filter(|b| b.seen).map(|b| b.note.id).collect(),
                })
            }
            _ => Click::Redraw,
        })
    }

    /// Moves everything to where it is now. Returns whether it has to go on.
    fn step(&mut self, places: &[Place], all: bool) -> bool {
        let now = Instant::now();
        let dt = self.drawn.replace(now).map_or(0., |t| (now - t).as_secs_f64());
        let still = all && self.motions.is_empty();
        for p in places {
            let arrives = matches!(p.key, Key::Card(id) if self.list.iter_mut().find(|b| b.note.id == id).is_some_and(|b| std::mem::take(&mut b.arrives)));
            let m = self.motions.entry(p.key.clone()).or_insert_with(|| if arrives { Motion::new(p, 1., 1.) } else { Motion::new(p, 0., if still { 1. } else { 0. }) });
            list_spring(&mut m.y, p.y);
            list_spring(&mut m.w, p.w);
            m.back &= !m.away.settled();
            if self.grab.as_ref().is_some_and(|g| g.follows && p.key == Key::Card(g.id)) {
                m.away = Spring::new(m.away.x); // where the pointer is
            } else if !m.back {
                list_spring(&mut m.away, 0.);
            }
            list_spring(&mut m.shown, 1.);
            list_spring(&mut m.front, if p.depth == 0 { 1. } else { 0. });
            m.hover.response(if self.hover.as_ref() == Some(&p.key) { 1. } else { 0. }, 0.5, 1.); // Animation.default
            (m.place, m.fades) = (p.clone(), true);
        }
        for (key, m) in &mut self.motions {
            if !places.iter().any(|p| p.key == *key) {
                if m.fades { list_spring(&mut m.shown, 0.) } else { list_spring(&mut m.away, 1.) }
            }
        }
        let mut moving = !self.open.settled() || self.confirm.as_ref().is_some_and(|c| c.1.elapsed().as_secs_f64() < CONFIRM);
        self.open.step(dt);
        self.open.rest();
        for m in self.motions.values_mut() {
            for s in m.all() {
                s.step(dt);
                s.rest();
                moving |= !s.settled();
            }
        }
        self.motions.retain(|k, m| places.iter().any(|p| p.key == *k) || !m.gone());
        self.ghosts.retain(|b| self.motions.contains_key(&Key::Card(b.note.id)));
        if !moving {
            self.drawn = None;
        }
        moving
    }

    pub fn scene(&mut self, icons: &mut Icons, look: Look, size: (f64, f64), top: f64, all: bool) -> Result<(Option<Scene>, bool), cairo::Error> {
        let places = self.places(top, all);
        let moving = self.step(&places, all);
        let (open, scroll) = if all { (self.open.x.clamp(0., 1.), self.scroll) } else { (1., 0.) };
        let slide = ((1. - open) * AWAY).round();
        let mut motions: Vec<(&Key, &Motion, Rect)> = self.motions.iter().map(|(k, m)| {
            let w = m.w.x.round();
            (k, m, rect((size.0 - PAD - WIDTH + (WIDTH - w) / 2. + m.away.x * AWAY + slide).round(), (m.y.x - scroll).round(), w, m.place.h))
        }).filter(|(_, _, r)| r.y < size.1 && r.y + r.h > 0. && r.x < size.0).collect();
        // The cards behind come first, then from the top down.
        motions.sort_by(|a, b| b.1.place.depth.cmp(&a.1.place.depth).then(a.2.y.total_cmp(&b.2.y)));
        let find = |id: u32| self.list.iter().chain(&self.ghosts).find(|b| b.note.id == id);
        icons.load(motions.iter().filter_map(|m| if let Key::Card(id) = m.0 { find(*id) } else { None }).map(|b| b.note.icon.as_str()));
        let Some(area) = motions.iter().map(|m| m.2.grown(24.)).reduce(Rect::union) else { return Ok((None, moving)) };
        let area = rect(area.x, area.y.max(0.), (size.0 - area.x).min(area.w), area.h.min(size.1));
        if area.w < 1. {
            return Ok((None, moving));
        }
        let (mut scene, c) = Scene::new(look, area)?;
        scene.alpha = open;
        for (key, m, r) in motions {
            let alpha = m.shown.x.clamp(0., 1.);
            let faded = alpha < 0.999;
            if faded {
                c.push_group();
            }
            let confirm = |label: &'static str| match &self.confirm {
                Some((k, since)) if k == key => (label, crate::layout::ease_in_out((since.elapsed().as_secs_f64() / CONFIRM).min(1.))),
                _ => ("", 0.),
            };
            match key {
                Key::Card(id) => {
                    // The glass comes out of nothing while a banner slides: _Glass.mix(with: .identity, by: 1 - bannerSlideProgress).
                    scene.glass_at(&c, r, RADIUS, Recipe::Notice, alpha * (1. - m.away.x).clamp(0., 1.));
                    scene.input.push(r.grown(8.));
                    let front = m.front.x.clamp(0., 1.);
                    if let Some(b) = find(*id).filter(|_| front > 0.01) {
                        c.push_group();
                        paint(&c, look, icons, b, r, m.hover.x.clamp(0., 1.));
                        c.pop_group_to_source()?;
                        c.paint_with_alpha(front)?;
                    }
                    if m.hover.x > 0.01 && m.place.depth == 0 {
                        let (label, t) = confirm("Clear All");
                        small_button(&mut scene, &c, look, cross(r, label, t), label, t, alpha * m.hover.x.clamp(0., 1.));
                    }
                }
                Key::Group(_, app) => {
                    draw::shadowed(&c, app, 16., "Semi-Bold", (r.x + 1., r.y + 18.))?;
                    let (label, t) = confirm("Clear");
                    let end = heading_cross(r, label, t);
                    small_button(&mut scene, &c, look, end, label, t, alpha);
                    small_button(&mut scene, &c, look, less(end, r), "Show less", 1., alpha);
                }
                Key::History => {
                    draw::shadowed(&c, "Notification Center", 18., "Semi-Bold", (r.x + 1., r.y + 16.))?;
                    let (label, t) = confirm("Clear All");
                    small_button(&mut scene, &c, look, heading_cross(r, label, t), label, t, alpha);
                }
                Key::Empty => {
                    let text = "No recent notifications";
                    draw::shadowed(&c, text, 14., "Semi-Bold", (r.x + (WIDTH - 8. - draw::measure(text, 14., "Semi-Bold")) / 2., r.y + 13.))?;
                }
            }
            if faded {
                c.pop_group_to_source()?;
                c.paint_with_alpha(alpha)?;
            }
        }
        Ok((Some(scene), moving))
    }
}

/// The round button at a card's corner, 20 in a frame of 24 that is 6 outside. It grows to the right for its label.
fn cross(r: Rect, label: &str, t: f64) -> Rect {
    rect(r.x - 6., r.y - 4., button_width(label, t), 20.)
}
fn heading_cross(r: Rect, label: &str, t: f64) -> Rect {
    let w = button_width(label, t);
    rect(r.x + r.w - w, r.y + (r.h - 20.) / 2., w, 20.)
}
fn less(cross: Rect, r: Rect) -> Rect {
    let w = draw::measure("Show less", 11., "").ceil() + 24.;
    rect(cross.x - 8. - w, r.y, w, 24.)
}
fn button_width(label: &str, t: f64) -> f64 {
    let full = if label.is_empty() { 20. } else { draw::measure(label, 11., "").ceil() + 20. };
    (20. + (full - 20.) * t).round()
}

/// A cross that turns into its label.
fn small_button(scene: &mut Scene, c: &Context, look: Look, r: Rect, label: &str, t: f64, alpha: f64) {
    scene.glass_at(c, r, r.h / 2., Recipe::Notice, alpha);
    scene.input.push(r);
    let ink = |a: f64| { let k = look.secondary(); (k.0, k.1, k.2, k.3 * a) };
    if t > 0. {
        let w = draw::measure(label, 11., "");
        draw::text(c, label, 11., "", (r.x + (r.w - w) / 2., r.y + r.h / 2. + 4.), None, ink(t * alpha));
    }
    if t < 1. {
        weighted(c, Symbol::Cross, r.x + r.w / 2., r.y + 10., 10., Weight::Semibold, ink((1. - t) * alpha));
    }
}

/// The name and width of the button that comes with the mouse: the only action, or a menu of all.
fn options(b: &Banner) -> Option<(&str, f64)> {
    let mut actions = b.note.actions.iter().filter(|a| a.0 != "default");
    let (first, more) = (actions.next()?, actions.next().is_some());
    let (label, least) = if more { ("Options", 80.) } else { (first.1.as_str(), 64.) };
    Some((label, (draw::measure(label, 12., "").ceil() + 16.).clamp(least, 160.)))
}
fn action_place(r: Rect, w: f64) -> Rect {
    rect(r.x + r.w - 10. - w, r.y + r.h - 10. - 22., w, 22.)
}

fn body(c: &Context, b: &Banner) -> Text {
    // One paragraph for Pango, which counts the lines of each.
    Text::new(c, &b.note.body.trim_end().replace('\n', "\u{2028}"), 13., "", Some(TEXT_WIDTH), MOST_LINES).pitch(LINE)
}

fn text_height(b: &Banner) -> f64 {
    let lines = ImageSurface::create(Format::ARgb32, 1, 1).and_then(|s| Context::new(&s)).map_or(0., |c| if b.note.body.is_empty() { 0. } else { body(&c, b).h });
    FIRST + lines.round() + if b.note.progress.is_some() { LINE } else { 0. } + LAST
}
fn height(b: &Banner) -> f64 {
    text_height(b).max(LEAST)
}

fn paint(c: &Context, look: Look, icons: &Icons, b: &Banner, r: Rect, hover: f64) {
    let sizes = if b.pictures.is_empty() { icons.get(&b.note.icon) } else { &b.pictures };
    let _ = c.save();
    // The Mac's icon is 39 with its margins, which leaves 32 for what is in it.
    let at = rect(r.x + ICON - 16., (r.y + r.h / 2. - 16.).round(), 32., 32.);
    draw::rounded(c, at, 7.);
    c.clip();
    draw::image(c, sizes, at, 1.);
    let _ = c.restore();
    let base = r.y + FIRST + ((r.h - text_height(b)) / 2.).max(0.);
    let age = Text::new(c, &age(b.when), 11., "", None, 1);
    // The middles of both first lines are on one line, half a point above the title's baseline here.
    age.show(c, r.x + WIDTH - 14. - age.w, base - 0.5, look.secondary());
    let title = if b.note.title.is_empty() { &b.note.app } else { &b.note.title };
    draw::text(c, title, 13., "Bold", (r.x + TEXT, base), Some(TEXT_WIDTH - if age.w > 0. { age.w + 10. } else { 0. }), look.label());
    let text = body(c, b);
    text.show(c, r.x + TEXT, base + LINE, look.label());
    if let Some(v) = b.note.progress {
        let y = base + if b.note.body.is_empty() { 0. } else { text.h } + LINE - 6.;
        crate::control::bar(c, rect(r.x + TEXT, y, TEXT_WIDTH, 4.), v, look.ink_track(), look.label());
    }
    if let Some((label, w)) = options(b).filter(|_| hover > 0.01) {
        let o = action_place(r, w);
        // NotificationRolloverButtonView takes the text away below its button, with a soft edge (0x10010aa61).
        let _ = c.save();
        c.set_operator(cairo::Operator::DestOut);
        let under = rect(o.x - 14., o.y - 14., o.w + 24., o.h + 24.);
        draw::fill(c, under, 10., (0., 0., 0., hover));
        draw::shadow(c, under, 10., 4., 0., hover);
        let _ = c.restore();
        let dim = |(r, g, b, a): draw::Rgba| (r, g, b, a * hover);
        draw::fill(c, o, 10., dim(look.quinary()));
        draw::centred(c, label, 12., "", o.x + o.w / 2., o.y + 15., o.w - 8., dim(look.label()));
    }
}

#[repr(C)]
#[derive(Default)]
struct Tm {
    numbers: [c_int; 9],
    offset: c_long,
    zone: Option<&'static u8>,
}
unsafe extern "C" {
    fn localtime_r(time: *const i64, out: *mut Tm) -> *mut Tm;
    fn strftime(to: *mut c_char, most: usize, format: *const c_char, tm: *const Tm) -> usize;
    fn setlocale(category: c_int, locale: *const c_char) -> *const c_char;
    fn tzset();
    fn nl_langinfo(item: c_int) -> *const c_char;
}

/// RelativeDateTransformer's text (0x100003ae8): nothing in the first minute.
fn age(when: SystemTime) -> String {
    let past = when.elapsed().map_or(0, |d| d.as_secs());
    if past < 3600 {
        return if past < 60 { String::new() } else { format!("{}m ago", past / 60) };
    }
    let (day, tm) = local(when);
    match local(SystemTime::now()).0 - day {
        0 => time(&tm),
        1 => format!("Yesterday, {}", time(&tm)),
        d @ 2..7 => format!("{d} days ago"),
        _ => format(&tm, c"%x"),
    }
}

/// Short date and time.
pub fn date(when: SystemTime) -> String {
    let tm = local(when).1;
    let time = time(&tm); // sets the locale
    format!("{}, {time}", format(&tm, c"%x"))
}

/// As strftime writes it in the user's language, in the time zone that is set now.
pub fn written(when: SystemTime, how: &str) -> String {
    // SAFETY: plain calls into the C library; the string is constant.
    unsafe {
        setlocale(2 /* LC_TIME */, c"".as_ptr());
        tzset();
    }
    format(&local(when).1, &std::ffi::CString::new(how).unwrap_or_default()).trim().into()
}

/// The day and the clock here.
fn local(t: SystemTime) -> (i64, Tm) {
    let t = t.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let mut tm = Tm::default();
    // SAFETY: both point to live values of the C library's types.
    unsafe { localtime_r(&t, &mut tm) };
    ((t + tm.offset as i64).div_euclid(86400), tm)
}

fn format(tm: &Tm, f: &std::ffi::CStr) -> String {
    let mut out = [0u8; 64];
    // SAFETY: strftime writes at most the buffer's length.
    let n = unsafe { strftime(out.as_mut_ptr().cast(), out.len(), f.as_ptr(), tm) };
    String::from_utf8_lossy(&out[..n]).into_owned()
}

/// With 12 or 24 hours as the locale has it.
fn time(tm: &Tm) -> String {
    const LC_TIME: c_int = 2;
    const T_FMT: c_int = 0x2002a;
    // SAFETY: constant strings; nl_langinfo's is only read here.
    let twelve = unsafe {
        setlocale(LC_TIME, c"".as_ptr());
        let t = std::ffi::CStr::from_ptr(nl_langinfo(T_FMT)).to_bytes();
        t.windows(2).any(|w| matches!(w, b"%r" | b"%I" | b"%l"))
    };
    format(tm, if twelve { c"%-I:%M %p" } else { c"%H:%M" })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup() {
        assert_eq!(plain("<b>a</b> &lt;b&gt; 1 < 2 <br/>x &amp;lt;"), "a <b> 1 < 2 \nx &lt;");
    }

    #[test]
    fn wrong_images_are_refused() {
        let image_of = |w: i32, h: i32, stride: i32, len: usize| image(&OwnedValue::try_from(Value::from((w, h, stride, true, 8i32, 4i32, vec![255u8; len]))).expect("value"));
        assert!(image_of(2, 2, 8, 16).is_some());
        assert!(image_of(2, 2, 8, 15).is_none());
        assert!(image_of(-1, 2, 8, 16).is_none());
        assert!(image_of(1 << 30, 1 << 30, 8, 16).is_none());
        assert!(image_of(4, 2, 4, 64).is_none());
    }

    fn note(id: u32, app: &str, transient: bool, timeout: u64) -> Note {
        Note { id, app: app.into(), icon: String::new(), image: None, title: "t".into(), body: String::new(), actions: vec![], critical: false, transient, timeout, progress: None, sound: false }
    }
    fn shown(n: &Notes) -> Vec<u32> {
        n.places(30., false).iter().map(|p| if let Key::Card(id) = p.key { id } else { 0 }).collect()
    }

    #[test]
    fn banners_wait_for_each_other_and_stay_in_the_list() {
        let mut n = Notes::default();
        n.add(note(1, "a", false, 5000), true);
        assert!(n.next_change().is_some_and(|t| t > Duration::from_secs(4)));
        n.add(note(2, "a", true, 5000), true);
        // The second one waits until the first one had its second.
        assert_eq!(shown(&n), [1]);
        assert!(n.next_change().is_some_and(|t| t <= HURRY));
        n.add(note(3, "a", false, 0), true);
        assert_eq!(shown(&n), [3, 1]);
        n.list.iter_mut().find(|b| b.note.id == 1).expect("1").until = Instant::now();
        assert!(n.expire().is_empty());
        assert_eq!(shown(&n), [3, 2]);
        n.list.iter_mut().find(|b| b.note.id == 2).expect("2").until = Instant::now();
        assert_eq!(n.expire(), [2]);
        assert_eq!((shown(&n), n.list.len()), (vec![3], 2));
    }

    #[test]
    fn a_card_is_dragged_away_or_comes_back() {
        let (size, top) = ((1920., 1080.), 30.);
        let mut n = Notes::default();
        n.add(note(1, "a", false, 0), false);
        let p = n.places(top, true)[0].clone();
        n.motions.insert(p.key.clone(), Motion::new(&p, 0., 1.));
        let at = (size.0 - 100., p.y + 20.);
        assert!(n.grab(size, top, true, at));
        assert_eq!(n.drag((at.0 + 3., at.1)), Some(false), "still a click");
        n.drag((at.0 - 60., at.1));
        assert_eq!(n.motions[&p.key].away.x, -16. / AWAY);
        assert!(matches!(n.let_go(size, top, true, at), Some(Click::Redraw)) && n.motions[&p.key].back, "to the left: back");
        assert!(n.grab(size, top, true, at));
        n.drag((at.0 + 50., at.1));
        std::thread::sleep(Duration::from_millis(2));
        n.drag((at.0 + 94., at.1));
        assert!(matches!(n.let_go(size, top, true, at), Some(Click::Drop(ids)) if ids == [1]));
        let m = n.motions.get_mut(&p.key).unwrap();
        let before = m.away.x;
        m.away.step(0.03);
        assert!(before == 0.25 && m.away.x > 0.4, "{}", m.away.x);
    }

    #[test]
    fn list_as_measured_on_the_mac() {
        // As on the Mac: six of one application, then four older ones.
        let mut n = Notes::default();
        (1..=4).for_each(|i| n.add(note(i, "s", false, 5000), false));
        n.open();
        n.shut();
        (5..=10).for_each(|i| n.add(note(i, "s", false, 5000), false));
        let places = |n: &Notes| n.places(30., true).iter().map(|p| (p.y, p.w)).collect::<Vec<_>>();
        let first = places(&n);
        assert_eq!(first[..3], [(46., 344.), (109. + 2. - 57., 324.), (117. + 2. - 57., 304.)]);
        assert_eq!(first[3..5], [(135., 344.), (163., 344.)]);
        n.open_groups.insert((false, "s".into()));
        let open = places(&n);
        assert_eq!(open[..3], [(47., 344.), (78., 344.), (141., 344.)]);
        assert_eq!(open[7].0, 78. + 6. * 63. + 16. + 10.);
    }
}
