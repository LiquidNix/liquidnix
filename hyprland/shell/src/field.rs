//! One line of text that is edited: NSTextField and NSSecureTextField with the field editor's keys.
use crate::{controls, draw::{self, Look, Rect, rect}, keys::Key, window::{Pressed, Wish}};
use cairo::Context;
use std::time::{Duration, Instant};

const SHIFT: u32 = 1;
const CONTROL: u32 = 4;
const ALT: u32 = 8;
const META: u32 = 64;
/// The bezel's inside starts 4 in, and the text container of the field editor adds 2.
const INSET: f64 = 6.;

pub struct Field {
    text: String,
    /// Places in the text, in bytes: the insertion point and the other end of the selection.
    caret: usize,
    anchor: usize,
    /// Without a bezel and at the right, as in the rows of a form.
    plain: bool,
    /// A plain one ends at the right, as in rows of settings, unless it is this.
    left: bool,
    /// Shows dots, and gives nothing to the clipboard.
    pub secret: bool,
    /// How far the text is moved to the left to keep the insertion point in sight.
    shift: f64,
    dragging: bool,
    blink: Instant,
    past: Vec<(String, usize)>,
}

impl Field {
    pub fn new(text: &str, secret: bool) -> Self {
        Self { text: text.into(), caret: text.len(), anchor: text.len(), plain: false, left: false, secret, shift: 0., dragging: false, blink: Instant::now(), past: vec![] }
    }
    #[allow(dead_code)] // for Settings
    pub fn plain(self) -> Self {
        Self { plain: true, ..self }
    }
    /// Without a bezel too, and it begins at the left.
    #[allow(dead_code)]
    pub fn bare(self) -> Self {
        Self { left: true, ..self.plain() }
    }
    /// From the field's left edge to its text, before that is moved.
    fn inset(&self, r: Rect) -> f64 {
        if self.left { 0. } else if self.plain { (r.w - self.place(self.text.len())).max(0.) } else { INSET }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    fn selected(&self) -> std::ops::Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }
    /// As when Tab comes to a field.
    pub fn select_all(&mut self) {
        (self.anchor, self.caret, self.blink) = (0, self.text.len(), Instant::now());
    }
    /// The first so many bytes, as when a name is edited without its ending.
    #[allow(dead_code)] // for the Finder
    pub fn select_first(&mut self, end: usize) {
        (self.anchor, self.caret, self.blink) = (0, end.min(self.text.len()), Instant::now());
    }
    fn put(&mut self, text: &str) {
        let range = self.selected();
        self.past.push((self.text.clone(), self.caret));
        // One line: a pasted end of line is nothing at the end and a space elsewhere
        let clean: String = text.trim_end_matches(['\n', '\r']).chars().map(|c| if c.is_control() { ' ' } else { c }).collect();
        self.text.replace_range(range.clone(), &clean);
        self.caret = range.start + clean.len();
        self.anchor = self.caret;
    }
    pub fn paste(&mut self, text: &str) {
        self.put(text);
        self.blink = Instant::now();
    }
    fn next(&self, from: usize, forward: bool, word: bool) -> usize {
        let step = |at: usize| if forward { self.text[at..].chars().next().map_or(at, |c| at + c.len_utf8()) } else { self.text[..at].chars().next_back().map_or(at, |c| at - c.len_utf8()) };
        if !word {
            return step(from);
        }
        if self.secret {
            return if forward { self.text.len() } else { 0 }; // where words end is not told
        }
        let letter = |at: usize| if forward { self.text[at..].chars().next() } else { self.text[..at].chars().next_back() }.is_some_and(char::is_alphanumeric);
        let mut at = from;
        while step(at) != at && !letter(at) {
            at = step(at);
        }
        while step(at) != at && letter(at) {
            at = step(at);
        }
        at
    }
    /// True if the text is another one afterwards. Keys that mean something else to the window (Return, Escape, Tab) are not asked for here.
    pub fn key(&mut self, k: &Pressed, wish: &mut Wish) -> bool {
        self.blink = Instant::now();
        wish.redraw = true;
        let (before, command) = (self.text.clone(), k.down & (CONTROL | META) != 0);
        let line = k.down & META != 0;
        let word = k.down & (CONTROL | ALT) != 0;
        let go = |s: &mut Self, to: usize| {
            s.caret = to;
            if k.down & SHIFT == 0 {
                s.anchor = to;
            }
        };
        match &k.key {
            Key::Left if k.down & SHIFT == 0 && !self.selected().is_empty() && !command && !word => go(self, self.selected().start),
            Key::Right if k.down & SHIFT == 0 && !self.selected().is_empty() && !command && !word => go(self, self.selected().end),
            Key::Left => go(self, if line { 0 } else { self.next(self.caret, false, word) }),
            Key::Right => go(self, if line { self.text.len() } else { self.next(self.caret, true, word) }),
            Key::Home | Key::Up => go(self, 0),
            Key::End | Key::Down => go(self, self.text.len()),
            Key::Backspace | Key::Delete => {
                if self.selected().is_empty() {
                    let forward = k.key == Key::Delete;
                    self.anchor = if line { if forward { self.text.len() } else { 0 } } else { self.next(self.caret, forward, word) };
                }
                if !self.selected().is_empty() {
                    self.put("");
                }
            }
            Key::Text(t) if !command => self.put(t),
            _ if command => {
                let Key::Text(letter) = &k.plain else { return false };
                match letter.to_lowercase().as_str() {
                    "a" => self.select_all(),
                    "v" => wish.paste = true,
                    "c" | "x" if !self.secret && !self.selected().is_empty() => {
                        wish.copy = Some(self.text[self.selected()].to_string());
                        if letter.eq_ignore_ascii_case("x") {
                            self.put("");
                        }
                    }
                    "z" => {
                        if let Some((text, caret)) = self.past.pop() {
                            (self.text, self.caret, self.anchor) = (text, caret, caret);
                        }
                    }
                    _ => {}
                }
            }
            _ => {}
        }
        before != self.text
    }

    fn shown(&self, to: usize) -> String {
        if self.secret { "•".repeat(self.text[..to].chars().count()) } else { self.text[..to].to_string() }
    }
    fn place(&self, at: usize) -> f64 {
        if at == 0 { 0. } else { draw::width(&self.shown(at), 13., "") }
    }
    fn hit(&self, r: Rect, x: f64) -> usize {
        let x = x - r.x - self.inset(r) + self.shift;
        let ends = std::iter::once(0).chain(self.text.char_indices().map(|(i, c)| i + c.len_utf8()));
        let mut best = (0, f64::MAX);
        for i in ends {
            let d = (self.place(i) - x).abs();
            if d < best.1 {
                best = (i, d);
            }
        }
        best.0
    }
    pub fn press(&mut self, r: Rect, x: f64, clicks: u32, extend: bool) {
        self.blink = Instant::now();
        let at = self.hit(r, x);
        match clicks {
            1 => {
                self.caret = at;
                self.dragging = true;
                if !extend {
                    self.anchor = at;
                }
            }
            2 if !self.secret => {
                let start = self.next(self.next(at, true, true), false, true).min(at);
                (self.anchor, self.caret) = (start, self.next(start, true, true));
            }
            _ => self.select_all(),
        }
    }
    /// True if the selection has changed.
    pub fn drag(&mut self, r: Rect, x: f64) -> bool {
        self.dragging && {
            let at = self.hit(r, x);
            std::mem::replace(&mut self.caret, at) != at
        }
    }
    pub fn release(&mut self) {
        self.dragging = false;
    }

    /// Draws it with its bezel. The time until the insertion point changes, if there is one.
    pub fn paint(&mut self, c: &Context, look: Look, r: Rect, focused: bool, off: bool) -> Option<Duration> {
        if !self.plain {
            controls::field(c, look, r, focused, off);
        }
        let (edge, room) = if self.plain { (-2., r.w) } else { (4., r.w - 2. * INSET) };
        let line = r.y + ((r.h - 16.) / 2.).ceil();
        let (caret, all) = (self.place(self.caret), self.place(self.text.len()));
        self.shift = if focused { self.shift.min(caret).max(caret - room).min((all - room).max(0.)) } else { 0. };
        let _ = c.save();
        c.rectangle(r.x + edge, line, r.w - 2. * edge, 16.);
        c.clip();
        let left = r.x + self.inset(r) - self.shift;
        if focused && !self.selected().is_empty() {
            let (a, b) = (self.place(self.selected().start), self.place(self.selected().end));
            // selectedTextBackgroundColor
            draw::fill(c, rect(left + a, line, b - a, 16.), 0., if look.dark { (0.247, 0.388, 0.545, 1.) } else { (0.702, 0.843, 1., 1.) });
        }
        if !self.text.is_empty() {
            draw::text(c, &self.shown(self.text.len()), 13., "", (left, line + 13.), None, if off { look.tertiary() } else { look.label() });
        }
        let mut next = None;
        if focused && self.selected().is_empty() {
            let (alpha, wait) = blink(self.blink.elapsed().as_secs_f64());
            let (red, green, blue, _) = look.accent();
            draw::fill(c, rect(draw::snap(c, left + caret) - 1., line, 2., 16.), 1., (red, green, blue, alpha));
            next = Some(wait);
        }
        let _ = c.restore();
        next
    }
}

/// NSTextInsertionIndicator: 0.65 s on and 0.35 s off, and both begin with four steps of 0.0375 s. After a key it is on at once.
fn blink(age: f64) -> (f64, Duration) {
    const STEP: f64 = 0.0375;
    let t = (age + 0.15) % 1.;
    let (phase, long) = if t < 0.65 { (t, 0.65) } else { (t - 0.65, 0.35) };
    let step = (phase / STEP).min(4.).floor();
    let wait = if step < 4. { (step + 1.) * STEP - phase } else { long - phase };
    (if t < 0.65 { step / 4. } else { 1. - step / 4. }, Duration::from_secs_f64(wait.max(0.001)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn press(f: &mut Field, key: Key, plain: Key, down: u32) -> (bool, Wish) {
        let mut wish = Wish::default();
        (f.key(&Pressed { key, plain, down }, &mut wish), wish)
    }
    fn letter(f: &mut Field, l: &str, down: u32) -> Wish {
        let plain = Key::Text(l.into());
        press(f, if down & !SHIFT == 0 { plain.clone() } else { Key::Other }, plain, down).1
    }

    #[test]
    fn editing() {
        let mut f = Field::new("één twee", false);
        press(&mut f, Key::Left, Key::Left, ALT);
        letter(&mut f, "X", 0);
        assert_eq!(f.text(), "één Xtwee");
        press(&mut f, Key::Home, Key::Home, SHIFT);
        assert_eq!(letter(&mut f, "c", META).copy.as_deref(), Some("één X"));
        press(&mut f, Key::Backspace, Key::Backspace, 0);
        assert_eq!(f.text(), "twee");
        letter(&mut f, "z", CONTROL);
        assert_eq!(f.text(), "één Xtwee");
        f.select_all();
        f.paste("a\nb\n");
        assert_eq!(f.text(), "a b");
        press(&mut f, Key::Home, Key::Home, 0);
        press(&mut f, Key::Delete, Key::Delete, 0);
        assert_eq!(f.text(), " b");
    }
    #[test]
    fn a_secret_stays_one() {
        let mut f = Field::new("mijn geheim", true);
        f.select_all();
        for l in ["c", "x"] {
            assert!(letter(&mut f, l, META).copy.is_none());
        }
        assert_eq!((f.text(), f.shown(4).as_str()), ("mijn geheim", "••••"));
        press(&mut f, Key::End, Key::End, 0);
        press(&mut f, Key::Backspace, Key::Backspace, ALT); // tells no words
        assert_eq!(f.text(), "");
    }
    #[test]
    fn blinks_as_the_mac_does() {
        let at = |t: f64| blink(t - 0.15 + 1.).0; // from the animation's start
        assert_eq!([0.01, 0.05, 0.08, 0.12, 0.16, 0.6, 0.66, 0.69, 0.73, 0.77, 0.81, 0.99].map(at), [0., 0.25, 0.5, 0.75, 1., 1., 1., 0.75, 0.5, 0.25, 0., 0.]);
        assert_eq!(blink(0.).0, 1.);
    }
}
