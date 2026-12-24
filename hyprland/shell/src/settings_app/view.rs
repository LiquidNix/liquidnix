//! The window: System Settings' places and colours, read from SwiftUI itself, and what is under the mouse.
//! Everything is counted from the window's upper left corner in points.
use super::screens::Screen;
use crate::{draw::{self, Look, Rect, Rgba, rect}, motion::{Grip, Spring}, field::Field, panes::{self, Act, Control, Ends, PANES, Pane, Row, Section}, system::System, window::{Pressed, Wish}, settings, shortcuts};
use cairo::{Context, ImageSurface};
use serde_json::{Value, json};
use std::{cell::{Cell, RefCell}, collections::HashMap, rc::Rc, time::{Duration, Instant}};

pub const WIDTH: f64 = 723.;
pub const HEIGHT: f64 = 582.;
const SIDEBAR: Rect = Rect { x: 8., y: 8., w: 215., h: 0. };
const CARD: (f64, f64) = (243., 460.);
const RIGHT: f64 = CARD.0 + CARD.1 - 10.;
/// Of the toolbar, which the panes scroll under.
const TOP: f64 = 52.;
const SEARCH: Rect = Rect { x: 18., y: 61., w: 195., h: 28. };
const LIST: f64 = 98.;
const LINE: f64 = 32.;
const BACK: Rect = Rect { x: 233., y: 8., w: 35., h: 36. };
const FORWARD: Rect = Rect { x: 268., y: 8., w: 35., h: 36. };
/// What the switch does after 0.3 s: the rest of the way at once.
const SNAP: f64 = 0.3;

#[derive(Clone, Debug, PartialEq)]
pub enum Hit {
    Close,
    Minimize,
    Zoom,
    Search,
    Clear,
    Back,
    Forward,
    Pane(&'static str),
    /// A button of the question over the window.
    Answer(usize),
    /// Section, row, and which part of a row with several.
    Control(usize, usize, usize),
    /// A row that can be dragged somewhere else.
    Line(usize, usize),
    Toolbar,
}

/// What main.rs has to do.
#[derive(Debug, PartialEq)]
pub enum Effect {
    Act(Act),
    /// Labels with what each does, which one counts now, and where its text is.
    Popup(Vec<(String, Act)>, usize, (f64, f64)),
    Close,
    Minimize,
    Zoom,
}

fn set(all: Vec<(&'static str, Value)>) -> Effect {
    Effect::Act(Act::Set(all))
}

pub struct View {
    pub look: Look,
    pub active: bool,
    pub height: f64,
    pub pane: String,
    past: Vec<String>,
    future: Vec<String>,
    /// The computer, as it was last read.
    pub now: System,
    /// The text that is being edited, and by what name.
    entry: Option<(&'static str, Field)>,
    sections: Vec<Section>,
    /// Of all rows' settings, once for each change.
    values: HashMap<&'static str, Value>,
    trackpad: bool,
    scroll: f64,
    pub search: String,
    typing: bool,
    pub hover: Option<Hit>,
    pressed: Option<Hit>,
    /// The shortcut that waits for its new keys, and why the last ones were not taken.
    pub recording: Option<(&'static str, bool)>,
    /// The shortcut that was clicked once.
    clicked: Option<(&'static str, Instant)>,
    /// The question over the window, and its button that is pressed.
    pub asked: Option<panes::Question>,
    answer: Option<usize>,
    /// What a slider of the computer was set to, until it has been read again.
    levels: HashMap<&'static str, (f64, Instant)>,
    /// A slider in the hand: its row and value.
    sliding: Option<(usize, usize, f64)>,
    /// A row in the hand: which, where it was taken, where the mouse is.
    lifted: Option<(usize, usize, (f64, f64), (f64, f64))>,
    /// A display in the hand: its row and number, where it was taken, where the mouse is.
    carried: Option<(usize, usize, usize, (f64, f64), (f64, f64))>,
    switches: HashMap<String, (Spring, f64)>,
    held: Grip,
    /// The held knob in the last picture, and how much glass it is.
    glass: Cell<Option<(Rect, f64)>>,
    drawn: Option<Instant>,
    pub icons: Option<crate::apps::Icons>,
    /// Icons that are not there yet, and those that were asked for before.
    pub wanted: Vec<String>,
    sought: std::collections::HashSet<String>,

    /// How far the list on the left is scrolled.
    side: f64,
    /// When the insertion point changes.
    blinks: Option<Duration>,
}

struct Place {
    section: usize,
    row: usize,
    at: Rect,
}

fn truth(v: &Value) -> bool {
    v.as_bool().unwrap_or_else(|| v.as_f64().is_some_and(|n| n != 0.))
}
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Bool(_), _) | (_, Value::Bool(_)) if !a.is_string() && !b.is_string() => truth(a) == truth(b),
        _ => a == b || a.as_f64().is_some_and(|a| b.as_f64() == Some(a)),
    }
}

/// Wallpaper.appex, 0x10001459a: pictures of 78 by 48.75, 10 apart. 0x10003c75e: the large one is 160 by 100, 10 from the form.
const TILE: (f64, f64) = (78., 48.75);
const BETWEEN: f64 = 10.;
/// A table in a card: its titles, and each line. The second column starts at .5 of its width.
const HEAD: f64 = 28.;
const LINES: f64 = 24.;
/// With icons in the lines they are higher.
fn pitch(all: &[panes::Line]) -> f64 {
    if all.iter().any(|l| l.icon.is_some()) { 40. } else { LINES }
}
/// StorageUI 0x7ffd1a8b3520.
const GAUGE: f64 = 21.;
/// The system's own colours, light and dark. Which part of a disk has which is ours: the Mac's names differ.
fn part_colour(name: &str, dark: bool) -> draw::Rgba {
    let (light, night) = match name {
        "Applications" => ((1., 0.2196, 0.2353), (1., 0.2588, 0.2706)),
        "Documents" => ((1., 0.5529, 0.1569), (1., 0.5725, 0.1882)),
        "Photos" => ((1., 0.8, 0.), (1., 0.8392, 0.)),
        "Music" => ((1., 0.1765, 0.3333), (1., 0.2157, 0.3725)),
        "Movies" => ((0.7961, 0.1882, 0.8784), (0.8588, 0.2039, 0.949)),
        "Caches" => ((0., 0.7647, 0.8157), (0., 0.8235, 0.8784)),
        "Trash" => ((0.2039, 0.7804, 0.349), (0.1882, 0.8196, 0.3451)),
        _ => ((0.5569, 0.5569, 0.5765), (0.5961, 0.5961, 0.6157)),
    };
    let (r, g, b) = if dark { night } else { light };
    (r, g, b, 1.)
}
const SECOND: f64 = 239.;
const SIDE: (f64, f64) = (160., 100.);
/// Its card is that much narrower, from the left.
fn beside(s: &Section) -> f64 {
    if s.side.is_some() { SIDE.0 + BETWEEN } else { 0. }
}

/// A footer's, 14 high each.
fn foot_lines(text: &str) -> f64 {
    (draw::width(text, 11., "") / (CARD.1 - 24.)).ceil().clamp(1., 4.)
}
/// The text under a heading, which may need two lines of Font.subheadline (14 high).
fn about_height(text: &str) -> f64 {
    match draw::width(text, 11., "") { 0. => 0., w if w <= CARD.1 - 20. => 16., _ => 30. }
}

impl View {
    pub fn new(pane: &str, look: Look, now: System) -> Self {
        let pane = if panes::exists(pane) { pane } else { "appearance" }.to_string();
        let mut v = Self {
            look, active: true, height: HEIGHT, pane, now, entry: None, past: vec![], future: vec![], sections: vec![], values: HashMap::new(), trackpad: panes::has_trackpad(),
            scroll: 0., search: String::new(), typing: false, hover: None, pressed: None, recording: None, clicked: None, asked: None, answer: None, levels: HashMap::new(), sliding: None, carried: None, lifted: None, switches: HashMap::new(), held: Grip::new(), glass: Cell::new(None), drawn: None, side: 0., icons: None, wanted: vec![], sought: Default::default(), blinks: None,
        };
        v.refresh();
        v.begin();
        v.reveal();
        v
    }
    /// Typing goes to the first field at once.
    fn begin(&mut self) {
        if self.pane == "users:new" {
            self.entry = Some(("new-name", Field::new("", false).plain()));
        }
    }
    fn typed(&self, id: &str) -> Option<(String, bool)> {
        self.sections.iter().flat_map(|s| &s.rows).find_map(|r| match &r.control {
            Control::Entry(i, words, secret, _) if *i == id => Some((words.clone(), *secret)),
            _ => None,
        })
    }
    /// One field filled in another one. If that one is being edited already, but nothing was typed yet, it takes the new words.
    pub fn renew(&mut self) {
        let old = self.entry.as_ref().and_then(|e| self.typed(e.0));
        self.refresh();
        if let (Some((id, field)), Some((old, _))) = (&self.entry, old) && field.text() == old
            && let Some((new, secret)) = self.typed(id) && new != old {
            self.entry = Some((id, Field::new(&new, secret).plain()));
        }
    }
    /// After any setting changed.
    pub fn refresh(&mut self) {
        self.sections = panes::sections(&self.pane, &self.now);
        self.values.clear();
        for r in self.sections.iter().flat_map(|s| &s.rows) {
            if let Control::Switch(k) | Control::Slider { key: k, .. } | Control::Popup(k, _) | Control::Pictures(k, _) = &r.control {
                self.values.insert(k, panes::value(k));
            }
        }
        self.scroll = self.scroll.min(self.most());
    }
    pub fn open(&mut self, pane: &str) {
        if pane != self.pane {
            self.past.push(std::mem::take(&mut self.pane));
            self.future.clear();
            self.show(pane.into());
        }
    }
    pub fn swap(&mut self, pane: String) {
        let at = self.scroll;
        self.show(pane);
        self.scroll = at.min(self.most());
    }
    fn show(&mut self, pane: String) {
        self.pane = pane;
        self.entry = None;
        self.recording = None;
        self.scroll = 0.;
        self.switches.clear();
        self.refresh();
        self.reveal();
        self.begin();
    }
    fn value(&self, key: &str) -> &Value {
        self.values.get(key).unwrap_or(&Value::Null)
    }

    // ---- places ----

    /// Groups of the list on the left, with what the search leaves.
    fn list(&self) -> Vec<Vec<&'static Pane>> {
        let wanted = self.search.to_lowercase();
        let in_row = |r: &Row| r.title.to_lowercase().contains(&wanted) || matches!(&r.control, Control::Popup(_, all) if all.iter().any(|c| c.0.to_lowercase().contains(&wanted)));
        let has = |p: &Pane| {
            wanted.is_empty() || p.title.to_lowercase().contains(&wanted)
                || std::iter::once(p.id).chain(panes::inner(p.id)).any(|id| panes::sections(id, &self.now).iter().any(|s| s.title.to_lowercase().contains(&wanted) || s.rows.iter().any(in_row)))
        };
        PANES.iter().map(|g| g.iter().filter(|p| (p.id != "trackpad" || self.trackpad) && has(p)).collect::<Vec<_>>()).filter(|g| !g.is_empty()).collect()
    }
    fn lines(&self) -> Vec<(&'static Pane, f64)> {
        let mut y = LIST;
        let mut all = vec![];
        for g in self.list() {
            for p in g {
                all.push((p, y));
                y += LINE;
            }
            y += 13.;
        }
        all
    }
    /// The lines of the small text under a title, which breaks before a switch.
    fn below_lines(r: &Row) -> i32 {
        let left = r.icon.as_ref().map_or(0., |i| i.1 + 10.);
        (draw::width(&r.below, 11., "") / (CARD.1 - 20. - 46. - left)).ceil().clamp(1., 4.) as i32
    }
    fn tall(r: &Row) -> f64 {
        let more = if matches!(r.control, Control::Switch(_) | Control::Turn(..)) { (Self::below_lines(r) - 1) as f64 * 14. } else { 0. };
        more + match &r.control {
            Control::Hero(_, small) => 20. + 128. + 2. + 32. + if small.is_empty() { 0. } else { 2. + 14. },
            Control::Screens(_, _, moves) => if *moves { 300. } else { 150. },
            Control::Sizes(..) => 85.,
            Control::Pair(..) => 56.,
            Control::Tiles(all, _) => {
                let lines = all.len().div_ceil(Self::across()) as f64;
                2. + lines * TILE.1 + (lines - 1.) * BETWEEN + 2.
            }
            // As measured on a Mac
            Control::Segments(..) => 44.,
            Control::Table(_, all, _) => HEAD + all.len() as f64 * pitch(all),
            Control::PlusMinus(..) => 24.,
            Control::Pick(..) => 36.,
            Control::Gauge(parts, _) => 10. + GAUGE + 8. + Self::legend(parts, 0., 0.).last().map_or(0., |l| l.2 + 13.) + 10.,
            Control::Level(_, Ends::Speakers, ..) => 38.,
            Control::Level(..) => 37.,
            Control::Check(..) => 36.,
            Control::Thing(t) if t.status.is_some() => 60.,
            Control::Thing(_) if r.icon.is_some() => 52.,
            Control::Thing(_) => 36.,
            Control::Buttons(_) if r.title.is_empty() => 34.,
            Control::Buttons(_) if r.below.is_empty() => 44.,
            _ if r.icon.as_ref().is_some_and(|i| i.1 > 20.) => 52.,
            Control::Fact(_) | Control::Link(..) | Control::Entry(..) | Control::Choice(..) | Control::Buttons(_) if !r.below.is_empty() => 52.,
            Control::Fact(words) => 36. + 16. * words.matches('\n').count() as f64,
            Control::Link(..) | Control::Entry(..) => 36.,
            Control::Choice(..) => 37.,
            Control::Turn(..) if !r.below.is_empty() => 51.,
            Control::Turn(..) => 36.,
            Control::Buttons(_) => 52.,
            Control::Switch(_) | Control::Place(..) | Control::Tray(_) | Control::Shortcut(_) | Control::Before(..) if !r.below.is_empty() => 51.,
            Control::Switch(_) | Control::Tray(_) | Control::Shortcut(_) | Control::Before(..) => 36.,
            Control::Slider { marks: 0, .. } => 38.,
            Control::Popup(..) | Control::Slider { .. } | Control::Place(..) => 37.,
            Control::Pictures(..) => 10. + 51. + 1. + 14. + 10.,
            Control::Accent => 98.,
            Control::Reset(_) => 44.,
        }
    }
    fn across() -> usize {
        ((CARD.1 + BETWEEN) / (TILE.0 + BETWEEN)) as usize
    }
    fn tile(i: usize, at: Rect) -> Rect {
        let (row, column) = (i / Self::across(), i % Self::across());
        rect(at.x + 2. + column as f64 * (TILE.0 + BETWEEN), at.y + 2. + row as f64 * (TILE.1 + BETWEEN), TILE.0, TILE.1)
    }
    /// Cards with their sections, where the rows are, and the end of it all, without the scrolling.
    fn layout(&self) -> (Vec<(usize, Rect)>, Vec<Place>, f64) {
        let (mut y, mut cards, mut rows) = (TOP + 20., vec![], vec![]);
        for (n, s) in self.sections.iter().enumerate() {
            if n > 0 {
                y += if s.title.is_empty() { 10. } else { 30. };
            }
            if !s.title.is_empty() {
                y += 16. + about_height(&s.about) + 10.;
            }
            let top = y;
            for (i, r) in s.rows.iter().enumerate() {
                let h = Self::tall(r);
                rows.push(Place { section: n, row: i, at: rect(CARD.0 + beside(s), y, CARD.1 - beside(s), h) });
                y += h + if i + 1 < s.rows.len() && !s.bare { 1. } else { 0. };
            }
            if s.rows.is_empty() {
                y += 36.;
            }
            cards.push((n, rect(CARD.0 + beside(s), top, CARD.1 - beside(s), y - top)));
            if s.side.is_some() {
                y = y.max(top + SIDE.1);
            }
            if !s.footer.is_empty() {
                y += 10. + 14. * foot_lines(&s.footer);
            }
        }
        (cards, rows, y + 20.)
    }
    fn most(&self) -> f64 {
        (self.layout().2 - self.height).max(0.)
    }
    fn track(r: &Row, at: Rect) -> Option<Rect> {
        if let Control::Level(_, Ends::Speakers, ..) = &r.control {
            return Some(rect(RIGHT - 221., at.y + 12., 196., 16.));
        }
        let ends = match &r.control { Control::Slider { ends, .. } => ends, Control::Level(_, Ends::Words(low, high), ..) => &(*low, *high), _ => return None };
        // The labels are 4 from the slider, which ends where the row does. A slider without them takes 238
        let (low, high) = (draw::width(ends.0, 11., "").ceil(), draw::width(ends.1, 11., "").ceil());
        Some(rect(RIGHT - 238. + low + 4., at.y + 12. + if at.h == 37. { -1. } else { 0. }, 238. - low - high - 8., 16.))
    }
    fn pictures(n: usize, i: usize, at: Rect) -> Rect {
        rect(RIGHT - (n - i) as f64 * 74. - (n - i - 1) as f64 * 8., at.y + 10., 74., 51.)
    }
    fn dot(i: usize, at: Rect) -> (f64, f64) {
        // Frames of 32, 12 apart, in the middle of the row
        (at.x + at.w / 2. + (i as f64 - (draw::ACCENTS.len() - 1) as f64 / 2.) * 44., at.y + 50.)
    }
    fn popup(&self, r: &Row) -> Option<(Vec<(String, Act)>, usize)> {
        match &r.control {
            Control::Popup(key, choices) => {
                let now = self.value(key);
                let at = choices.iter().position(|c| same(&c.1, now)).unwrap_or(usize::MAX);
                Some((choices.iter().map(|(l, v)| (l.clone(), Act::Set(vec![(*key, v.clone())]))).collect(), at))
            }
            Control::Place(name, here) => {
                let mut all: Vec<_> = panes::PLACES.iter().map(|(key, l)| (l.to_string(), Act::Set(if Some(*key) == *here { vec![] } else { panes::put(name, Some((key, usize::MAX))) }))).collect();
                all.push(("Don’t Show in Menu Bar".into(), Act::Set(panes::put(name, None))));
                Some((all, here.and_then(|h| panes::PLACES.iter().position(|p| p.0 == h)).unwrap_or(3)))
            }
            Control::Choice(all, now) => Some((all.clone(), now.unwrap_or(usize::MAX))),
            _ => None,
        }
    }
    /// The buttons of a row, from left to right.
    fn buttons(all: &[(String, Act)], at: Rect) -> Vec<Rect> {
        let mut x = RIGHT;
        let mut places: Vec<Rect> = all.iter().rev().map(|(t, _)| {
            let w = draw::width(t, 13., "").ceil() + 24.;
            x -= w + 8.;
            rect(x + 8., at.y + ((at.h - 24.) / 2.).floor(), w, 24.)
        }).collect();
        places.reverse();
        places
    }
    /// Its button, and the round one or the arrow, from measured rows.
    fn thing(t: &panes::Thing, at: Rect) -> (Option<Rect>, Option<Rect>) {
        let middle = at.y + (at.h / 2.).floor();
        let round = (!t.menu.is_empty() || t.info.is_some()).then(|| rect(RIGHT - 15., middle - 7., 15., 15.));
        let mut x = RIGHT - if round.is_some() || t.open.is_some() { 23. } else { 0. };
        if !t.shown {
            // Before the lock and the waves
            x -= if t.waves.is_some() { 25. } else { 0. } + if t.locked { 17. } else { 0. };
        }
        let button = t.button.as_ref().map(|(name, _)| {
            let w = draw::width(name, 13., "").ceil() + 24.;
            rect(x - w, middle - 12., w, 24.)
        });
        (button, round)
    }
    /// Where the displays are drawn, and how small. They take .6 of the place when they can be moved, so there is room around them.
    fn screens(all: &[Screen], moves: bool, at: Rect) -> (Vec<Rect>, f64) {
        let shown = || all.iter().filter(|s| s.mirrors.is_none());
        let right = shown().map(|s| s.at.0 + s.points().0).max().unwrap_or(1) as f64;
        let below = shown().map(|s| s.at.1 + s.points().1).max().unwrap_or(1) as f64;
        let room = if moves { (at.w * 0.6, at.h * 0.6) } else { (at.w - 40., at.h - 44.) };
        let k = (room.0 / right).min(room.1 / below);
        let (x, y) = (at.x + (at.w - right * k) / 2., at.y + (at.h - below * k) / 2. - if moves { 0. } else { 8. });
        // One that shows another lies on it, a little beside
        let home = |s: &Screen| s.mirrors.as_ref().and_then(|m| all.iter().find(|o| &o.name == m)).map_or((s.at, 0.), |o| (o.at, 8.));
        (all.iter().map(|s| {
            let ((sx, sy), off) = home(s);
            rect((x + sx as f64 * k + off).round(), (y + sy as f64 * k + off).round(), (s.points().0 as f64 * k - 2.).round(), (s.points().1 as f64 * k - 2.).round())
        }).collect(), k)
    }
    /// ResolutionModuleView, 0x1000b3260: columns of 75 with a picture of 50.
    fn size(i: usize, of: usize, at: Rect) -> Rect {
        rect(at.x + (at.w - of as f64 * 75.) / 2. + i as f64 * 75., at.y + 10., 75., 65.)
    }
    fn segment(i: usize, of: usize, at: Rect) -> Rect {
        let w = (at.w - 20.) / of as f64;
        rect(at.x + 10. + i as f64 * w, at.y + 10., w, 24.)
    }
    fn line(i: usize, at: Rect, all: &[panes::Line]) -> Rect {
        rect(at.x, at.y + HEAD + i as f64 * pitch(all), at.w, pitch(all))
    }
    /// The names under a disk's gauge: which part, and where its dot begins. StorageGaugeLegendLayout puts them 10 apart both ways and breaks the line.
    fn legend(parts: &[(&'static str, u64)], x: f64, y: f64) -> Vec<(usize, f64, f64)> {
        let (mut at, mut out) = ((0., 0.), vec![]);
        for (i, (name, _)) in parts.iter().enumerate() {
            let w = 8. + 4. + draw::width(name, 10., "").ceil();
            if at.0 > 0. && at.0 + w > CARD.1 - 20. {
                at = (0., at.1 + 13. + 10.);
            }
            out.push((i, x + at.0, y + at.1));
            at.0 += w + 10.;
        }
        out
    }
    /// The question in the middle of the window, and its buttons.
    fn sheet(&self, q: &panes::Question) -> (Rect, Vec<Rect>, f64) {
        let title = crate::controls::label_height(&q.title, 13., "Bold", 220.);
        let text = if q.text.is_empty() { 0. } else { 10. + crate::controls::label_height(&Self::question_text(q), 13., "", 220.) };
        let count = if q.act.is_some() { 2. } else { 1. };
        let h = 20. + title + text + 16. + count * 34. - 6. + 16.;
        let r = rect(((WIDTH - 260.) / 2.).floor(), ((self.height - h) / 2.).floor(), 260., h);
        (r, (0..count as usize).map(|i| rect(r.x + 16., r.y + 20. + title + text + 16. + i as f64 * 34., 228., 28.)).collect(), title)
    }
    fn question_text(q: &panes::Question) -> String {
        let Some(left) = q.ends.map(|e| e.saturating_duration_since(Instant::now()).as_secs_f64().ceil() as u64) else { return q.text.clone() };
        format!("{}\n\nWill automatically revert in {left} second{}.", q.text, if left == 1 { "" } else { "s" })
    }
    pub fn ask(&mut self, q: panes::Question) {
        (self.asked, self.answer, self.hover, self.pressed) = (Some(q), None, None, None);
        self.typing = false;
    }
    /// Return and Escape answer. None: there is no question.
    pub fn answer_key(&mut self, key: &crate::keys::Key) -> Option<Option<Effect>> {
        self.asked.as_ref()?;
        Some(match key {
            crate::keys::Key::Return => self.answered(0),
            crate::keys::Key::Escape if self.asked.as_ref().is_some_and(|q| q.no.is_some()) => self.answered(0),
            crate::keys::Key::Escape => {
                self.asked = None;
                None
            }
            _ => None,
        })
    }
    fn answered(&mut self, i: usize) -> Option<Effect> {
        let q = self.asked.take()?;
        if i == 0 { q.act } else { q.no.map(|n| n.1) }.map(Effect::Act)
    }
    /// Where the text of an entry is.
    fn entry_place(r: &Row, at: Rect) -> Rect {
        let x = at.x + 10. + draw::width(&r.title, 13., "").ceil() + 8.;
        rect(x, at.y + 10., RIGHT - x, 16.)
    }
    fn words(&self, r: &Row) -> String {
        match (self.popup(r), &r.control) {
            (Some((all, at)), _) if at < all.len() => all[at].0.clone(),
            (Some(_), Control::Popup(key, _)) => match self.value(key) {
                Value::String(s) if !s.is_empty() => s.clone(),
                _ => "Set in Hyprland".into(),
            },
            _ => String::new(),
        }
    }

    pub fn at(&self, p: (f64, f64)) -> Option<Hit> {
        if let Some(q) = &self.asked {
            return self.sheet(q).1.iter().position(|b| b.has(p)).map(Hit::Answer).or((p.1 < TOP).then_some(Hit::Toolbar));
        }
        for (i, h) in [Hit::Close, Hit::Minimize, Hit::Zoom].into_iter().enumerate() {
            if rect(18. + 23. * i as f64, 18., 16., 16.).has(p) {
                return Some(h);
            }
        }
        if !self.search.is_empty() && rect(SEARCH.x + SEARCH.w - 26., SEARCH.y, 26., SEARCH.h).has(p) {
            return Some(Hit::Clear);
        }
        if SEARCH.has(p) {
            return Some(Hit::Search);
        }
        if BACK.has(p) {
            return Some(Hit::Back);
        }
        if FORWARD.has(p) {
            return Some(Hit::Forward);
        }
        if p.1 < TOP {
            return Some(Hit::Toolbar);
        }
        if p.0 < SIDEBAR.x + SIDEBAR.w {
            let p = (p.0, p.1 + if p.1 > LIST - 6. { self.side } else { -1e4 });
            return self.lines().into_iter().find(|(_, y)| rect(18., *y, 195., LINE).has(p)).map(|(p, _)| Hit::Pane(p.id));
        }
        let q = (p.0, p.1 + self.scroll);
        let place = self.layout().1.into_iter().find(|r| r.at.has(q))?;
        let r = &self.sections[place.section].rows[place.row];
        let (at, on) = (place.at, |part| Some(Hit::Control(place.section, place.row, part)));
        let hit = match &r.control {
            Control::Switch(_) | Control::Tray(_) | Control::Turn(..) if rect(RIGHT - 36., at.y + 10., 36., 16.).grown(3.).has(q) => on(0),
            Control::Slider { .. } | Control::Level(..) if Self::track(r, at).is_some_and(|t| t.grown(2.).has(q)) => on(0),
            Control::Check(..) if rect(at.x + 10., at.y + 10., crate::controls::checkbox_width(&r.title), 16.).has(q) => on(0),
            Control::Thing(t) => {
                let (button, round) = Self::thing(t, at);
                if t.open.is_some() || button.is_some_and(|b| b.has(q)) { on(0) } else if round.is_some_and(|b| b.grown(4.).has(q)) { on(1) } else { Some(Hit::Line(place.section, place.row)) }
            }
            Control::Segments(all, _) => (0..all.len()).find(|&i| Self::segment(i, all.len(), at).has(q)).and_then(on),
            Control::Table(_, all, _) => (0..all.len()).find(|&i| Self::line(i, at, all).has(q)).and_then(on),
            Control::PlusMinus(..) => [rect(at.x, at.y, 24., 24.), rect(at.x + 25., at.y, 24., 24.)].iter().position(|b| b.has(q)).and_then(on),
            Control::Pick(..) => on(0),
            Control::Link(..) => on(0),
            Control::Entry(..) if Self::entry_place(r, at).grown(4.).has(q) => on(0),
            Control::Buttons(all) => Self::buttons(all, at).iter().position(|b| b.has(q)).and_then(on),
            Control::Popup(..) | Control::Place(..) | Control::Choice(..) if rect(RIGHT - 48. - draw::width(&self.words(r), 13., ""), at.y + 6., 48. + draw::width(&self.words(r), 13., ""), 24.).has(q) => on(0),
            Control::Pictures(_, all) => (0..all.len()).find(|&i| { let t = Self::pictures(all.len(), i, at); rect(t.x, t.y, t.w, t.h + 15.).has(q) }).and_then(on),
            Control::Screens(all, _, moves) => Self::screens(all, *moves, at).0.iter().rposition(|b| b.has(q)).and_then(on),
            Control::Sizes(all, ..) => (0..all.len()).find(|&i| Self::size(i, all.len(), at).has(q)).and_then(on),
            Control::Tiles(all, _) => (0..all.len()).find(|&i| Self::tile(i, at).has(q)).and_then(on),
            Control::Pair(..) => (0..2).find(|&i| Self::pair(i, at).grown(4.).has(q)).and_then(on),
            Control::Accent => (0..draw::ACCENTS.len()).find(|&i| { let c = Self::dot(i, at); (c.0 - q.0).hypot(c.1 - q.1) <= 12. }).and_then(on),
            Control::Shortcut(_) | Control::Before(..) if rect(at.x + 10., at.y + 10., 16., 16.).grown(3.).has(q) => on(1),
            Control::Shortcut(id) if self.field(id, at).grown(3.).has(q) => on(0),
            Control::Reset(_) if Self::button(&r.title, at).has(q) => on(0),
            _ => None,
        };
        hit.or(matches!(r.control, Control::Place(..) | Control::Tray(_)).then_some(Hit::Line(place.section, place.row)))
    }
    /// What stands in a shortcut's place, and whether that is quiet.
    fn keys(&self, id: &str) -> (String, bool) {
        match self.recording {
            Some((r, false)) if r == id => ("Press the new keys".into(), true),
            Some((r, true)) if r == id => ("With Control, Option or Meta".into(), true),
            _ => match shortcuts::words(&shortcuts::key(id)) { w if w.is_empty() => ("none".into(), true), w => (w, false) },
        }
    }
    fn field(&self, id: &str, at: Rect) -> Rect {
        let (words, quiet) = self.keys(id);
        let w = draw::width(&words, if quiet { 10. } else { 13. }, "").ceil() + 16.;
        rect(RIGHT + 8. - w, at.y + 6., w, 24.)
    }
    /// A key while a shortcut waits: its name and the modifiers of keys::Keys; no name for Meta alone.
    pub fn record(&mut self, name: Option<&str>, down: u32) -> Option<Effect> {
        let (id, _) = self.recording?;
        let [shift, control, option, meta] = [1, 4, 8, 64].map(|m| down & m != 0);
        let new = match name {
            Some("Escape") if down & 0x4d == 0 => {
                self.recording = None;
                return None;
            }
            Some("BackSpace" | "Delete") if down & 0x4d == 0 => String::new(),
            name => shortcuts::write(control, option, shift, meta || name.is_none(), name.unwrap_or_default()),
        };
        if !new.is_empty() && shortcuts::refused(&new) && new != "SUPER" {
            self.recording = Some((id, true));
            return None;
        }
        self.recording = None;
        Some(set(vec![("keys.set", json!(shortcuts::with(id, &new)))]))
    }
    fn button(title: &str, at: Rect) -> Rect {
        let w = draw::width(title, 13., "").ceil() + 24.;
        rect(RIGHT - w, at.y + 10., w, 24.)
    }

    // ---- what the mouse and the keys do ----

    pub fn point(&mut self, p: Option<(f64, f64)>) -> (bool, Option<Effect>) {
        if let (Some(Hit::Control(s, r, _)), Some(q), true) = (&self.pressed, p, self.entry.is_some()) {
            let (s, r) = (*s, *r);
            let place = self.layout().1.into_iter().find(|q| (q.section, q.row) == (s, r)).map(|q| Self::entry_place(&self.sections[s].rows[r], q.at));
            if let (Some(place), Some((_, f))) = (place, &mut self.entry) {
                return (f.drag(place, q.0), None);
            }
        }
        if let (Some((s, r, _)), Some(p)) = (self.sliding, p) {
            return (true, self.slide(s, r, p.0));
        }
        if let (Some(l), Some(p)) = (&mut self.carried, p) {
            l.4 = p;
            return (true, None);
        }
        if let (Some(l), Some(p)) = (&mut self.lifted, p) {
            l.3 = p;
            return (true, None);
        }
        let new = p.and_then(|p| self.at(p));
        let changed = new != self.hover;
        self.hover = new;
        (changed, None)
    }
    fn slide(&mut self, s: usize, r: usize, x: f64) -> Option<Effect> {
        let place = self.layout().1.into_iter().find(|p| (p.section, p.row) == (s, r))?;
        let row = &self.sections[s].rows[r];
        let t = Self::track(row, place.at)?;
        if let Control::Level(id, _, _, act) = &row.control {
            let part = (((x - t.x - 10.) / (t.w - 20.)).clamp(0., 1.) * 100.).round() / 100.;
            self.sliding = Some((s, r, part));
            if self.levels.insert(id, (part, Instant::now())).is_some_and(|l| l.0 == part) {
                return None;
            }
            return Some(Effect::Act(act(part)));
        }
        let Control::Slider { key, low, high, marks, .. } = &row.control else { return None };
        let mut part = ((x - t.x - 10.) / (t.w - 20.)).clamp(0., 1.);
        if *marks > 1 {
            part = (part * (*marks - 1) as f64).round() / (*marks - 1) as f64;
        }
        let whole = (high - low).abs() > 10.;
        let v = low + (high - low) * part;
        let v = if whole { v.round() } else { (v * 100.).round() / 100. };
        let (key, new) = (*key, json!(if whole && matches!(settings::kind(key), Some(settings::Kind::Hypr(_))) { json!(v as i64) } else { json!(v) }));
        self.sliding = Some((s, r, part));
        if *self.value(key) == new {
            return None;
        }
        self.values.insert(key, new.clone());
        Some(set(vec![(key, new)]))
    }
    pub fn press(&mut self, p: (f64, f64), clicks: u32) -> Option<Effect> {
        let hit = self.at(p);
        // A click elsewhere finishes what was typed
        let mut done = None;
        if let Some(Hit::Control(s, r, _)) = hit && let Control::Entry(id, words, secret, _) = &self.sections[s].rows[r].control {
            let place = self.layout().1.into_iter().find(|q| (q.section, q.row) == (s, r)).map(|q| Self::entry_place(&self.sections[s].rows[r], q.at))?;
            if self.entry.as_ref().is_none_or(|e| e.0 != *id) {
                let field = Field::new(words, *secret).plain();
                let id = *id;
                (done, self.entry) = (self.finish(), Some((id, field)));
            }
            if let Some((_, f)) = &mut self.entry {
                f.press(place, p.0, clicks, false);
            }
            self.pressed = hit;
            self.typing = false;
            return done;
        } else if self.entry.is_some() {
            done = self.finish();
        }
        if done.is_some() {
            // The same click is also one on a button, which does its thing when it is let go
            if let Some(Hit::Control(s, r, _)) = &hit && matches!(self.sections[*s].rows[*r].control, Control::Buttons(_) | Control::Switch(_) | Control::Turn(..)) {
                if matches!(self.sections[*s].rows[*r].control, Control::Buttons(_)) { self.held.hold() } else { self.held.hold_switch() }
                self.pressed = hit;
            }
            return done;
        }
        self.typing = matches!(hit, Some(Hit::Search | Hit::Clear));
        self.pressed = hit.clone();
        self.recording = None;
        match hit? {
            Hit::Pane(id) => self.open(id),
            Hit::Answer(i) => self.answer = Some(i),
            // At once, as a table does
            Hit::Control(s, r, part) if matches!(self.sections[s].rows[r].control, Control::Table(..)) => {
                let Control::Table(_, all, chosen) = &mut self.sections[s].rows[r].control else { return None };
                *chosen = Some(part);
                return Some(Effect::Act(all.get(part)?.act.clone()));
            }
            Hit::Control(s, r, part) => match &self.sections[s].rows[r].control {
                Control::Slider { .. } | Control::Level(..) => {
                    self.held.hold();
                    self.sliding = Some((s, r, 0.));
                    return self.slide(s, r, p.0);
                }
                Control::Screens(all, _, _) if all.iter().filter(|s| s.mirrors.is_none()).count() > 1 && all.get(part).is_some_and(|s| s.mirrors.is_none()) => self.carried = Some((s, r, part, p, p)),
                Control::Popup(..) | Control::Place(..) | Control::Choice(..) => {
                    self.pressed = None;
                    let row = &self.sections[s].rows[r];
                    let (all, at) = self.popup(row)?;
                    let y = self.layout().1.iter().find(|q| (q.section, q.row) == (s, r))?.at.y - self.scroll + 18.;
                    return Some(Effect::Popup(all, at, (RIGHT - 35. - draw::width(&self.words(row), 13., "").ceil(), y)));
                }
                Control::Thing(t) if part == 1 && !t.menu.is_empty() => {
                    self.pressed = None;
                    let y = self.layout().1.iter().find(|q| (q.section, q.row) == (s, r))?.at.y - self.scroll + 30.;
                    return Some(Effect::Popup(t.menu.clone(), usize::MAX, (RIGHT - 15., y)));
                }
                Control::Switch(_) | Control::Tray(_) | Control::Turn(..) => self.held.hold_switch(),
                _ => self.held.hold(),
            },
            // From where in the pane, which may scroll meanwhile
            Hit::Line(s, r) if matches!(self.sections[s].rows[r].control, Control::Thing(_)) => self.pressed = None,
            Hit::Line(s, r) => self.lifted = Some((s, r, (p.0, p.1 + self.scroll), p)),
            _ => {}
        }
        None
    }
    pub fn release(&mut self, p: (f64, f64)) -> Option<Effect> {
        self.held.release();
        if let Some((_, f)) = &mut self.entry {
            f.release();
        }
        if self.sliding.take().is_some() {
            self.pressed = None;
            return None;
        }
        // Hardly moved it is a click, which chooses the display
        if let Some((s, r, i, from, _)) = self.carried.take().filter(|c| (p.0 - c.3.0).hypot(p.1 - c.3.1) >= 4.) {
            self.pressed = None;
            let at = self.layout().1.into_iter().find(|q| (q.section, q.row) == (s, r))?.at;
            let Control::Screens(all, _, moves) = &self.sections[s].rows[r].control else { return None };
            let k = Self::screens(all, *moves, at).1;
            let by = ((p.0 - from.0) / k, (p.1 - from.1) / k);
            let new = super::screens::place(all, i, (all[i].at.0 + by.0 as i32, all[i].at.1 + by.1 as i32));
            return (new != *all).then(|| Effect::Act(Act::Do(super::system::Job::Screens(new, false))));
        }
        if let Some((s, r, from, _)) = self.lifted.take() {
            self.pressed = None;
            return if (from.1 - p.1 - self.scroll).abs() < 4. { None } else { self.drop_line(s, r, p) };
        }
        let hit = self.at(p);
        if self.pressed.take() != hit {
            return None;
        }
        match hit? {
            Hit::Close => return Some(Effect::Close),
            Hit::Minimize => return Some(Effect::Minimize),
            Hit::Zoom => return Some(Effect::Zoom),
            Hit::Clear => self.search.clear(),
            Hit::Answer(i) => return self.answered(i),
            Hit::Back => {
                if let Some(to) = self.past.pop() {
                    self.future.push(std::mem::take(&mut self.pane));
                    self.show(to);
                }
            }
            Hit::Forward => {
                if let Some(to) = self.future.pop() {
                    self.past.push(std::mem::take(&mut self.pane));
                    self.show(to);
                }
            }
            Hit::Control(s, r, part) => match &self.sections[s].rows[r].control {
                Control::Switch(key) => {
                    let (key, on) = (*key, !truth(self.value(key)));
                    self.values.insert(key, json!(on));
                    return Some(set(vec![(key, json!(on))]));
                }
                Control::Shortcut(id) if part == 1 => return Some(set(vec![("keys.off", json!(shortcuts::turned(id)))])),
                Control::Turn(_, act) | Control::Check(_, act) | Control::Before(_, _, act) => return Some(Effect::Act(act.clone())),
                Control::Pick(on, act) => return (!on).then(|| Effect::Act(act.clone())),
                Control::PlusMinus(plus, minus) => return if part == 0 { plus } else { minus }.clone().map(Effect::Act),
                Control::Thing(t) => {
                    let act = if part == 1 { t.info.clone() } else { t.open.clone().or(t.button.as_ref().map(|b| b.1.clone())) };
                    return act.map(Effect::Act);
                }
                Control::Screens(all, _, false) => return Some(Effect::Act(Act::Swap(format!("displays:{}", all.get(part)?.name)))),
                Control::Sizes(all, ..) => return Some(Effect::Act(all.get(part)?.1.clone())),
                Control::Link(to, _) => return Some(Effect::Act(Act::Open(to.clone()))),
                Control::Buttons(all) | Control::Tiles(all, _) | Control::Segments(all, _) => return Some(Effect::Act(all.get(part)?.1.clone())),
                Control::Tray(id) => {
                    let mut hidden = panes::lines("tray.hidden");
                    let before = hidden.len();
                    hidden.retain(|h| h != id);
                    if hidden.len() == before {
                        hidden.push(id.clone());
                    }
                    return Some(set(vec![("tray.hidden", json!(hidden.join("\n")))]));
                }
                Control::Pair(all, _) => return Some(Effect::Act(all.get(part)?.1.clone())),
                Control::Pictures(key, all) => return Some(set(vec![(*key, all[part].2.clone())])),
                Control::Accent => return Some(set(vec![("look.accent", json!(draw::ACCENTS[part].0))])),
                Control::Shortcut(id) => {
                    let twice = self.clicked.replace((*id, Instant::now())).is_some_and(|(last, at)| last == *id && at.elapsed() < Duration::from_millis(500)); // NSEvent.doubleClickInterval
                    if twice {
                        (self.recording, self.clicked) = (Some((*id, false)), None);
                    }
                }
                Control::Reset(keys) => return Some(set(keys.iter().filter_map(|k| settings::kind(k).map(|_| (*k, settings::default(k)))).collect())),
                _ => {}
            },
            _ => {}
        }
        None
    }
    /// The section and the number there where a line in the hand would go.
    fn target(&self, section: usize, y: f64) -> Option<(usize, usize, f64)> {
        let (cards, rows, _) = self.layout();
        let mine = |r: &Section| matches!((r.rows.first().map(|r| &r.control), &self.sections[section].rows.first().map(|r| &r.control)), (Some(Control::Tray(_)), Some(Control::Tray(_))));
        let place = |n: usize| if matches!(self.sections[section].rows[0].control, Control::Tray(_)) { mine(&self.sections[n]) } else { self.zone(n).is_some() };
        let (n, card) = cards.into_iter().filter(|(n, _)| place(*n)).min_by_key(|(_, c)| ((y - c.y - c.h / 2.).abs() - c.h / 2.).max(0.) as i64)?;
        let here: Vec<&Place> = rows.iter().filter(|r| r.section == n).collect();
        let at = here.iter().take_while(|r| r.at.y + r.at.h / 2. < y).count();
        let line = here.get(at).map_or(here.last().map_or(card.y + 18., |r| r.at.y + r.at.h), |r| r.at.y);
        Some((n, at, line))
    }
    /// Which place of the bar a section stands for: a key, or "" for none.
    fn zone(&self, n: usize) -> Option<&'static str> {
        let s = &self.sections[n];
        if self.pane != "bar" {
            return None;
        }
        match s.title.as_str() {
            "Not in the Menu Bar" => Some(""),
            t => panes::PLACES.iter().find(|p| p.1 == t).map(|p| p.0),
        }
    }
    fn drop_line(&mut self, s: usize, r: usize, p: (f64, f64)) -> Option<Effect> {
        let (to, at, _) = self.target(s, p.1 + self.scroll)?;
        let changes = match &self.sections[s].rows[r].control {
            Control::Place(name, _) => panes::put(name, self.zone(to).filter(|z| !z.is_empty()).map(|z| (z, at))),
            Control::Tray(id) => {
                let mut all = panes::lines("tray.order");
                let from = all.iter().position(|a| a == id)?;
                let one = all.remove(from);
                all.insert((at - (at > from) as usize).min(all.len()), one);
                vec![("tray.order", json!(all.join("\n")))]
            }
            _ => vec![],
        };
        (!changes.is_empty()).then(|| set(changes))
    }
    /// Whether something moved.
    /// How far the list on the left can go.
    fn side_most(&self) -> f64 {
        self.lines().last().map_or(0., |l| (l.1 + LINE + 18. - self.height).max(0.))
    }
    /// Scrolls the list until the open page is in it.
    fn reveal(&mut self) {
        let Some(y) = self.lines().iter().find(|l| l.0.id == panes::top(&self.pane)).map(|l| l.1) else { return };
        self.side = self.side.clamp((y + LINE + 18. - self.height).max(0.), (y - LIST).max(0.)).min(self.side_most());
    }
    /// After the height has changed.
    pub fn fit(&mut self) {
        self.scroll = self.scroll.min(self.most());
        self.side = self.side.min(self.side_most());
    }
    /// Over the list or over the page.
    pub fn wheel(&mut self, x: f64, by: f64) -> bool {
        if self.asked.is_some() {
            return false;
        }
        if x < SIDEBAR.x + SIDEBAR.w {
            let new = (self.side + by).clamp(0., self.side_most());
            return std::mem::replace(&mut self.side, new) != new;
        }
        let new = (self.scroll + by).clamp(0., self.most());
        std::mem::replace(&mut self.scroll, new) != new
    }
    pub fn key(&mut self, key: crate::keys::Key) {
        use crate::keys::Key;
        let lines = self.lines();
        let at = lines.iter().position(|l| l.0.id == panes::top(&self.pane));
        match key {
            Key::Text(t) if self.typing => self.search += &t,
            Key::Backspace if self.typing => _ = self.search.pop(),
            Key::Escape => {
                self.search.clear();
                self.typing = false;
            }
            Key::Down | Key::Up if !lines.is_empty() => {
                let to = match at { Some(i) if key == Key::Down => (i + 1).min(lines.len() - 1), Some(i) => i.saturating_sub(1), None => 0 };
                self.open(lines[to].0.id);
            }
            Key::Return if self.typing && !lines.is_empty() => self.open(lines[0].0.id),
            _ => {}
        }
    }
    /// The entry is done: what it has to do, if it was changed.
    pub fn finish(&mut self) -> Option<Effect> {
        let (id, field) = self.entry.take()?;
        self.sections.iter().flat_map(|s| &s.rows).find_map(|r| match &r.control {
            Control::Entry(i, old, _, act) if *i == id && field.text() != old => Some(Effect::Act(act(field.text().into()))),
            _ => None,
        })
    }
    pub fn edits(&self) -> bool {
        self.entry.is_some()
    }
    pub fn edit(&mut self, k: &Pressed, wish: &mut Wish) -> Option<Effect> {
        use crate::keys::Key;
        match k.key {
            // Return in the window for a new user is "Create User"
            Key::Return if self.pane == "users:new" => {
                let done = self.finish().and_then(|e| match e { Effect::Act(a) => Some(a), _ => None });
                return Some(Effect::Act(Act::Both(done.into_iter().chain([Act::AddUser]).collect())));
            }
            Key::Return => return self.finish(),
            Key::Escape => self.entry = None,
            Key::Tab | Key::BackTab => {
                let now = self.entry.as_ref()?.0;
                let all: Vec<_> = self.sections.iter().flat_map(|s| &s.rows).filter_map(|r| match &r.control { Control::Entry(id, words, secret, _) => Some((*id, words.clone(), *secret)), _ => None }).collect();
                let at = all.iter().position(|e| e.0 == now)?;
                let (id, words, secret) = all[(at + if k.key == Key::Tab { 1 } else { all.len() - 1 }) % all.len()].clone();
                let done = self.finish();
                self.entry = Some((id, Field::new(&words, secret).plain()));
                return done;
            }
            _ => _ = self.entry.as_mut()?.1.key(k, wish),
        }
        None
    }
    pub fn paste(&mut self, text: &str) {
        match &mut self.entry {
            Some((_, f)) => f.paste(text),
            None if self.typing => self.search += text.trim(),
            None => {}
        }
    }
    /// Which way the pane scrolls because a row is held at its edge.
    fn edge(&self) -> f64 {
        match self.lifted {
            Some(l) if l.3.1 > self.height - 24. && self.scroll < self.most() => 1.,
            Some(l) if l.3.1 < TOP + 24. && self.scroll > 0. => -1.,
            _ => 0.,
        }
    }
    /// Where the window has glass in front of it: the knob that is held.
    pub fn glass(&self) -> Option<(Rect, f64)> {
        self.glass.get()
    }
    pub fn moves(&self) -> bool {
        !self.held.settled() || self.switches.values().any(|s| !s.0.settled()) || self.edge() != 0.
    }
    #[cfg(test)]
    fn control(&self, title: &str) -> (f64, f64) {
        let place = self.layout().1.into_iter().find(|p| self.sections[p.section].rows[p.row].title == title).unwrap();
        (RIGHT - 10., place.at.y + 18. - self.scroll)
    }

    // ---- drawing ----

    /// The time until it has to be drawn again by itself.
    pub fn paint(&mut self, c: &Context) -> Option<Duration> {
        self.blinks = None;
        let now = Instant::now();
        let dt = self.drawn.replace(now).map_or(0., |d| (now - d).as_secs_f64().min(0.05));
        self.wheel(CARD.0, self.edge() * 400. * dt);
        self.held.step(dt);
        self.glass.set(None);
        for (s, age) in self.switches.values_mut() {
            *age += dt;
            s.step(dt);
            if *age >= SNAP {
                *s = Spring::new(s.target);
            }
        }
        if !self.moves() {
            self.drawn = None; // the time until the next change is not part of it
        }
        let look = self.look;
        let back = if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) };
        draw::colour(c, back);
        let _ = c.paint();
        self.paint_pane(c, dt);
        // Under the toolbar the pane fades into the window's colour
        let shade = cairo::LinearGradient::new(0., 0., 0., TOP);
        for (at, alpha) in [(0., 1.), (0.75, 0.9), (1., 0.)] {
            shade.add_color_stop_rgba(at, back.0, back.1, back.2, if self.scroll > 0. { alpha } else { 1. });
        }
        c.rectangle(SIDEBAR.x + SIDEBAR.w, 0., WIDTH, TOP);
        if c.set_source(&shade).is_ok() {
            let _ = c.fill();
        }
        self.paint_toolbar(c);
        self.paint_sidebar(c);
        if let Some(q) = self.asked.clone() {
            self.paint_question(c, &q);
        }
        if self.moves() { Some(Duration::ZERO) } else { self.blinks }
    }

    fn paint_question(&self, c: &Context, q: &panes::Question) {
        let (look, (r, buttons, title)) = (self.look, self.sheet(q));
        crate::controls::glass(c, look, r, 26., true);
        crate::controls::label(c, &q.title, 13., "Bold", (r.x + 20., r.y + 20.), 220., look.label());
        crate::controls::label(c, &Self::question_text(q), 13., "", (r.x + 20., r.y + 30. + title), 220., look.label());
        let names = if q.act.is_some() { vec![q.yes.as_str(), q.no.as_ref().map_or("Cancel", |n| n.0.as_str())] } else { vec!["OK"] };
        for (i, (b, name)) in buttons.into_iter().zip(names).enumerate() {
            let down = self.answer == Some(i) && self.hover == Some(Hit::Answer(i)) && self.pressed.is_some();
            if i == 0 && q.lossy {
                let red = if look.dark { (1., 0.259, 0.271, 1.) } else { (1., 0.22, 0.235, 1.) };
                draw::fill(c, b, 14., scaled(red, 0.25));
                if down {
                    draw::fill(c, b, 14., look.quaternary());
                }
                draw::centred(c, name, 13., "", b.x + b.w / 2., b.y + 19., b.w - 16., if look.dark { (0.941, 0.118, 0.078, 1.) } else { red });
            } else {
                crate::controls::capsule(c, look, b, name, i == 0, down);
            }
        }
    }

    fn paint_toolbar(&self, c: &Context) {
        let look = self.look;
        crate::controls::glass(c, look, rect(233., 8., 70., 36.), 18., false);
        let ink = |on: bool| if !on { look.tertiary() } else if look.dark { (1., 1., 1., 0.898) } else { (0., 0., 0., 0.698) };
        for (hit, r) in [(Hit::Back, BACK), (Hit::Forward, FORWARD)] {
            if self.pressed == Some(hit.clone()) && self.hover == Some(hit) {
                draw::fill(c, r.grown(-3.), 15., look.quaternary());
            }
        }
        shape(c, 3, 246., 19., ink(!self.past.is_empty()));
        shape(c, 2, 282., 19., ink(!self.future.is_empty()));
        let title = panes::title(&self.pane, &self.now);
        draw::text(c, &title, 15., "Semi-Bold", (317., 31.), Some(WIDTH - 337.), if self.active { look.label() } else { look.secondary() });
    }

    fn paint_sidebar(&self, c: &Context) {
        let (look, bar) = (self.look, Rect { h: self.height - 16., ..SIDEBAR });
        crate::controls::glass(c, look, bar, 18., true);
        let over = matches!(self.hover, Some(Hit::Close | Hit::Minimize | Hit::Zoom));
        for (i, (name, hit)) in [("close", Hit::Close), ("minimize", Hit::Minimize), ("zoom", Hit::Zoom)].into_iter().enumerate() {
            let state = if over && self.pressed == Some(hit) { "pressed" } else if over { "hovered" } else if self.active { "idle" } else { "inactive" };
            crate::controls::window_button(c, look, name, state, (19. + 23. * i as f64, 19.));
        }
        crate::controls::glass(c, look, SEARCH, 14., false);
        crate::symbols::symbol(c, crate::symbols::Symbol::Search, 33.5, 75.5, 13., look.secondary());
        let (words, ink) = if self.search.is_empty() && !self.typing { ("Search", look.secondary()) } else { (self.search.as_str(), look.label()) };
        let end = 44. + draw::text(c, words, 13., "", (44., 80.), Some(140.), ink);
        if self.typing {
            draw::fill(c, rect(end.min(185.).round(), 67., 1., 16.), 0., look.accent());
        }
        if !self.search.is_empty() {
            let (x, y) = (SEARCH.x + SEARCH.w - 14., SEARCH.y + 14.);
            draw::circle(c, x, y, 7., look.secondary());
            draw::colour(c, if look.dark { (0.1, 0.1, 0.1, 1.) } else { (1., 1., 1., 1.) });
            c.set_line_width(1.3);
            for s in [-1., 1.] {
                c.move_to(x - 2.5, y - 2.5 * s);
                c.line_to(x + 2.5, y + 2.5 * s);
            }
            let _ = c.stroke();
        }
        let _ = c.save();
        c.rectangle(SIDEBAR.x, LIST - 6., SIDEBAR.w, bar.y + bar.h - LIST + 5.);
        c.clip();
        c.translate(0., -self.side);
        for (p, y) in self.lines() {
            let chosen = p.id == panes::top(&self.pane);
            if chosen {
                let grey = if look.dark { 0.2745 } else { 0.8627 };
                draw::fill(c, rect(18., y, 195., LINE), 8., if self.active { look.chosen() } else { (grey, grey, grey, 1.) });
            }
            let at = rect(27., y + 6., 20., 20.);
            picture(c, &format!("settings/{}{}", if look.dark { "dark/" } else { "" }, match p.id { "shortcuts" => "keyboard", "battery" if self.now.battery.is_none() => "energy", id => id }), "", "@2x", at);
            draw::text(c, &panes::title(p.id, &self.now), 13., "", (53., y + 21.), Some(155.), if chosen && self.active { (1., 1., 1., 1.) } else { look.label() });
        }
        let _ = c.restore();
    }

    fn paint_pane(&mut self, c: &Context, _: f64) {
        let look = self.look;
        let _ = c.save();
        c.rectangle(SIDEBAR.x + SIDEBAR.w, 0., WIDTH, self.height);
        c.clip();
        c.translate(0., -self.scroll);
        let (cards, rows, _) = self.layout();
        for (n, card) in &cards {
            let s = &self.sections[*n];
            let head = card.y - 10. - about_height(&s.about);
            if !s.title.is_empty() {
                draw::text(c, &s.title, 13., "Bold", (CARD.0 + 10., head - 3.), Some(CARD.1 - 20.), look.label());
            }
            if !s.about.is_empty() {
                draw::Text::new(c, &s.about, 11., "", Some(CARD.1 - 20.), 2).show(c, CARD.0 + 10., card.y + 3. - about_height(&s.about), look.secondary());
            }
            if !s.footer.is_empty() {
                draw::Text::new(c, &s.footer, 11., "", Some(CARD.1 - 20.), 4).show(c, CARD.0 + 10., card.y + card.h + 21., look.secondary());
            }
            if let Some(file) = &s.side {
                let r = rect(CARD.0, card.y, SIDE.0, SIDE.1);
                Self::photo(c, look, &self.now, file, r, 6.);
            }
            if s.bare {
                continue;
            }
            draw::fill(c, *card, 12., if look.dark { (1., 1., 1., 0.03) } else { (0., 0., 0., 0.03) });
            if s.rows.is_empty() {
                draw::text(c, "Drag items here", 13., "", (CARD.0 + 10., card.y + 23.), None, look.tertiary());
            }
        }
        for p in &rows {
            let (row, lifted) = (&self.sections[p.section].rows[p.row], self.lifted.is_some_and(|l| (l.0, l.1) == (p.section, p.row) && (l.2.1 - l.3.1 - self.scroll).abs() >= 4.));
            if p.row > 0 && !self.sections[p.section].bare {
                draw::fill(c, rect(p.at.x + 10., p.at.y - 1., p.at.w - 20., 1.), 0., look.quinary());
            }
            let row = row.clone();
            if lifted {
                c.push_group();
            }
            self.paint_row(c, &row, p);
            if lifted && c.pop_group_to_source().is_ok() {
                let _ = c.paint_with_alpha(0.3);
            }
        }
        if let Some((s, r, (_, from), to)) = self.lifted.filter(|l| (l.2.1 - l.3.1 - self.scroll).abs() >= 4.) {
            if let Some((_, _, y)) = self.target(s, to.1 + self.scroll) {
                // NSTableView's mark between two rows
                draw::fill(c, rect(CARD.0 + 10., y - 1.5, CARD.1 - 20., 2.), 1., look.accent());
                draw::circle(c, CARD.0 + 8., y - 0.5, 3., look.accent());
            }
            if let Some(p) = rows.iter().find(|p| (p.section, p.row) == (s, r)) {
                let row = self.sections[s].rows[r].clone();
                c.push_group();
                self.paint_row(c, &row, &Place { at: p.at.moved(0., to.1 + self.scroll - from), ..*p });
                if c.pop_group_to_source().is_ok() {
                    let _ = c.paint_with_alpha(0.8);
                }
            }
        }
        let _ = c.restore();
        let most = self.most();
        if most > 0. && matches!(self.hover, Some(Hit::Control(..) | Hit::Line(..))) {
            let (h, room) = ((self.height - TOP) * self.height / (self.height + most), self.height - TOP - 4.);
            draw::fill(c, rect(WIDTH - 9., TOP + 2. + (room - h) * self.scroll / most, 7., h), 3.5, look.tertiary());
        }
    }
    /// KeyboardShortcutRow's column of 30 with a check box, which turns a shortcut off and leaves its keys.
    fn box_before(&self, c: &Context, p: &Place, at: Rect, on: bool) {
        let down = self.pressed == Some(Hit::Control(p.section, p.row, 1)) && self.hover == self.pressed;
        crate::controls::checkbox(c, self.look, (at.x + 10., at.y + 10.), "", on, crate::controls::State { pressed: down, ..Default::default() }, self.active);
    }
    fn paint_row(&mut self, c: &Context, r: &Row, p: &Place) {
        let (look, at) = (self.look, p.at);
        let accent = if self.active { look.accent() } else { look.quaternary() };
        let mut taken = 46.;
        match &r.control {
            Control::Switch(_) | Control::Tray(_) | Control::Turn(..) => {
                let (name, on) = match &r.control {
                    Control::Turn(on, _) => (format!("{}\n{}", self.sections[p.section].title, r.title), *on),
                    Control::Switch(k) => (k.to_string(), truth(self.value(k))),
                    Control::Tray(id) => (id.clone(), !panes::lines("tray.hidden").contains(id)),
                    _ => return,
                };
                let grip = if self.pressed == Some(Hit::Control(p.section, p.row, 0)) { Some(self.held) } else { None };
                let target = on as u8 as f64;
                let (s, age) = self.switches.entry(name).or_insert((Spring::new(target), 1.));
                if s.target != target {
                    s.response(target, 0.47, 0.7);
                    *age = 0.;
                    self.drawn = Some(Instant::now());
                }
                let x = s.x;
                let t = rect(RIGHT - 36., at.y + 10., 36., 16.);
                draw::fill(c, t, 8., scaled(look.track(), 1. - x.clamp(0., 1.)));
                draw::fill(c, t, 8., scaled(accent, x.clamp(0., 1.)));
                self.knob(c, rect(t.x + 1. + 13. * x, t.y + 1., 21., 14.), SWITCH_GROWS, grip);
            }
            Control::Slider { key, low, high, ends, marks } => {
                let t = Self::track(r, at).unwrap_or_default();
                let mine = self.sliding.filter(|s| (s.0, s.1) == (p.section, p.row));
                let part = mine.map_or_else(|| self.value(key).as_f64().map_or(0., |v| ((v - low) / (high - low)).clamp(0., 1.)), |s| s.2);
                let grip = if self.pressed == Some(Hit::Control(p.section, p.row, 0)) { Some(self.held) } else { None };
                let line = rect(t.x, t.y + 5., t.w, 6.);
                draw::fill(c, line, 3., look.track());
                draw::fill(c, rect(line.x, line.y, 10. + (t.w - 20.) * part, 6.), 3., accent);
                for i in 0..*marks {
                    draw::circle(c, t.x + 10. + (t.w - 20.) * i as f64 / (*marks - 1) as f64, t.y + 15., 1., look.tertiary());
                }
                self.knob(c, rect(t.x + (t.w - 20.) * part, t.y, 20., 16.), (1.25, 1.25), grip);
                let base = t.y + 12.;
                let low = draw::width(ends.0, 11., "").ceil();
                draw::text(c, ends.0, 11., "", (t.x - 4. - low, base), None, look.label());
                draw::text(c, ends.1, 11., "", (t.x + t.w + 4., base), None, look.label());
                taken = 250.;
            }
            Control::Level(id, ends, value, _) => {
                let t = Self::track(r, at).unwrap_or_default();
                let mine = self.sliding.filter(|s| (s.0, s.1) == (p.section, p.row)).map(|s| s.2);
                let part = mine.or(self.levels.get(id).filter(|l| l.1.elapsed() < Duration::from_millis(600)).map(|l| l.0)).unwrap_or(*value).clamp(0., 1.);
                let grip = if self.pressed == Some(Hit::Control(p.section, p.row, 0)) { Some(self.held) } else { None };
                let line = rect(t.x, t.y + 5., t.w, 6.);
                draw::fill(c, line, 3., look.track());
                draw::fill(c, rect(line.x, line.y, 10. + (t.w - 20.) * part, 6.), 3., accent);
                self.knob(c, rect(t.x + (t.w - 20.) * part, t.y, 20., 16.), (1.25, 1.25), grip);
                match ends {
                    Ends::Speakers => {
                        crate::symbols::symbol(c, crate::symbols::Symbol::Speaker(0), t.x - 11., t.y + 7.5, 13., look.secondary());
                        crate::symbols::symbol(c, crate::symbols::Symbol::Speaker(3), t.x + t.w + 14.5, t.y + 7.5, 13., look.secondary());
                    }
                    Ends::Words(low, high) => {
                        draw::text(c, low, 11., "", (t.x - 4. - draw::width(low, 11., "").ceil(), t.y + 12.), None, look.label());
                        draw::text(c, high, 11., "", (t.x + t.w + 4., t.y + 12.), None, look.label());
                    }
                }
                taken = 250.;
            }
            Control::Thing(t) => {
                let middle = at.y + (at.h / 2.).floor();
                let hovered = matches!(self.hover, Some(Hit::Control(s, r, _) | Hit::Line(s, r)) if (s, r) == (p.section, p.row));
                let (button, round) = Self::thing(t, at);
                let down = |part| self.pressed == Some(Hit::Control(p.section, p.row, part)) && self.hover == self.pressed;
                if t.open.is_some() {
                    if down(0) {
                        draw::fill(c, at, if self.sections[p.section].rows.len() == 1 { 12. } else { 0. }, look.quinary());
                    }
                    shape(c, 2, RIGHT - 7., middle - 5., look.tertiary());
                    taken = 24.;
                }
                if let Some(r) = round {
                    crate::symbols::menu(c, if t.menu.is_empty() { "row-info" } else { "row-more" }, r.x + 7.5, r.y + 7.5, if down(1) { look.label() } else { look.secondary() });
                    taken = 24.;
                }
                // Beside a button that is always there they stand before it
                let mut x = if t.shown { button.map_or(RIGHT, |b| b.x - 8.) } else { RIGHT - if round.is_some() { 23. } else { 0. } };
                if let Some(n) = t.waves {
                    crate::symbols::menu(c, ["row-wifi-1", "row-wifi-1", "row-wifi-2", "row-wifi-3"][n.min(3) as usize], x - 8.5, middle, look.label());
                    x -= 25.;
                    taken = f64::max(taken, RIGHT - x);
                }
                if t.locked {
                    crate::symbols::menu(c, "row-lock", x - 4.5, middle, look.label());
                    x -= 17.;
                    taken = f64::max(taken, RIGHT - x);
                }
                if let (Some(b), Some((name, _)), true) = (button, &t.button, t.shown || hovered) {
                    crate::controls::button(c, look, b, name, crate::controls::State { pressed: down(0), ..Default::default() }, self.active);
                    taken = f64::max(taken, RIGHT - b.x);
                }
                taken += 8.;
                if let Some((good, words)) = &t.status {
                    // systemGreen and systemRed
                    let ink = match (good, look.dark) { (true, true) => (0.188, 0.82, 0.345, 1.), (true, false) => (0.204, 0.78, 0.349, 1.), (_, true) => (1., 0.259, 0.271, 1.), _ => (1., 0.22, 0.235, 1.) };
                    let x = at.x + r.icon.as_ref().map_or(10., |i| 18. + i.1);
                    crate::symbols::menu(c, "row-badge", x + 7.5, at.y + 42., ink);
                    draw::text(c, words, 13., "", (x + 23., at.y + 47.), Some(200.), look.secondary());
                }
            }
            Control::Check(on, _) => {
                let down = self.pressed == Some(Hit::Control(p.section, p.row, 0)) && self.hover == self.pressed;
                crate::controls::checkbox(c, look, (at.x + 10., at.y + 10.), &r.title, *on, crate::controls::State { pressed: down, ..Default::default() }, self.active);
                return;
            }
            Control::Segments(all, chosen) => {
                let whole = rect(at.x + 10., at.y + 10., at.w - 20., 24.);
                draw::fill(c, whole, 6., look.quinary());
                draw::fill(c, whole, 6., if look.dark { (1., 1., 1., 0.03) } else { (0., 0., 0., 0.03) });
                draw::fill(c, Self::segment(*chosen, all.len(), at), 6., accent);
                // Nothing moves in it: what is pressed has a tint at once, twice when it isn't the chosen one
                let down = |i| self.pressed == Some(Hit::Control(p.section, p.row, i)) && self.hover == self.pressed;
                for i in 0..all.len() {
                    let b = Self::segment(i, all.len(), at);
                    for _ in 0..if !down(i) { 0 } else if i == *chosen { 1 } else { 2 } {
                        draw::fill(c, b, 6., look.track());
                    }
                    if i > 0 && i != *chosen && i - 1 != *chosen && !down(i) && !down(i - 1) {
                        draw::fill(c, rect(b.x - 1., b.y + 5., 1., 14.), 0.5, look.separator());
                    }
                }
                for (i, (name, _)) in all.iter().enumerate() {
                    let b = Self::segment(i, all.len(), at);
                    draw::centred(c, name, 13., "", b.x + b.w / 2., b.y + 17., b.w - 16., if i == *chosen && self.active { (1., 1., 1., 1.) } else { look.label() });
                }
                return;
            }
            Control::Table(titles, all, chosen) => {
                // The lines above and below a table reach the edges of the card
                if p.row > 0 {
                    draw::fill(c, rect(at.x, at.y - 1., at.w, 1.), 0., look.quinary());
                }
                for (x, t) in [(10., titles.0), (SECOND, titles.1)] {
                    draw::text(c, t, 11., "", (at.x + x, at.y + 18.), None, look.label());
                }
                for (i, line) in all.iter().enumerate() {
                    let l = Self::line(i, at, all);
                    let y = l.y + l.h / 2. + 5.;
                    let ink = if *chosen == Some(i) {
                        draw::fill(c, l, 0., if self.active { look.chosen() } else { look.quaternary() });
                        if self.active { (1., 1., 1., 1.) } else { look.label() }
                    } else {
                        look.label()
                    };
                    let left = if line.icon.is_some() { 52. } else { 10. };
                    if let Some(icon) = &line.icon {
                        self.show_file(c, icon, rect(l.x + 10., l.y + 4., 32., 32.));
                    }
                    draw::text(c, &line.name, 13., "", (l.x + left, y), Some(SECOND - 10. - left), ink);
                    draw::text(c, &line.kind, 13., "", (l.x + SECOND, y), Some(l.w - SECOND - 10.), if line.icon.is_some() && *chosen != Some(i) { look.secondary() } else { ink });
                }
                return;
            }
            Control::PlusMinus(plus, minus) => {
                let whole = rect(at.x, at.y, at.w, at.h);
                // It ends the card, so it has its round corners
                let _ = c.save();
                draw::rounded(c, rect(at.x, at.y - 40., at.w, at.h + 40.), 12.);
                c.clip();
                draw::fill(c, whole, 0., look.quinary());
                draw::fill(c, rect(at.x, at.y, at.w, 1.), 0., look.quinary());
                for (i, (act, name)) in [(plus, "row-plus"), (minus, "row-minus")].into_iter().enumerate() {
                    let b = rect(at.x + i as f64 * 25., at.y, 24., 24.);
                    if act.is_some() && self.pressed == Some(Hit::Control(p.section, p.row, i)) && self.hover == self.pressed {
                        draw::fill(c, b, 0., look.quaternary());
                    }
                    crate::symbols::menu(c, name, b.x + 12., b.y + 12., if act.is_some() { look.secondary() } else { look.tertiary() });
                }
                draw::fill(c, rect(at.x + 24., at.y + 4., 1., 16.), 0., look.quaternary());
                let _ = c.restore();
                return;
            }
            Control::Pick(on, _) => {
                if self.pressed == Some(Hit::Control(p.section, p.row, 0)) && self.hover == self.pressed {
                    draw::fill(c, at, if self.sections[p.section].rows.len() == 1 { 12. } else { 0. }, look.quinary());
                }
                if *on {
                    crate::symbols::menu(c, "row-check", at.x + at.w - 16., at.y + 18., accent);
                }
                taken = 22.;
            }
            Control::Gauge(parts, size) => {
                // StorageUI 0x7ffd1a8a36e0: a part is as wide as its share less the gap of 1, but at least 1, and shares below a thousandth are left out
                let whole = rect(at.x + 10., at.y + 10., at.w - 20., GAUGE);
                draw::fill(c, whole, 3., look.quinary());
                let _ = c.save();
                draw::rounded(c, whole, 3.);
                c.clip();
                let mut x = whole.x;
                for (name, bytes) in parts {
                    let share = *bytes as f64 / (*size).max(1) as f64;
                    if share > 0.001 {
                        let w = (share * whole.w - 1.).max(1.);
                        draw::fill(c, rect(x, whole.y, w, whole.h), 1., part_colour(name, look.dark));
                        x += w + 1.;
                    }
                }
                let _ = c.restore();
                for (i, x, y) in Self::legend(parts, whole.x, whole.y + GAUGE + 8.) {
                    draw::circle(c, x + 4., y + 6.5, 4., part_colour(parts[i].0, look.dark));
                    draw::text(c, parts[i].0, 10., "", (x + 12., y + 10.), None, look.secondary());
                }
                return;
            }
            Control::Screens(all, chosen, moves) => {
                let (places, _) = Self::screens(all, *moves, at);
                let file = settings::text("wallpaper.picture");
                let held = |i: usize| self.carried.filter(|h| (h.0, h.1, h.2) == (p.section, p.row, i));
                let mut order: Vec<_> = all.iter().zip(&places).enumerate().collect();
                order.sort_by_key(|(i, _)| held(*i).is_some()); // above the others
                for (i, (s, place)) in order {
                    let held = held(i);
                    let r = held.map_or(*place, |h| place.moved(h.4.0 - h.3.0, h.4.1 - h.3.1));
                    if i == *chosen && all.len() > 1 {
                        draw::fill(c, r.grown(3.), 7., accent);
                    }
                    draw::fill(c, r, 4., (0., 0., 0., 1.));
                    let own = settings::text("wallpaper.monitors").lines().find_map(|l| l.split_once('=').filter(|(n, _)| *n == s.name).map(|l| l.1.to_string()));
                    Self::photo(c, look, &self.now, own.as_ref().unwrap_or(if file.is_empty() { &self.now.wallpaper } else { &file }), r.grown(-2.), 2.);
                    if *moves {
                        draw::centred(c, &s.title(), 11., "", r.x + r.w / 2., r.y + r.h / 2. + 4., r.w - 8., (1., 1., 1., 1.));
                    } else if s.mirrors.is_none() {
                        draw::centred(c, &s.title(), 11., "", r.x + r.w / 2., at.y + at.h - 6., r.w.max(100.), look.secondary());
                    }
                }
            }
            Control::Sizes(all, now, usual) => {
                let theme = if look.dark { "Dark" } else { "Light" };
                for (i, (n, _)) in all.iter().enumerate() {
                    let r = Self::size(i, all.len(), at);
                    let image = rect(r.x + 12.5, r.y, 50., 50.);
                    if *now == Some(i) {
                        picture(c, &format!("settings/Selected{theme}"), "", "@2x", image);
                    } else if self.hover == Some(Hit::Control(p.section, p.row, i)) {
                        picture(c, &format!("settings/Hover{theme}"), "", "@2x", image);
                    }
                    picture(c, &format!("settings/Resolution{n}{theme}"), "", "@2x", image);
                    let name = if *usual == Some(i) { "Default" } else if i == 0 { "Larger Text" } else if i + 1 == all.len() { "More Space" } else { "" };
                    draw::centred(c, name, 11., "", r.x + r.w / 2., r.y + 62., 75., look.label());
                }
            }
            Control::Tiles(all, chosen) => {
                for (i, (file, _)) in all.iter().enumerate() {
                    let t = Self::tile(i, at);
                    Self::photo(c, look, &self.now, file, t, 4.);
                    if *chosen == Some(i) {
                        // Wallpaper.appex, 0x100016ba7: a line of 1.5 in the colour of the window, and around it the ring of 2
                        let back = if look.dark { (0., 0., 0., 1.) } else { (1., 1., 1., 1.) };
                        for (out, wide, ink) in [(0., 1.5, back), (1., 2., accent)] {
                            draw::rounded(c, t.grown(out), 4. + out);
                            draw::colour(c, ink);
                            c.set_line_width(wide);
                            let _ = c.stroke();
                        }
                    }
                }
                return;
            }
            Control::Hero(name, small) => {
                let middle = at.x + at.w / 2.;
                let mut y = at.y + 10.;
                if let Some((file, _)) = &r.icon {
                    picture(c, file, "", "@2x", rect(middle - 64., y, 128., 128.));
                }
                y += 130.;
                draw::centred(c, name, 26., "Bold", middle, y + 25., at.w - 20., look.label());
                draw::centred(c, small, 11., "", middle, y + 34. + 11., at.w - 20., look.tertiary());
                return;
            }
            Control::Fact(words) => {
                for (i, line) in words.split('\n').enumerate() {
                    let w = draw::width(line, 13., "").ceil().min(at.w - 40. - draw::width(&r.title, 13., ""));
                    draw::text(c, line, 13., "", (RIGHT - w, at.y + 23. + 16. * i as f64), Some(w), look.secondary());
                    taken = f64::max(taken, w + 20.);
                }
            }
            Control::Link(_, words) => {
                if self.pressed == Some(Hit::Control(p.section, p.row, 0)) && self.hover == self.pressed {
                    draw::fill(c, at, if p.row == 0 && self.sections[p.section].rows.len() == 1 { 12. } else { 0. }, look.quinary());
                }
                shape(c, 2, RIGHT - 7., at.y + (at.h / 2.).floor() - 5., look.tertiary());
                let w = draw::width(words, 13., "").ceil().min(200.);
                draw::text(c, words, 13., "", (RIGHT - 17. - w, at.y + (at.h / 2.).floor() + 5.), Some(w), look.secondary());
                taken = w + 37.;
            }
            Control::Entry(id, words, secret, _) => {
                let place = Self::entry_place(r, at);
                match &mut self.entry {
                    Some((now, f)) if now == id => {
                        if let Some(next) = f.paint(c, look, place, true, false) {
                            self.blinks = Some(next);
                        }
                    }
                    _ => {
                        let words = if *secret { "•".repeat(words.chars().count()) } else { words.clone() };
                        let w = draw::width(&words, 13., "").ceil().min(place.w);
                        draw::text(c, &words, 13., "", (RIGHT - w, at.y + 23.), Some(w), look.label());
                    }
                }
                taken = place.w + 8.;
            }
            Control::Buttons(all) => {
                for (i, b) in Self::buttons(all, at).into_iter().enumerate() {
                    let down = self.pressed == Some(Hit::Control(p.section, p.row, i)) && self.hover == self.pressed;
                    crate::controls::button(c, look, b, &all[i].0, crate::controls::State { pressed: down, ..Default::default() }, self.active);
                    taken = f64::max(taken, RIGHT - b.x + 10.);
                }
            }
            Control::Popup(..) | Control::Place(..) | Control::Choice(..) => {
                let words = self.words(r);
                let w = draw::width(&words, 13., "").ceil();
                draw::text(c, &words, 13., "", (RIGHT - 35. - w, at.y + 23.), None, look.label());
                let round = (RIGHT - 13., at.y + 18.);
                draw::circle(c, round.0, round.1, 10., look.quinary());
                draw::circle(c, round.0, round.1, 10., if look.dark { (1., 1., 1., 0.03) } else { (0., 0., 0., 0.03) });
                shape(c, 0, round.0 - 4., round.1 - 5., look.label());
                taken = 43. + w;
            }
            Control::Before(words, on, _) => {
                self.box_before(c, p, at, *on);
                let w = draw::width(words, 13., "").ceil();
                draw::text(c, words, 13., "", (RIGHT - w, at.y + 23.), None, if *on { look.label() } else { look.secondary() });
                taken = w + 8.;
            }
            Control::Shortcut(id) => {
                let ((words, quiet), f) = (self.keys(id), self.field(id, at));
                self.box_before(c, p, at, !shortcuts::off(id));
                let waits = self.recording.is_some_and(|w| w.0 == *id);
                if waits || self.hover == Some(Hit::Control(p.section, p.row, 0)) {
                    draw::fill(c, f, 6., look.quinary());
                }
                if waits {
                    draw::rounded(c, f.grown(-1.), 5.);
                    draw::colour(c, accent);
                    c.set_line_width(2.);
                    let _ = c.stroke();
                }
                // KeyboardSettings' KeyboardShortcutRow: "none" is Font.footnote in the secondary colour
                draw::text(c, &words, if quiet { 10. } else { 13. }, "", (f.x + 8., at.y + if quiet { 22. } else { 23. }), None, if quiet { look.secondary() } else { look.label() });
                taken = f.w + 8.;
                if !r.below.is_empty() {
                    crate::symbols::symbol(c, crate::symbols::Symbol::Warning, f.x - 6., at.y + 18., 13., look.label()); // and a conflict the symbol in the text's colour
                    taken += 22.;
                }
            }
            Control::Pictures(key, all) => {
                for (i, (name, file, v)) in all.iter().enumerate() {
                    let (t, on) = (Self::pictures(all.len(), i, at), same(v, self.value(key)));
                    picture(c, &format!("settings/{file}"), "", "@2x", t);
                    if on {
                        // strokeBorder(accentColor, lineWidth: 3) of a RoundedRectangle(cornerRadius: 8), over the picture
                        ring(c, t, 8., accent);
                    }
                    let (weight, ink) = if on { ("Semi-Bold", look.label()) } else { ("", look.secondary()) };
                    draw::centred(c, name, 11., weight, t.x + t.w / 2., t.y + 52. + 11., 90., ink);
                }
                taken = 200.;
            }
            Control::Pair(all, chosen) => {
                taken = 110.;
                for (i, (name, _)) in all.iter().enumerate() {
                    let box_ = Self::pair(i, at);
                    self.show_file(c, name, box_);
                    if *chosen == i {
                        ring(c, box_.grown(4.), 10., accent);
                    }
                }
            }
            Control::Accent => {
                let now = settings::text("look.accent");
                for (i, (name, colours)) in draw::ACCENTS.iter().enumerate() {
                    let ((x, y), (r, g, b)) = (Self::dot(i, at), colours[look.dark as usize]);
                    draw::circle(c, x, y, 12., (r, g, b, 1.));
                    if *name == now {
                        ring(c, rect(x - 16., y - 16., 32., 32.), 16., accent);
                        // AccentSwatchLabelLayout, 0x100020c00: in the middle under its colour, but not beyond the last one
                        let label = name[..1].to_uppercase() + &name[1..];
                        let (w, end) = (draw::width(&label, 11., "").ceil(), Self::dot(draw::ACCENTS.len() - 1, at).0 + 16.);
                        draw::text(c, &label, 11., "", ((x - w / 2.).min(end - w), y + 35.), None, look.secondary());
                    }
                }
            }
            Control::Reset(keys) => {
                let b = Self::button(&r.title, at);
                let on = keys.iter().any(|k| settings::kind(k).is_some() && settings::get(k) != settings::default(k));
                let down = self.pressed == Some(Hit::Control(p.section, p.row, 0));
                draw::fill(c, b, 6., look.quinary());
                draw::fill(c, b, 6., if look.dark { (1., 1., 1., 0.03) } else { (0., 0., 0., 0.03) });
                if down {
                    draw::fill(c, b, 6., look.quaternary());
                }
                draw::text(c, &r.title, 13., "", (b.x + 12., b.y + 17.), None, if on { look.label() } else { look.tertiary() });
                return;
            }
        }
        // An icon of 32 is as high as the row's two lines, and one of 20 as the title
        let (left, line) = match &r.icon {
            Some((file, size)) => {
                let box_ = rect(at.x + 10., at.y + ((at.h - size) / 2.).floor(), *size, *size);
                let own = file.strip_prefix("settings/").filter(|_| look.dark).map(|f| format!("settings/dark/{f}"));
                if let Some(app) = file.strip_prefix("app:") { self.show_file(c, app, box_) } else if let Some(face) = file.strip_prefix("face:") { self.face(c, face, &r.title, box_) } else { picture(c, own.as_ref().unwrap_or(file), "", "@2x", box_); }
                (at.x + 10. + size + if *size > 20. { 8. } else { 10. }, if matches!(&r.control, Control::Thing(t) if t.status.is_some()) { at.y + 23. } else if r.below.is_empty() { at.y + (at.h / 2.).floor() + 5. } else { at.y + 23. })
            }
            None => (at.x + if matches!(r.control, Control::Shortcut(_) | Control::Before(..)) { 40. } else { 10. }, if matches!(r.control, Control::Pair(..)) { at.y + (at.h / 2.).floor() + 5. } else { at.y + 23. }),
        };
        let room = at.x + at.w - 10. - taken - left;
        draw::text(c, &r.title, 13., "", (left, line), Some(room), look.label());
        if !r.below.is_empty() {
            draw::Text::new(c, &r.below, 11., "", Some(room), if matches!(r.control, Control::Switch(_) | Control::Turn(..)) { Self::below_lines(r) } else { 1 }).show(c, left, line + 16., look.secondary());
        }
    }
    /// A small picture of a file with the Mac's line around it, or grey until it has been read.
    fn photo(c: &Context, look: Look, now: &System, file: &str, r: Rect, radius: f64) {
        thread_local!(static KEPT: RefCell<HashMap<String, Rc<ImageSurface>>> = RefCell::default());
        let image = KEPT.with_borrow_mut(|k| {
            if !k.contains_key(file) && let Some(Some(t)) = now.thumbs.get(file) {
                let image = ImageSurface::create_for_data(t.pixels.to_vec(), cairo::Format::Rgb24, t.w, t.h, t.w * 4).ok()?;
                k.insert(file.into(), Rc::new(image));
            }
            k.get(file).cloned()
        });
        let _ = c.save();
        draw::rounded(c, r, radius);
        c.clip();
        match image {
            Some(i) => {
                let by = (r.w / i.width() as f64).max(r.h / i.height() as f64);
                c.translate(r.x + (r.w - i.width() as f64 * by) / 2., r.y + (r.h - i.height() as f64 * by) / 2.);
                c.scale(by, by);
                let _ = c.set_source_surface(&*i, 0., 0.);
                c.source().set_filter(cairo::Filter::Good);
                let _ = c.paint();
            }
            None => {
                draw::colour(c, look.quaternary());
                let _ = c.paint();
            }
        }
        let _ = c.restore();
        draw::rounded(c, r.grown(-0.5), radius - 0.5);
        draw::colour(c, if look.dark { (1., 1., 1., 0.08) } else { (0., 0., 0., 0.08) });
        c.set_line_width(1.);
        let _ = c.stroke();
    }
    /// A user's picture in a circle; without one the first letters of the name, as the Mac has them.
    fn face(&mut self, c: &Context, file: &str, name: &str, at: Rect) {
        let _ = c.save();
        draw::rounded(c, at, at.w / 2.);
        c.clip();
        if file.is_empty() {
            draw::fill(c, at, 0., (0.5961, 0.5961, 0.6157, 1.));
            let letters: String = name.split_whitespace().filter_map(|w| w.chars().next()).take(2).flat_map(char::to_uppercase).collect();
            draw::centred(c, &letters, at.w * 0.4, "Medium", at.x + at.w / 2., at.y + at.h / 2. + at.w * 0.145, at.w, (1., 1., 1., 1.));
        } else {
            Self::photo(c, self.look, &self.now, file, at, at.w / 2.);
        }
        let _ = c.restore();
    }
    /// The two icons at the end of a row.
    fn pair(i: usize, at: Rect) -> Rect {
        rect(RIGHT - 36. - 52. * (1 - i) as f64 - 4., at.y + 10., 36., 36.)
    }
    /// An app's icon, by the name in its desktop file, or a picture of the user's.
    fn show_file(&mut self, c: &Context, name: &str, at: Rect) {
        if name.is_empty() {
            return;
        }
        let Some(icons) = &self.icons else { return };
        if icons.get(name).is_empty() {
            // They come one after the other, and the page can be used before
            if self.sought.insert(name.into()) {
                self.wanted.push(name.into());
            }
            return;
        }
        draw::image(c, icons.get(name), at, 1.);
    }

    /// White with the two shadows of LiftPortalView. In the hand it grows and turns to glass, which the plugin draws over the window.
    fn knob(&self, c: &Context, r: Rect, grows: (f64, f64), held: Option<Grip>) {
        let (x, glass) = held.map_or((0., 0.), |h| (h.x(), if self.look.plain { 0. } else { h.glass() }));
        let (w, h) = (r.w * (1. + (grows.0 - 1.) * x), r.h * (1. + (grows.1 - 1.) * x));
        let r = rect(r.x + (r.w - w) / 2., r.y + (r.h - h) / 2., w, h);
        if glass > 0. {
            let (x, y) = c.user_to_device(r.x, r.y);
            self.glass.set(Some((rect(x, y, r.w, r.h), glass)));
        }
        if glass < 1. {
            shadow(c, r, r.h / 2., 12., 3., 0.1 * (1. - glass));
            shadow(c, r, r.h / 2., 2., 1., 0.1 * (1. - glass));
            draw::fill(c, r, r.h / 2., (1., 1., 1., 1. - glass));
        }
    }
}

/// How much the knob of a switch grows in the hand: 21 × 14 to 33 × 22.
const SWITCH_GROWS: (f64, f64) = (33. / 21., 22. / 14.);

/// Three wide, inside of the shape's edge.
fn ring(c: &Context, r: Rect, radius: f64, ink: Rgba) {
    draw::rounded(c, r.grown(-1.5), radius - 1.5);
    draw::colour(c, ink);
    c.set_line_width(3.);
    let _ = c.stroke();
}

/// draw::shadow, kept: it is too slow for every frame, and the shapes here are always the same.
fn shadow(c: &Context, r: Rect, radius: f64, sigma: f64, down: f64, alpha: f64) {
    thread_local!(static SHADOWS: RefCell<HashMap<[i32; 6], Rc<ImageSurface>>> = RefCell::default());
    let scale = c.matrix().xx();
    let room = (sigma * 3. + down).ceil();
    let kept = SHADOWS.with_borrow_mut(|all| {
        let key = [r.w * 8., r.h * 8., scale, sigma, down, alpha * 1000.].map(|v| v as i32);
        if let Some(s) = all.get(&key) {
            return Some(s.clone());
        }
        let mut s = ImageSurface::create(cairo::Format::ARgb32, ((r.w + 2. * room) * scale) as i32, ((r.h + 2. * room) * scale) as i32).ok()?;
        {
            let c = Context::new(&s).ok()?;
            c.scale(scale, scale);
            // A tall one is the same all along its middle, so only its ends are computed
            let short = r.h.min(2. * (radius + sigma * 3.).ceil() + 2.);
            draw::shadow(&c, rect(room, room, r.w, short), radius, sigma, down, alpha);
            if short < r.h {
                let (half, w) = ((room + short / 2.).floor(), r.w + 2. * room);
                let all = ImageSurface::create(cairo::Format::ARgb32, s.width(), s.height()).ok()?;
                let to = Context::new(&all).ok()?;
                let part = |y: f64, h: f64, from: f64| {
                    to.rectangle(0., y * scale, w * scale, h * scale);
                    let _ = to.set_source_surface(&s, 0., (y - from) * scale);
                    let _ = to.fill();
                };
                part(0., half, 0.);
                for y in half as i32..(half + r.h - short) as i32 {
                    part(y as f64, 1., half);
                }
                part(half + r.h - short, half + 2., half);
                drop(to);
                s = all;
            }
        }
        let s = Rc::new(s);
        all.insert(key, s.clone());
        Some(s)
    });
    if let Some(s) = kept {
        let _ = c.save();
        c.translate(r.x - room, r.y - room);
        c.scale(1. / scale, 1. / scale);
        if c.set_source_surface(&*s, 0., 0.).is_ok() {
            let _ = c.paint();
        }
        let _ = c.restore();
    }
}

fn scaled((r, g, b, a): Rgba, by: f64) -> Rgba {
    (r, g, b, a * by)
}

/// One of macOS's pictures on this computer: the small file fits a scale of 1.
/// Without Apple's file it is one of ours; false: there is none.
fn picture(c: &Context, name: &str, small: &str, large: &str, at: Rect) -> bool {
    thread_local!(static FILES: RefCell<HashMap<String, Option<Rc<ImageSurface>>>> = RefCell::default());
    let scale = draw::dense(c);
    let file = format!("{name}{}.png", if scale > 1. { large } else { small });
    let image = FILES.with_borrow_mut(|f| {
        f.entry(file.clone()).or_insert_with(|| {
            let path = crate::assets::path(&file);
            ImageSurface::create_from_png(&mut std::fs::File::open(path).ok()?).ok().map(Rc::new)
        }).clone()
    });
    match image {
        Some(i) => {
            draw::image(c, std::slice::from_ref(&*i), at, 1.);
            true
        }
        None => super::tiles::own(c, name, at),
    }
}

/// An outline that the export wrote: 0 the pop-up's chevrons, 1 the sidebar, 2 forward, 3 back.
fn shape(c: &Context, number: usize, x: f64, y: f64, ink: Rgba) {
    thread_local!(static SHAPES: Vec<String> = std::fs::read_to_string(crate::assets::path("settings/shapes.txt")).unwrap_or_default().lines().map(Into::into).collect());
    SHAPES.with(|all| {
        let Some(line) = all.get(number) else {
            // Without Apple's files: the arrows, which nothing else explains
            let (x, y) = (x + 5., y + 7.);
            return match number {
                0 => [("chevron-up", -3.5), ("chevron-down", 3.5)].iter().for_each(|(n, by)| crate::symbols::menu(c, n, x, y + by, ink)),
                2 => crate::symbols::menu(c, "chevron", x, y, ink),
                3 => {
                    let _ = c.save();
                    c.translate(x, y);
                    c.scale(-1., 1.);
                    crate::symbols::menu(c, "chevron", 0., 0., ink);
                    let _ = c.restore();
                }
                _ => {}
            };
        };
        let mut words = line.split(' ');
        let mut next = || words.next();
        let Some(h) = next().and(next()).and_then(|h| h.parse::<f64>().ok()) else { return };
        c.new_path();
        while let Some(op) = next() {
            let mut point = || Some((x + next()?.parse::<f64>().ok()?, y + h - next()?.parse::<f64>().ok()?));
            let done = match op {
                "M" => point().map(|p| c.move_to(p.0, p.1)),
                "L" => point().map(|p| c.line_to(p.0, p.1)),
                "Q" => (|| {
                    let ((x0, y0), a, b) = (c.current_point().ok()?, point()?, point()?);
                    let third = |from: f64, to: f64| from + (to - from) * 2. / 3.;
                    c.curve_to(third(x0, a.0), third(y0, a.1), third(b.0, a.0), third(b.1, a.1), b.0, b.1);
                    Some(())
                })(),
                "C" => (|| {
                    let (a, b, e) = (point()?, point()?, point()?);
                    c.curve_to(a.0, a.1, b.0, b.1, e.0, e.1);
                    Some(())
                })(),
                _ => {
                    c.close_path();
                    Some(())
                }
            };
            if done.is_none() {
                return c.new_path();
            }
        }
        draw::colour(c, ink);
        let _ = c.fill();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(pane: &str) -> View {
        View::new(pane, Look { dark: true, plain: false, scale: 1. }, System::default())
    }
    #[test]
    fn a_click_on_a_switch_changes_it() {
        let mut v = view("dock");
        let p = v.control("Show indicators for open applications");
        let was = truth(v.value("dock.dots"));
        assert_eq!(v.press(p, 1), None);
        assert_eq!(v.release(p), Some(set(vec![("dock.dots", json!(!was))])));
        v.press(p, 1);
        assert_eq!(v.release((300., 300.)), None);
    }
    #[test]
    fn a_shortcut_is_recorded() {
        let mut v = view("shortcuts");
        let p = v.control("Show Spotlight search");
        v.press(p, 1);
        v.release(p);
        assert_eq!(v.recording, None);
        v.press(p, 1);
        v.release(p);
        assert_eq!(v.recording, Some(("spotlight", false)));
        assert_eq!((v.record(Some("Q"), 1), v.recording), (None, Some(("spotlight", true)))); // Shift+Q is a letter
        assert_eq!(v.record(Some("SPACE"), 64 | 8), Some(set(vec![("keys.set", json!("spotlight=ALT + SUPER + SPACE"))])));
        for (name, down, want) in [(Some("BackSpace"), 0, "spotlight="), (None, 64, "spotlight=SUPER"), (Some("SPACE"), 64, "")] {
            v.recording = Some(("spotlight", false));
            assert_eq!(v.record(name, down), Some(set(vec![("keys.set", json!(want))])));
        }
        v.recording = Some(("spotlight", false));
        assert_eq!((v.record(Some("Escape"), 0), v.recording), (None, None));
    }
    #[test]
    fn panes_have_a_history() {
        let mut v = view("dock");
        let back = (250., 26.);
        v.open("mouse");
        v.press(back, 1);
        v.release(back);
        assert_eq!(v.pane.as_str(), "dock");
        v.press((285., 26.), 1);
        v.release((285., 26.));
        assert_eq!(v.pane.as_str(), "mouse");
    }
    #[test]
    fn rows_are_dragged() {
        settings::force("bar.left", json!("workspaces"));
        settings::force("bar.center", json!("cpu memory"));
        settings::force("bar.right", json!("clock"));
        let mut v = view("bar");
        v.height = 3000.;
        let name = |n: &str| settings::ITEMS.iter().find(|i| i.0 == n).unwrap().1;
        let (from, to) = (v.control(name("workspaces")), v.control(name("cpu")));
        v.press((400., from.1), 1);
        v.point(Some((400., to.1 + 10.)));
        assert_eq!(v.release((400., to.1 + 10.)), Some(set(vec![("bar.left", json!("")), ("bar.center", json!("cpu workspaces memory"))])));
        v.press((400., from.1), 1);
        assert_eq!(v.release((400., from.1 + 2.)), None);
        assert!(v.at((400., from.1)).is_some_and(|h| matches!(h, Hit::Line(..))));
    }
    #[test]
    fn a_frame_is_quick() {
        let mut v = view("dock");
        let s = ImageSurface::create(cairo::Format::ARgb32, 723, 582).unwrap();
        let c = Context::new(&s).unwrap();
        v.paint(&c);
        // The fastest: other tests may have the processor
        let each = (0..20).map(|_| { let start = Instant::now(); v.paint(&c); start.elapsed() }).min().unwrap();
        eprintln!("a frame takes {each:?}");
        assert!(cfg!(debug_assertions) || each.as_millis() < 8, "{each:?}");
    }
    #[test]
    fn the_window_is_that_of_the_mac() {
        let v = view("dock");
        let (cards, rows, _) = v.layout();
        assert_eq!((cards[0].1.x, cards[0].1.y), (243., 98.)); // a header first
        assert_eq!(rows[1].at.y - rows[0].at.y, 39.);
        assert_eq!(v.lines()[0].1, 98.);
        assert_eq!(v.at((25., 25.)), Some(Hit::Close));
    }
}
