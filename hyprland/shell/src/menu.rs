//! Menus as AppKit makes them: columns, placement, blink, fade, and when a submenu opens or stays open.
use crate::{Action, apps::Icons, draw::{self, Look, Rect, rect}, keys::Key, layout::{self, Side}, overlay::{Recipe, Scene}, symbols};
use cairo::Context;
use std::time::{Duration, Instant};

const PAD: f64 = 5.;
const ROW: f64 = 24.;
const LINE: f64 = 11.;
const OUTER: f64 = 16.; // _themeStateOuterPadding: a title's column has it once more on its right
const CHECK: f64 = 7.; // every title moves by this if any row has a check mark
const IMAGE: f64 = 16. + 6.; // and by this if any row has an image
const KEYS: f64 = 22.; // between the titles and the shortcuts
const RADIUS: f64 = 12.;
const EDGE: f64 = 6.; // left free at the edges of the screen (_availablePositioningRectForMenuType:onScreen:, 7ff807862118)

/// -[NSPopupMenuWindow presentAsSubmenuRelativeToView:…withDelay:], 7ff80785d916
const DELAY: Duration = Duration::from_millis(200);
/// The chosen row is dark, then bright again (__NSHighlightMenuItemWithStandardDelay, 7ff8079a1260). Then the menu fades, and then the action is sent.
pub const DARK: Duration = Duration::from_millis(67);
pub const BRIGHT: Duration = Duration::from_millis(34);
/// -[NSPopupMenuWindow closeAnimated:completion:], 7ff80785e932. The row goes dark again .01 before the end (7ff8079a09c2).
pub const FADE: Duration = Duration::from_millis(236);
const ROW_LEAVES: Duration = Duration::from_millis(226);

#[derive(Clone, Debug, Default)]
pub struct Item {
    pub label: String,
    /// Goes on after the label in the secondary colour: " (default)".
    pub note: String,
    pub checked: bool,
    pub icon: Option<String>,
    pub shortcut: String,
    pub sub: Vec<Item>,
    /// None: a heading or something that is not possible now, drawn grey.
    pub action: Option<Action>,
    separator: bool,
    heading: bool,
}

impl Item {
    pub fn new(label: impl Into<String>, action: Action) -> Self {
        Self { label: label.into(), action: Some(action), ..Default::default() }
    }
    pub fn off(label: impl Into<String>) -> Self {
        Self { label: label.into(), ..Default::default() }
    }
    pub fn heading(label: impl Into<String>) -> Self {
        Self { label: label.into(), heading: true, ..Default::default() }
    }
    pub fn sub(label: impl Into<String>, sub: Vec<Item>) -> Self {
        Self { label: label.into(), sub, ..Default::default() }
    }
    pub fn line() -> Self {
        Self { separator: true, ..Default::default() }
    }
    pub fn checked(self, checked: bool) -> Self {
        Self { checked, ..self }
    }
    pub fn icon(self, icon: &str) -> Self {
        Self { icon: Some(icon.into()), ..self }
    }
    pub fn key(self, shortcut: &str) -> Self {
        Self { shortcut: shortcut.into(), ..self }
    }
    pub fn is_heading(&self) -> bool {
        self.heading
    }
    pub fn is_line(&self) -> bool {
        self.separator
    }
    fn enabled(&self) -> bool {
        !self.separator && (self.action.is_some() || !self.sub.is_empty())
    }
    fn height(&self) -> f64 {
        if self.separator { LINE } else { ROW }
    }
    fn font(&self) -> (f64, &'static str) {
        if self.heading { (11., "Semi-Bold") } else { (13., "") }
    }
    /// The shortcut's modifiers, and its key.
    fn keys(&self) -> (Vec<Glyph>, &str) {
        let end = self.shortcut.char_indices().find(|(_, c)| !"⌃⌥⇧".contains(*c)).map_or(self.shortcut.len(), |(i, _)| i);
        (self.shortcut[..end].chars().filter_map(glyph).collect(), &self.shortcut[end..])
    }
}

/// A picture that AppKit puts in place of a character of a shortcut (__NSSpecialMenuMarkImageNames, 7ff80774ddf4): file, width, height, and how far its lower edge
/// is above the baseline.
type Glyph = (&'static str, f64, f64, f64);
fn glyph(c: char) -> Option<Glyph> {
    Some(match c {
        '⌃' => ("key-control", 12., 8., 3.),
        '⌥' => ("key-option", 13., 12., -1.),
        '⇧' => ("key-shift", 14., 12., -1.),
        '⌫' => ("key-delete", 14., 12., -1.),
        '⌦' => ("key-forward-delete", 14., 12., -1.),
        '↩' => ("key-return", 14., 12., -1.),
        '⎋' => ("key-escape", 13., 13., -2.),
        '⇥' => ("key-tab", 12., 10., 0.),
        '←' => ("key-left", 11., 11., 0.),
        '→' => ("key-right", 11., 11., 0.),
        '↑' => ("key-up", 11., 11., -1.),
        '↓' => ("key-down", 11., 11., -1.),
        '⇞' => ("key-page-up", 10., 12., -1.),
        '⇟' => ("key-page-down", 10., 12., -1.),
        _ => return None,
    })
}
/// The only character, if it has a picture.
fn single(key: &str) -> Option<Glyph> {
    let mut c = key.chars();
    c.next().filter(|_| c.next().is_none()).and_then(glyph)
}
fn key_width(key: &str) -> f64 {
    single(key).map_or_else(|| draw::measure(key, 13., "").ceil(), |g| g.1)
}

#[derive(Clone, Copy, Debug)]
pub enum Anchor {
    /// Beside a Dock icon: its middle along the Dock, and the edge of the menu counted from the Dock's edge of the monitor. The arrow is between them.
    Dock(Side, f64, f64),
    /// Top left corner.
    At(f64, f64),
    /// Opened by a click here.
    Pointer(f64, f64),
    /// A pop-up button: the title of the checked item is put over the one in the button, given by its left end and its middle.
    Over(f64, f64),
}

/// One open menu.
#[derive(Default)]
struct Level {
    /// The chosen row. The next level is its submenu.
    hover: Option<usize>,
    /// How far it is scrolled.
    up: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Watch {
    Wifi,
    Bluetooth,
}

pub struct Menu {
    /// Its rows are looked for as long as it is open.
    pub watch: Option<Watch>,
    pub items: Vec<Item>,
    pub anchor: Anchor,
    /// Taken by a bar or the Dock at the lower edge of the screen.
    pub below: f64,
    /// The button that opened the menu is still down, since then and there (from the lower left corner of the screen).
    pub held: Option<(Instant, (f64, f64))>,
    /// The pill behind the item of the bar that it belongs to.
    pub title: Option<Rect>,
    /// The menu and its open submenus. The menu itself is always there.
    levels: Vec<Level>,
    /// The submenu of the last level's row opens then.
    opens: Option<Instant>,
    aim: Option<Aim>,
    scroll: Option<Scroll>,
    /// What a touchpad has moved since the last step.
    wheel: f64,
    pressed: bool,
    /// A row was chosen.
    flash: Option<Instant>,
    closing: Option<Instant>,
    typed: (String, Option<Instant>),
}

/// While the pointer heads for the open submenu, the rows it crosses don't take over (-[NSMenuTrackingSession _mouseMovedDraggedEventHandler:], 7ff8077719ad).
#[derive(Clone, Copy)]
struct Aim {
    /// Of the row that has the submenu.
    level: usize,
    from: (f64, f64),
    since: Instant,
    /// It left the parent row.
    left: bool,
    /// Since it first headed there: .5 s later it is over.
    ends: Option<Instant>,
    /// Row below the pointer, and where that was noted.
    over: Option<usize>,
    rest: (f64, f64),
}

/// The pointer is at an edge of a menu that goes on there (-[NSMenuScrollView _autoScrollWithDirection:forEvent:], 7ff807bab625).
#[derive(Clone, Copy)]
struct Scroll {
    level: usize,
    down: bool,
    next: Instant,
    at: (f64, f64),
    /// Beyond the edge it becomes twice as fast after each .75 s.
    beyond: bool,
    since: Instant,
    times: f64,
}
const STEP: Duration = Duration::from_millis(60);
const FASTER: Duration = Duration::from_millis(750);
const NEAR: f64 = 20.; // of the edge

pub enum Outcome {
    Nothing,
    Redraw,
    Close,
    Run(Action),
}

/// -[NSContextMenuImpl _optimalSizeForMenuItemAtIndex:], 7ff80772639f: the widest title and the widest shortcut need not be in one row.
struct Columns {
    check: bool,
    image: bool,
    titles: f64,
    /// Of the keys, from the menu's right edge.
    keys: f64,
    w: f64,
}
fn columns(items: &[Item]) -> Columns {
    let (check, image) = (items.iter().any(|i| i.checked), items.iter().any(|i| i.icon.is_some()));
    let titles = items.iter().filter(|i| !i.separator).map(|i| (draw::measure(&i.label, i.font().0, i.font().1) + draw::measure(&i.note, i.font().0, i.font().1)).ceil()).fold(0., f64::max);
    let end = |i: &Item| {
        let (modifiers, key) = i.keys();
        if !i.sub.is_empty() { KEYS + 9. } else if key.is_empty() { 0. } else { KEYS + 1. + key_width(key) + modifiers.iter().map(|g| g.1).sum::<f64>() }
    };
    let keys = items.iter().map(|i| i.keys().1).filter(|k| !k.is_empty() && !word(k)).map(key_width).fold(0., f64::max);
    let shift = if check { CHECK } else { 0. } + if image { IMAGE } else { 0. };
    Columns { check, image, titles, keys: keys + 16., w: shift + titles + OUTER * 2. + items.iter().map(end).fold(0., f64::max) }
}
/// "Space" is not in the column of the other keys.
fn word(key: &str) -> bool {
    key.chars().count() > 3
}

fn height(items: &[Item]) -> f64 {
    2. * PAD + items.iter().map(Item::height).sum::<f64>()
}
fn row(items: &[Item], body: Rect, index: usize) -> Rect {
    rect(body.x, body.y + PAD + items[..index].iter().map(Item::height).sum::<f64>(), body.w, items[index].height())
}
fn hit(items: &[Item], body: Rect, at: (f64, f64)) -> Option<usize> {
    if !body.has(at) { None } else { (0..items.len()).find(|&i| row(items, body, i).has(at) && items[i].enabled()) }
}

impl Menu {
    pub fn new(items: Vec<Item>, anchor: Anchor) -> Self {
        Self {
            watch: None, items, anchor, below: 0., held: None, title: None, levels: vec![Level::default()], opens: None, aim: None, scroll: None, wheel: 0., pressed: false, flash: None,
            closing: None, typed: Default::default(),
        }
    }

    /// The rows of the menu, or of an open submenu.
    fn rows(&self, level: usize) -> &[Item] {
        self.levels[..level].iter().fold(&self.items, |items, l| l.hover.and_then(|i| items.get(i)).map_or(items, |i| &i.sub))
    }
    fn last(&self) -> usize {
        self.levels.len() - 1
    }
    /// The level that has the chosen row.
    fn active(&self) -> usize {
        self.levels.iter().rposition(|l| l.hover.is_some()).unwrap_or(0)
    }

    /// Other rows, while it is open: what is chosen stays, as long as it is there.
    pub fn replace(&mut self, items: Vec<Item>) {
        let mut titles = vec![];
        for n in 0..self.levels.len() {
            titles.push(self.levels[n].hover.and_then(|i| Some((i, self.rows(n).get(i)?.label.clone()))));
        }
        self.items = items;
        for (n, title) in titles.into_iter().enumerate() {
            let rows = self.rows(n);
            let found = title.and_then(|(i, t)| if rows.get(i).is_some_and(|r| r.label == t) { Some(i) } else { rows.iter().position(|r| r.label == t) });
            let found = found.filter(|&i| rows[i].enabled());
            let open = found.is_some_and(|i| !rows[i].sub.is_empty());
            self.levels[n].hover = found;
            if !open {
                self.levels.truncate(n + 1);
                self.opens = None;
                break;
            }
        }
        self.aim = None;
    }

    fn place(&self, (sw, sh): (f64, f64)) -> Vec<Rect> {
        let widest = sw - 2. * EDGE;
        let highest = sh - self.below - 2. * EDGE;
        let (w, full) = (columns(&self.items).w.min(widest), height(&self.items));
        let h = full.min(highest);
        let across = |v: f64, size: f64| v.min(sw - EDGE - size).max(EDGE);
        let down = |v: f64, size: f64| v.min(sh - self.below - EDGE - size).max(EDGE);
        let main = match self.anchor {
            Anchor::Dock(Side::Bottom, x, up) => {
                let h = full.min((sh - up).floor() - EDGE);
                rect(across((x + 0.5).floor() - OFFSET, w), (sh - up - h).round(), w, h)
            }
            Anchor::Dock(side, y, away) => rect(if side == Side::Left { away.round() } else { (sw - away - w).round() }, down((y + 0.5).floor() - OFFSET, h), w, h),
            Anchor::Over(x, y) => {
                let at = self.items.iter().position(|i| i.checked).unwrap_or(0);
                let c = columns(&self.items);
                let left = OUTER + if c.check { CHECK } else { 0. } + if c.image { IMAGE } else { 0. };
                rect(across((x - left).round(), w), down((y - 12.).round() - row(&self.items, rect(0., 0., w, h), at).y, h), w, h)
            }
            // Never over the bar that it hangs from
            Anchor::At(x, y) => {
                let y = y.round().max(EDGE);
                rect(across(x.round(), w), y, w, full.min((sh - self.below - EDGE - y).max(ROW + 2. * PAD)))
            }
            // The first row begins 1 above the pointer. Without room on the right the menu is on its left (menu_place_probe.m).
            Anchor::Pointer(x, y) => {
                let right = x.floor() + 1.;
                rect(across(if right + w > sw - EDGE { x.floor() - w } else { right }, w), down(y.ceil() - 1. - PAD, h), w, h)
            }
        };
        let mut all = vec![main];
        for n in 1..self.levels.len() {
            let (parent, items) = (all[n - 1], self.rows(n));
            let (w, h) = (columns(items).w.min(widest), height(items).min(highest));
            // _positionSubmenuHorizontally:… (7ff8078647a4) and …Vertically:… (7ff807864812)
            let right = parent.x + parent.w - 5.;
            let x = if right + w > sw - EDGE { (parent.x - w + 5.).max(EDGE) } else { right };
            let y = self.levels[n - 1].hover.map_or(parent.y, |i| self.row_at(n - 1, parent, i).y);
            all.push(rect(x, down(y - PAD, h), w, h));
        }
        all
    }

    /// Where a row is now, which may be outside the menu.
    fn row_at(&self, level: usize, body: Rect, index: usize) -> Rect {
        let r = row(self.rows(level), body, index);
        rect(r.x, r.y - self.up(level, body), r.w, r.h)
    }
    /// How far it can be scrolled.
    fn hidden(&self, level: usize, body: Rect) -> f64 {
        (height(self.rows(level)) - body.h).max(0.)
    }
    fn up(&self, level: usize, body: Rect) -> f64 {
        self.levels[level].up.min(self.hidden(level, body))
    }
    /// The rows are seen here: an arrow as high as a row (createScrollPositionIndicators, 7ff807721285) is at each end where there are more.
    fn window(&self, level: usize, body: Rect) -> Rect {
        let (up, hidden) = (self.up(level, body), self.hidden(level, body));
        let (above, under) = (if up > 0. { ROW } else { 0. }, if up < hidden { ROW } else { 0. });
        rect(body.x, body.y + above, body.w, (body.h - above - under).max(0.))
    }
    fn hit(&self, level: usize, body: Rect, at: (f64, f64)) -> Option<usize> {
        if !self.window(level, body).has(at) { None } else { hit(self.rows(level), rect(body.x, body.y - self.up(level, body), body.w, height(self.rows(level))), at) }
    }
    fn scroll_to(&mut self, level: usize, body: Rect, up: f64) -> bool {
        let (old, hidden) = (self.up(level, body), self.hidden(level, body));
        // Not a few points short of an end, where an arrow would cover more than it promises
        let up = if up < 5. { 0. } else if up > hidden - 5. { hidden } else { up };
        self.levels[level].up = up;
        up != old
    }
    /// After a key.
    fn show_chosen(&mut self, size: (f64, f64)) {
        let level = self.active();
        let Some(i) = self.levels[level].hover else { return };
        let body = self.place(size)[level];
        let r = row(self.rows(level), body, i);
        let (from, up, hidden) = (r.y - body.y, self.up(level, body), self.hidden(level, body));
        if hidden == 0. {
            return;
        }
        if from - up < ROW + PAD {
            self.scroll_to(level, body, from - ROW - PAD);
        } else if from + r.h - up > body.h - ROW - PAD {
            self.scroll_to(level, body, from + r.h - body.h + ROW + PAD);
        }
    }

    pub fn scene(&self, look: Look, icons: &Icons, size: (f64, f64)) -> Result<Scene, cairo::Error> {
        self.scene_with(look, icons, size, self.title)
    }

    /// `title`: the pill behind the menu bar's title.
    pub fn scene_with(&self, look: Look, icons: &Icons, size: (f64, f64), title: Option<Rect>) -> Result<Scene, cairo::Error> {
        let places = self.place(size);
        let main = places[0];
        let area = places[1..].iter().copied().chain(title).fold(main, Rect::union);
        let (mut scene, c) = Scene::new(look, area.grown(ARROW + 1.))?;
        if let Some(t) = title {
            scene.glass(&c, t, crate::bar::radius(), Recipe::Title);
        }
        scene.glass(&c, main, RADIUS, Recipe::Menu);
        if let Anchor::Dock(side @ (Side::Left | Side::Right), y, _) = self.anchor {
            let (m, y) = (main, (y + 0.5).floor().clamp(main.y + 14., main.y + main.h - 14.));
            let (edge, out) = if side == Side::Left { (m.x, -1.) } else { (m.x + m.w, 1.) };
            scene.glass(&c, rect(edge.min(edge + out * ARROW), y - 13., ARROW, 26.), 0., Recipe::Arrow);
            if look.plain {
                c.save()?;
                c.translate(edge, y);
                c.rotate(-out * std::f64::consts::FRAC_PI_2);
                arrow(&c, look, 0., 0.);
                c.restore()?;
            }
        }
        if let Anchor::Dock(Side::Bottom, x, _) = self.anchor {
            let x = (x + 0.5).floor().clamp(main.x + 14., main.x + main.w - 14.);
            scene.glass(&c, rect(x - 13., main.y + main.h, 26., ARROW), 0., Recipe::Arrow);
            if look.plain {
                arrow(&c, look, x, main.y + main.h);
            }
        }
        let dark = self.flash.is_some_and(|t| t.elapsed() < DARK) || self.closing.is_some_and(|t| t.elapsed() >= ROW_LEAVES);
        let active = self.active();
        for (n, &body) in places.iter().enumerate() {
            if n > 0 {
                scene.glass(&c, body, RADIUS, Recipe::Menu);
            }
            let chosen = self.levels[n].hover.filter(|_| n < active || !dark).map(|i| (i, n < active));
            let (seen, up) = (self.window(n, body), self.up(n, body));
            if seen.h == body.h {
                paint(&c, &mut scene, look, icons, self.rows(n), body, seen, chosen);
                continue;
            }
            c.save()?;
            c.rectangle(seen.x, seen.y, seen.w, seen.h);
            c.clip();
            paint(&c, &mut scene, look, icons, self.rows(n), rect(body.x, body.y - up, body.w, body.h), seen, chosen);
            c.restore()?;
            for (there, y, name) in [(seen.y > body.y, body.y + ROW / 2., "chevron-up"), (seen.y + seen.h < body.y + body.h, body.y + body.h - ROW / 2., "chevron-down")] {
                if there {
                    symbols::menu(&c, name, body.x + body.w / 2., y, look.label());
                }
            }
        }
        Ok(scene)
    }

    /// Shows the chosen row's blink from now on. Nothing else works any more.
    pub fn flash(&mut self) {
        self.flash = Some(Instant::now());
    }
    pub fn flashing(&self) -> bool {
        self.flash.is_some()
    }
    pub fn close(&mut self) {
        self.closing = Some(Instant::now());
    }

    fn hover(&mut self, level: usize, row: Option<usize>, now: Instant) {
        if self.levels[level].hover != row || row.is_none() {
            self.levels.truncate(level + 1);
            self.levels[level].hover = row;
            self.opens = row.filter(|&i| !self.rows(level)[i].sub.is_empty()).map(|_| now + DELAY);
        }
    }
    /// The submenu of the last level's row. False if there is none.
    fn open(&mut self) -> bool {
        self.opens = None;
        let there = self.parent();
        if there {
            self.levels.push(Level::default());
        }
        there
    }

    /// When `tick` has something to do.
    pub fn next(&self) -> Option<Instant> {
        [self.opens, self.aim.and_then(|a| a.ends), self.scroll.map(|s| s.next)].into_iter().flatten().min()
    }
    pub fn tick(&mut self, size: (f64, f64), now: Instant) -> bool {
        if self.opens.is_some_and(|t| t <= now) {
            return self.open();
        }
        if let Some(a) = self.aim.filter(|a| a.ends.is_some_and(|t| t <= now)) {
            self.aim = None;
            let body = self.place(size)[a.level];
            self.hover(a.level, self.hit(a.level, body, a.rest), now);
            return true;
        }
        if let Some(mut s) = self.scroll.filter(|s| s.next <= now) {
            if !s.beyond {
                s.times = 1.;
            } else if now - s.since >= FASTER && s.times <= 8. {
                (s.times, s.since) = (s.times * 2., now);
            }
            s.next = now + STEP;
            let body = self.place(size)[s.level];
            let by = ROW * s.times;
            let moved = self.scroll_to(s.level, body, self.up(s.level, body) + if s.down { by } else { -by });
            self.scroll = Some(s).filter(|_| moved);
            if moved {
                let row = self.hit(s.level, body, s.at);
                self.hover(s.level, row, now);
            }
            return moved;
        }
        false
    }

    /// Whether the pointer is where a menu scrolls by itself (within 20 of the edge, or beyond it: -[NSMenuScrollView canBeginAutoScrollWithEvent:]).
    fn at_edge(&mut self, places: &[Rect], at: (f64, f64), now: Instant) {
        let level = places.iter().rposition(|b| b.has(at)).unwrap_or(self.last());
        let body = places[level];
        let (up, hidden) = (self.up(level, body), self.hidden(level, body));
        let inside = at.0 >= body.x && at.0 <= body.x + body.w;
        let (above, under) = (inside && up > 0. && at.1 <= body.y + NEAR, inside && up < hidden && at.1 >= body.y + body.h - NEAR);
        if !above && !under {
            self.scroll = None;
            return;
        }
        let beyond = if above { at.1 <= body.y } else { at.1 >= body.y + body.h - 1. };
        let old = self.scroll.filter(|s| s.level == level && s.down == under);
        self.scroll = Some(old.map_or(Scroll { level, down: under, next: now, at, beyond, since: now, times: 1. }, |s| Scroll { at, beyond, ..s }));
    }

    /// The wheel, in steps, or a touchpad, in points (-[NSMenuScrollView _handleScrollEvent:], 7ff807baac5c).
    pub fn wheel(&mut self, size: (f64, f64), at: (f64, f64), by: f64, steps: Option<f64>, now: Instant) -> Outcome {
        let places = self.place(size);
        let Some(level) = places.iter().rposition(|b| b.has(at)) else { return Outcome::Nothing };
        if self.hidden(level, places[level]) == 0. {
            return Outcome::Nothing;
        }
        let rows = match steps {
            Some(s) => s.round(),
            None => {
                self.wheel += by;
                if self.wheel.abs() <= 10. {
                    return Outcome::Nothing;
                }
                let d = std::mem::take(&mut self.wheel);
                (d.abs() / ROW).floor().max(1.) * d.signum()
            }
        };
        self.scroll = None;
        self.aim = None;
        if !self.scroll_to(level, places[level], self.up(level, places[level]) + rows * ROW) {
            return Outcome::Nothing;
        }
        self.hover(level, self.hit(level, places[level], at), now);
        Outcome::Redraw
    }

    fn chosen(&self) -> Vec<Option<usize>> {
        self.levels.iter().map(|l| l.hover).collect()
    }

    pub fn point(&mut self, size: (f64, f64), at: (f64, f64), now: Instant) -> Outcome {
        let before = self.chosen();
        let places = self.place(size);
        self.at_edge(&places, at, now);
        let on = places.iter().rposition(|b| b.has(at));
        let level = on.unwrap_or(0);
        let over = on.and_then(|n| self.hit(n, places[n], at));
        let keeps = on.is_some() && level < self.last() && self.levels[level].hover.is_some_and(|parent| {
            let row = self.row_at(level, places[level], parent);
            self.aims(level, places[level + 1], row, over, at, now)
        });
        if keeps {
            self.levels.truncate(level + 2);
            self.levels[level + 1].hover = None;
        } else if !(on.is_none() && self.scroll.is_some()) {
            // On its own row, the open submenu has nothing chosen any more
            if self.levels[level].hover == over && level < self.last() {
                self.levels.truncate(level + 2);
                self.levels[level + 1].hover = None;
                self.opens = None;
            }
            self.hover(level, over, now);
            let parent = self.levels[level].hover.is_some_and(|i| !self.rows(level)[i].sub.is_empty());
            self.aim = Some(Aim { level, from: at, since: now, left: false, ends: None, over, rest: at }).filter(|_| parent);
        }
        if before == self.chosen() { Outcome::Nothing } else { Outcome::Redraw }
    }

    fn aims(&mut self, level: usize, sub: Rect, parent: Rect, over: Option<usize>, at: (f64, f64), now: Instant) -> bool {
        let Some(a) = self.aim.as_mut().filter(|a| a.level == level) else { return false };
        if !parent.has(at) {
            a.left = true;
        } else if a.left {
            return false;
        }
        // Within 15 degrees of the lines to the submenu's near corners.
        let side = if sub.x + sub.w / 2. > parent.x + parent.w / 2. { 1. } else { -1. };
        let near = if side > 0. { sub.x } else { sub.x + sub.w };
        let angle = |x: f64, y: f64| (y - a.from.1).atan2((x - a.from.0) * side).to_degrees();
        let now_at = angle(at.0, at.1);
        if (at.0 - a.from.0) * side <= 0. || now_at < angle(near, sub.y) - 15. || now_at > angle(near, sub.y + sub.h) + 15. {
            return false;
        }
        a.ends.get_or_insert(now + Duration::from_millis(500));
        let since = now - a.since;
        if since >= Duration::from_secs(1) {
            return false;
        }
        if over != a.over {
            (a.over, a.rest, a.since) = (over, at, now);
        } else if (at.0 - a.rest.0).abs() + (at.1 - a.rest.1).abs() > 3. {
            a.rest = at;
        } else if since >= Duration::from_millis(400) {
            return false;
        }
        true
    }

    pub fn press(&mut self, size: (f64, f64), at: (f64, f64), now: Instant) -> Outcome {
        self.aim = None;
        let moved = self.point(size, at, now);
        self.pressed = self.place(size).iter().any(|b| b.has(at));
        if self.pressed { moved } else { Outcome::Close }
    }

    /// Rows are chosen when the button is let go. The button that opened the menu counts after .5 s, or if it moved by more than 10.
    pub fn release(&mut self, size: (f64, f64), at: (f64, f64), now: Instant) -> Outcome {
        let opener = self.held.take().map(|(since, from)| now - since >= Duration::from_millis(500) || (at.0 - from.0).abs() + (at.1 - size.1 - from.1).abs() > 10.);
        if !(std::mem::take(&mut self.pressed) || opener == Some(true)) {
            return Outcome::Nothing;
        }
        self.aim = None;
        self.point(size, at, now);
        if !self.place(size).iter().any(|b| b.has(at)) {
            return if opener.is_some() { Outcome::Close } else { Outcome::Nothing };
        }
        // -[NSCocoaMenuImpl shouldDismissOnEvent:withTracking:] 7ff8079a201f: once the button was held or moved, letting it go closes the menu wherever that is
        match self.choose() {
            Outcome::Run(a) => Outcome::Run(a),
            _ if opener.is_some() => Outcome::Close,
            other => other,
        }
    }

    fn choose(&mut self) -> Outcome {
        let level = self.active();
        let Some(item) = self.levels[level].hover.and_then(|i| self.rows(level).get(i)) else { return Outcome::Nothing };
        if let Some(a) = &item.action {
            return Outcome::Run(a.clone());
        }
        if level == self.last() && self.open() { Outcome::Redraw } else { Outcome::Nothing }
    }

    /// The last level's row has a submenu.
    fn parent(&self) -> bool {
        let n = self.last();
        self.levels[n].hover.and_then(|i| self.rows(n).get(i)).is_some_and(|i| i.enabled() && !i.sub.is_empty())
    }

    /// Left and Right move inside this menu and not to the next one.
    pub fn takes(&self, key: &Key) -> bool {
        let n = self.active();
        *key == Key::Left && n > 0 || *key == Key::Right && self.levels[n].hover.is_some_and(|i| !self.rows(n)[i].sub.is_empty())
    }

    pub fn key(&mut self, size: (f64, f64), key: &Key) -> Outcome {
        let step = |items: &[Item], from: Option<usize>, down: bool| {
            let n = items.len();
            let start = from.unwrap_or(if down { n.max(1) - 1 } else { 0 });
            (1..=n).map(|d| if down { (start + d) % n } else { (start + n - d) % n }).find(|&i| items[i].enabled())
        };
        let level = self.active();
        let go = |menu: &mut Self, from: Option<usize>, down: bool| {
            let to = step(menu.rows(level), from.and(menu.levels[level].hover), down);
            // The keyboard opens no submenu by passing its row.
            menu.choose_row(level, to);
        };
        let parent = self.levels[level].hover.is_some_and(|i| !self.rows(level)[i].sub.is_empty());
        match key {
            Key::Escape => return Outcome::Close,
            Key::Return | Key::Right if parent => {
                if level == self.last() {
                    self.open();
                }
                self.opens = None;
                let first = step(self.rows(level + 1), None, true);
                self.levels[level + 1].hover = first;
            }
            Key::Return => return self.choose(),
            Key::Down | Key::Up => go(self, Some(0), *key == Key::Down),
            Key::Home => go(self, None, true),
            Key::End => go(self, None, false),
            Key::Left if level > 0 => self.levels.truncate(level),
            Key::Text(t) => {
                // UCTypeSelect: letters typed soon after each other are one word. The time is not AppKit's, which follows the key repeat setting.
                let now = Instant::now();
                if self.typed.1.is_none_or(|t| now - t > Duration::from_secs(1)) {
                    self.typed.0.clear();
                }
                self.typed.0.push_str(&t.to_lowercase());
                self.typed.1 = Some(now);
                let Some(i) = self.rows(level).iter().position(|i| i.enabled() && i.label.to_lowercase().starts_with(&self.typed.0)) else { return Outcome::Nothing };
                self.choose_row(level, Some(i));
            }
            _ => return Outcome::Nothing,
        }
        self.scroll = None;
        self.show_chosen(size);
        Outcome::Redraw
    }
    fn choose_row(&mut self, level: usize, row: Option<usize>) {
        self.levels.truncate(level + 1);
        self.levels[level].hover = row;
        (self.opens, self.aim) = (None, None);
    }
}

/// How much of a closing menu is there, `t` from 0 to 1.
pub fn fading(t: f64) -> f64 {
    1. - layout::bezier((0.25, 0.1, 0.25, 1.), t)
}

/// How far the arrow is from the menu's left edge if there is room (HIMenuView::GetPopupWithCalloutFrame, 0x7ff80fc33dbc).
const OFFSET: f64 = 27.;
pub const ARROW: f64 = 10.;

/// Without the plugin. With it, the arrow is made of the menu's own glass, as on macOS: Glass.cpp, menuOutline(), which has the same four numbers.
fn arrow(c: &Context, look: Look, x: f64, y: f64) {
    const HALF: f64 = 14.39;
    const FOOT: f64 = 7.8;
    const TIP: f64 = 5.46;
    const STEEP: f64 = 0.88168;
    let up = -std::f64::consts::FRAC_PI_2;
    c.new_path();
    c.arc(x - HALF, y + FOOT, FOOT, up, up + STEEP);
    c.arc_negative(x, y + 9.873 - TIP, TIP, STEEP - up, -STEEP - up);
    c.arc(x + HALF, y + FOOT, FOOT, up - STEEP, up);
    c.close_path();
    let v = if look.dark { 0.2 } else { 0.93 };
    draw::colour(c, (v, v, v, 0.96));
    let _ = c.fill();
}

/// `chosen`: the row, and whether the pointer is in its submenu. Only what is in `seen` is drawn.
#[allow(clippy::too_many_arguments)]
fn paint(c: &Context, scene: &mut Scene, look: Look, icons: &Icons, items: &[Item], body: Rect, seen: Rect, chosen: Option<(usize, bool)>) {
    let columns = columns(items);
    let shift = if columns.check { CHECK } else { 0. };
    for (i, item) in items.iter().enumerate() {
        let r = row(items, body, i);
        if r.y + r.h <= seen.y || r.y >= seen.y + seen.h {
            continue;
        }
        if item.separator {
            draw::line(c, r.x + OUTER, r.y + (LINE / 2.).floor(), r.w - 2. * OUTER, look.separator());
            continue;
        }
        let here = chosen.filter(|c| c.0 == i).map(|c| c.1);
        if let Some(open) = here {
            let (from, to) = (r.y.max(seen.y), (r.y + r.h).min(seen.y + seen.h));
            scene.glass(c, rect(r.x + 5., from, r.w - 10., to - from), 7., if open { Recipe::RowOpen } else { Recipe::Row });
        }
        let white = here == Some(false);
        let ink = if white { (1., 1., 1., 1.) } else if item.enabled() { look.label() } else { look.tertiary() };
        let base = r.y + 17.;
        // The middle of a picture that stands on the baseline.
        let picture = |c: &Context, (name, w, h, up): Glyph, x: f64, ink: draw::Rgba| symbols::menu(c, name, x + w / 2., base - up - h / 2., ink);
        if item.checked {
            symbols::menu(c, "check", r.x + if columns.image { 14. } else { 15. }, r.y + 12.5, ink);
        }
        if let Some(icon) = &item.icon {
            let x = r.x + OUTER + shift;
            if icon == WINDOW {
                symbols::menu(c, "window", x + 8., r.y + 12., ink);
            } else {
                draw::image(c, icons.get(icon), rect(x, r.y + 4., 16., 16.), 1.);
            }
        }
        let right = r.x + r.w;
        if !item.sub.is_empty() {
            picture(c, ("chevron", 9., 12., -1.), right - 25., ink);
        } else if !item.shortcut.is_empty() {
            let grey = if white { ink } else { look.tertiary() };
            let (modifiers, key) = item.keys();
            let mut x = right - if word(key) { key_width(key) + 20. } else { columns.keys };
            match single(key) {
                Some(g) => picture(c, g, x, grey),
                None => _ = draw::text(c, key, 13., "", (x + 2., base), None, grey),
            }
            for g in modifiers.into_iter().rev() {
                x -= g.1;
                picture(c, g, x, grey);
            }
        }
        let (size, weight) = item.font();
        let x = r.x + OUTER + shift + if columns.image { IMAGE } else { 0. };
        draw::text(c, &item.label, size, weight, (x, base), Some(columns.titles.min(r.w) + 1.), ink);
        if !item.note.is_empty() {
            let grey = if white { ink } else { look.secondary() };
            draw::text(c, &item.note, size, weight, (x + draw::measure(&item.label, size, weight), base), None, grey);
        }
    }
}

/// Icon of the rows that stand for windows.
pub const WINDOW: &str = "(window)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rows_keys_and_submenus() {
        let sub = vec![Item::new("a", Action::Shell("a".into())), Item::new("b", Action::Shell("b".into()))];
        let mut m = Menu::new(vec![Item::off("x"), Item::line(), Item::new("y", Action::Shell("y".into())), Item::sub("z", sub)], Anchor::At(100., 100.));
        assert_eq!(height(&m.items), 5. + 24. * 3. + 11. + 5.);
        let (size, now) = ((1920., 1080.), Instant::now());
        let click = |m: &mut Menu, at, now| {
            let o = m.press(size, at, now);
            if matches!(o, Outcome::Close) { o } else { m.release(size, at, now) }
        };
        assert!(matches!(click(&mut m, (110., 110.), now), Outcome::Nothing)); // disabled
        assert!(matches!(click(&mut m, (110., 145.), now), Outcome::Run(Action::Shell(a)) if a == "y"));
        assert!(matches!(click(&mut m, (50., 50.), now), Outcome::Close));
        m.key(size, &Key::Down); // from nothing to y or z
        m.point(size, (110., 170.), now);
        assert!(m.place(size).len() == 1 && !m.tick(size, now + Duration::from_millis(199)));
        assert!(m.next() == Some(now + DELAY) && m.tick(size, now + DELAY));
        let sub = m.place(size)[1];
        // Upwards over another row, but towards the submenu; then the pointer rests there.
        let up = now + DELAY + Duration::from_millis(10);
        m.items[3].sub.resize(9, Item::new("c", Action::Close));
        m.point(size, (sub.x - 20., 165.), up);
        m.point(size, (sub.x - 6., 162.), up + Duration::from_millis(10));
        assert!(m.levels.len() == 2 && m.levels[0].hover == Some(3));
        assert!(m.tick(size, up + Duration::from_millis(511)) && m.levels.len() == 1 && m.levels[0].hover == Some(2));
        m.point(size, (110., 170.), up);
        m.tick(size, up + DELAY);
        assert!(matches!(click(&mut m, (sub.x + 20., sub.y + 5. + 30.), up + DELAY), Outcome::Run(Action::Shell(a)) if a == "b"));
        m.key(size, &Key::Up);
        assert!(matches!(m.key(size, &Key::Return), Outcome::Run(Action::Shell(a)) if a == "a"));
        assert!(matches!(m.key(size, &Key::Escape), Outcome::Close));
        m.key(size, &Key::Text("Z".into()));
        assert!(m.levels[0].hover == Some(3));
    }

    #[test]
    fn deeper_and_longer() {
        let act = |t: &str| Item::new(t, Action::Shell(t.into()));
        let (size, now) = ((800., 600.), Instant::now());
        let deep = || vec![Item::sub("1", vec![Item::sub("2", vec![act("3"), act("4")])]), Item::sub("long", (0..40).map(|i| act(&format!("row {i}"))).collect())];
        let mut m = Menu::new(deep(), Anchor::At(10., 30.));
        for k in [Key::Down, Key::Right, Key::Right, Key::Down] {
            m.key(size, &k);
        }
        assert!(m.levels.len() == 3 && m.takes(&Key::Left) && !m.takes(&Key::Right));
        m.replace(deep());
        assert!(matches!(m.key(size, &Key::Return), Outcome::Run(Action::Shell(a)) if a == "4"));
        let mut other = deep();
        other[0].sub.clear();
        m.replace(other);
        assert!(m.levels.len() == 1);
        m = Menu::new(deep(), Anchor::At(10., 30.));
        for k in [Key::Up, Key::Right, Key::End] {
            m.key(size, &k);
        }
        let body = m.place(size)[1];
        assert!(body.y == 6. && body.h == 588. && m.up(1, body) == 40. * 24. + 10. - 588.);
        assert!(m.window(1, body).y == body.y + 24. && m.window(1, body).h == body.h - 24.);
        // At the arrow above: one row, then another .06 s later. Beyond the edge it becomes faster.
        let (up, x) = (m.up(1, body), body.x + 20.);
        m.point(size, (x, body.y + 10.), now);
        assert!(m.tick(size, now) && m.up(1, body) == up - 24. && !m.tick(size, now + Duration::from_millis(59)));
        assert!(m.tick(size, now + STEP) && m.up(1, body) == up - 48.);
        m.point(size, (x, body.y - 1.), now + STEP);
        assert!(m.levels.len() == 2 && m.tick(size, now + FASTER) && m.up(1, body) == up - 96.);
        m.point(size, (x, 300.), now);
        assert!(m.scroll.is_none() && m.levels[1].hover.is_some());
        assert!(matches!(m.wheel(size, (x, 300.), 15., Some(1.), now), Outcome::Redraw) && m.up(1, body) == up - 72.);
        assert!(matches!(m.wheel(size, (x, 300.), 6., None, now), Outcome::Nothing) && matches!(m.wheel(size, (x, 300.), 6., None, now), Outcome::Redraw));
    }

    #[test]
    fn places() {
        // Where macOS puts a menu of 58 by 106. The numbers of rows and the width are ours.
        let size = (1920., 1080.);
        let at = |x, y| {
            let mut m = Menu::new((0..4).map(|_| Item::new("Row", Action::Close)).collect(), Anchor::Pointer(x, y));
            m.below = 90.;
            m.place(size)[0]
        };
        let w = at(600., 400.).w;
        assert_eq!((at(600., 400.).x, at(600., 400.).y), (601., 394.));
        assert_eq!((at(600.5, 400.5).x, at(600.5, 400.5).y), (601., 395.));
        assert_eq!(at(1900., 400.).x + w, 1900.);
        assert_eq!(at(1919., 1079.).x + w, 1914.);
        assert_eq!((at(1., 5.).x, at(1., 5.).y), (6., 6.));
        assert_eq!(at(600., 1070.).y, 878.);
    }
}
