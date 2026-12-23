//! The windows themselves: what is where, as the nibs of macOS say, and what a click or a key does.
use crate::{controls::{self, State}, draw::{self, Look, Rect, rect}, field::Field, hypr, keys::Key, window::{App, Event, Wish}};
use cairo::Context;
use std::{sync::mpsc, time::{Duration, Instant}};
use wayland_protocols::wp::cursor_shape::v1::client::wp_cursor_shape_device_v1::Shape;

/// The title bar of a window without buttons.
const BAR: f64 = 32.;

/// Which window it is and what stands in it.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// CWJoinDialog_SL. With the way its password has to be.
    Wifi { title: String, rule: Rule },
    /// CWErrorDialog
    Failed { picture: &'static str, title: String, text: String },
    /// NumericComparisonWindowController; without a number JustWorksWindowControllerSMP
    Compare { device: String, code: Option<String> },
    /// PasskeyWindowControllerSMP: the other device shows a code
    Enter { device: String },
    /// PasskeyWindowController for a keyboard: it has to be typed there
    Type { device: String, code: String },
    /// LogoutInterrupt of loginwindow, with the icon of the app that is still there
    Stopped { title: String, text: String, icon: String },
    /// DUAuthWindowController
    Disk { name: String },
}
/// `validateSecurityTypeForTag:`
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Rule {
    Any,
    /// 8 to 63 characters, or 64 that are a number in hexadecimal
    Personal,
}

pub fn title(kind: &Kind) -> &'static str {
    match kind {
        Kind::Compare { .. } | Kind::Enter { .. } => "Security Request",
        Kind::Type { .. } => "Pairing Request",
        _ => "",
    }
}

pub enum Message {
    Show(Kind),
    /// It didn't work; the text for the line with the warning sign, if this window has one.
    Wrong(String),
    Done,
}

#[derive(Debug, PartialEq)]
pub enum Answer {
    Yes { text: String, keep: bool },
    No,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Box,
    Yes,
    No,
    Field,
}

struct Places {
    size: (f64, f64),
    field: Option<Rect>,
    tick: Option<Rect>,
    yes: Rect,
    no: Option<Rect>,
}

pub struct Dialog {
    kind: Kind,
    look: Look,
    field: Field,
    ticked: bool,
    /// Waits for an answer since then.
    busy: Option<Instant>,
    error: String,
    pressed: Option<Part>,
    over: Option<Part>,
    answers: mpsc::Sender<Answer>,
}

fn head_height(text: &str, w: f64) -> f64 {
    controls::label_height(text, 13., "Bold", w)
}

impl Dialog {
    pub fn new(kind: Kind, look: Look, answers: mpsc::Sender<Answer>) -> Self {
        let secret = !matches!(kind, Kind::Enter { .. });
        Self { kind, look, field: Field::new("", secret), ticked: false, busy: None, error: String::new(), pressed: None, over: None, answers }
    }

    fn yes(&self) -> &'static str {
        match self.kind {
            Kind::Wifi { .. } => "Join",
            Kind::Failed { .. } => "OK",
            Kind::Disk { .. } => "Unlock",
            Kind::Stopped { .. } => "Try Again",
            _ => "Connect",
        }
    }
    fn allowed(&self) -> bool {
        let text = self.field.text();
        self.busy.is_none() && match &self.kind {
            Kind::Wifi { rule: Rule::Personal, .. } => {
                let n = text.chars().count();
                (8..64).contains(&n) || n == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
            }
            Kind::Wifi { .. } | Kind::Enter { .. } | Kind::Disk { .. } => !text.is_empty(),
            _ => true,
        }
    }

    fn places(&self) -> Places {
        let button = |right: f64, y: f64, w: f64, h: f64| rect(right - w, y + BAR, w, h);
        // The left of the second button is 12 before the first
        let two = |right: f64, y: f64, (yes, no): (f64, f64), h: f64| {
            let a = button(right, y, yes, h);
            (a, Some(rect(a.x - 12. - no, a.y, no, h)))
        };
        match &self.kind {
            Kind::Wifi { title, .. } => {
                let more = (head_height(title, 328.) - 16.).max(0.);
                let (yes, no) = two(430., 185. + more, (70., 70.), 24.);
                Places { size: (450., 228. + BAR + more), field: Some(rect(173., 100. + BAR + more, 257., 21.)), tick: Some(rect(173., 128. + BAR + more, 117., 16.)), yes, no }
            }
            Kind::Failed { title, text, .. } => {
                let more = (head_height(title, 328.) - 16.).max(0.) + (controls::label_height(text, 11., "", 328.) - 14.).max(0.);
                Places { size: (450., 136. + BAR + more), field: None, tick: None, yes: button(430., 92. + more, 70., 24.), no: None }
            }
            Kind::Compare { code: Some(_), .. } => {
                let (yes, no) = two(495., 187., (77., 77.), 24.);
                Places { size: (515., 231. + BAR), field: None, tick: None, yes, no }
            }
            Kind::Compare { code: None, .. } => {
                let yes = button(499., 114., 76., 24.);
                Places { size: (519., 157. + BAR), field: None, tick: None, yes, no: Some(rect(330., 114. + BAR, 76., 24.)) }
            }
            Kind::Enter { .. } => {
                let (yes, no) = two(413., 115., (76., 72.), 24.);
                Places { size: (433., 159. + BAR), field: Some(rect(165., 66. + BAR, 171., 24.)), tick: None, yes, no }
            }
            // One button: Cancel, where the nib has it
            Kind::Type { .. } => Places { size: (515., 226. + BAR), field: None, tick: None, yes: Rect::default(), no: Some(rect(424., 182. + BAR, 71., 24.)) },
            Kind::Stopped { title, text, .. } => {
                // The title at 20, the text 8 under it and the buttons 8 under that, but not before the icon ends
                let y = (20. + head_height(title, 338.) + 8. + controls::label_height(text, 11., "", 338.) + 8.).max(96.);
                Places { size: (450., y + 44.), field: None, tick: None, yes: rect(349., y, 81., 24.), no: Some(rect(256., y, 81., 24.)) }
            }
            Kind::Disk { name } => {
                let more = (controls::label_height(&prompt(name), 13., "", 322.) - 16.).max(0.);
                let (yes, no) = two(410., 114. + more, (71., 71.), 28.);
                Places { size: (430., 162. + BAR + more), field: Some(rect(162., 44. + BAR + more, 248., 24.)), tick: Some(rect(92., 76. + BAR + more, 318., 18.)), yes, no }
            }
        }
    }
    fn at(&self, at: (f64, f64)) -> Option<Part> {
        let p = self.places();
        let on = |r: Option<Rect>| r.is_some_and(|r| r.has(at));
        // A checkbox is as wide as its title
        let tick = p.tick.map(|t| rect(t.x, t.y, controls::checkbox_width(self.tick()), t.h));
        if on(p.field) { Some(Part::Field) } else if on(tick) { Some(Part::Box) } else if on(Some(p.yes)) { Some(Part::Yes) } else if on(p.no) { Some(Part::No) } else { None }
    }
    fn tick(&self) -> &'static str {
        if matches!(self.kind, Kind::Disk { .. }) { "Remember this password in my keychain" } else { "Show password" }
    }

    fn answer(&mut self, yes: bool, wish: &mut Wish) {
        if !yes || matches!(self.kind, Kind::Failed { .. }) {
            let _ = self.answers.send(Answer::No);
            wish.close = true;
            return;
        }
        if !self.allowed() {
            return;
        }
        let _ = self.answers.send(Answer::Yes { text: self.field.text().into(), keep: self.ticked });
        self.busy = Some(Instant::now());
        self.error.clear();
        wish.redraw = true;
    }

    fn head(&self, c: &Context, picture: &str, at: (f64, f64)) {
        let r = rect(at.0, at.1 + BAR, 64., 64.);
        if controls::picture(c, picture, r) {
            return;
        }
        let symbol = if picture == "bluetooth" { crate::symbols::Symbol::Bluetooth } else { crate::symbols::Symbol::Wifi };
        if picture == "disk" {
            let v = if self.look.dark { 0.75 } else { 0.62 };
            draw::fill(c, rect(r.x + 9., r.y + 5., 46., 54.), 6., (v, v, v, 1.));
            draw::fill(c, rect(r.x + 11., r.y + 7., 42., 36.), 4., (v + 0.1, v + 0.1, v + 0.1, 1.));
            draw::fill(c, rect(r.x + 47., r.y + 49., 4., 4.), 2., (0.3, 0.85, 0.4, 1.));
        } else {
            crate::symbols::symbol(c, symbol, r.x + 32., r.y + 32., 44., self.look.accent());
        }
    }
    /// "Connection Request from:" and the name beside it.
    fn asker(&self, c: &Context, line: &str, device: &str, at: (f64, f64), end: f64) {
        let w = draw::text(c, line, 13., "Bold", (at.0 + 2., at.1 + BAR + 13.), None, self.look.label());
        let x = at.0 + 2. + w.ceil() + 6.;
        draw::text(c, device, 13., "", (x, at.1 + BAR + 13.), Some(end - x), self.look.label());
    }
}

fn prompt(name: &str) -> String {
    if name.is_empty() { "Enter a password to unlock the disk.".into() } else { format!("Enter a password to unlock the disk “{name}”.") }
}

impl App for Dialog {
    type Message = Message;

    fn size(&self) -> (f64, f64) {
        self.places().size
    }

    fn paint(&mut self, c: &Context, active: bool) -> Option<Duration> {
        let (p, look) = (self.places(), self.look);
        let mut next: Option<Duration> = None;
        let mut soon = |d: Option<Duration>| next = next.into_iter().chain(d).min();
        // windowBackgroundColor
        let v = if look.dark { 0.118 } else { 1. };
        draw::fill(c, rect(0., 0., p.size.0, p.size.1), 0., (v, v, v, 1.));
        let ink = look.label();
        // The title of a window without buttons
        draw::text(c, title(&self.kind), 13., "Bold", (20., 21.), Some(p.size.0 - 28.), match (look.dark, active) {
            (true, on) => { let v = 0.118 + if on { 0.4863 } else { 0.2549 }; (v, v, v, 1.) } // it is added to the bar
            (false, on) => (0., 0., 0., if on { 0.65 } else { 0.28 }),
        });
        let small = |text: &str, x: f64, y: f64, w: f64| controls::label(c, text, 11., "", (x + 2., y + BAR), w - 4., ink);
        match &self.kind {
            Kind::Wifi { title, .. } => {
                self.head(c, "wifi", (24., 16.));
                let more = controls::label(c, title, 13., "Bold", (106., 20. + BAR), 324., ink) - 16.;
                draw::text(c, "Password:", 13., "", (165. - draw::width("Password:", 13., ""), 103. + 13. + BAR + more), None, ink);
                let line = 157. + BAR + more;
                if let Some(since) = self.busy {
                    controls::spinner(c, look, (23., line), since.elapsed());
                    soon(Some(controls::SPIN));
                    small("Connecting…", 46., 158. + more, 386.);
                } else if !self.error.is_empty() {
                    controls::picture(c, "caution", rect(23., line, 16., 16.));
                    small(&self.error, 46., 158. + more, 386.);
                }
            }
            Kind::Failed { picture, title, text } => {
                self.head(c, picture, (24., 16.));
                let more = controls::label(c, title, 13., "Bold", (106., 20. + BAR), 324., ink) - 16.;
                small(text, 104., 45. + more, 328.);
            }
            Kind::Compare { device, code: Some(code) } => {
                self.head(c, "bluetooth", (20., 20.));
                self.asker(c, "Connection Request from:", device, (90., 20.), 495.);
                let text = "Does the device show the same number as you see here?\n\nIf it does, click Connect, and the two are paired.\n\nIf it shows another one, or none at all, click Cancel.";
                small(text, 90., 44., 407.);
                draw::centred(c, code, 36., "", 257.5, 136. + 35. + BAR, 300., ink);
            }
            Kind::Compare { device, code: None } => {
                self.head(c, "bluetooth", (24., 15.));
                self.asker(c, "Connection Request from:", device, (97., 15.), 499.);
                let text = "Click Connect if this is your device and you want to pair it.\n\nIf you don’t know it, click Cancel.";
                controls::label(c, text, 12., "", (99., 46. + BAR), 400., ink);
            }
            Kind::Enter { device } => {
                self.head(c, "bluetooth", (20., 20.));
                self.asker(c, "Connection Request from:", device, (90., 20.), 413.);
                small("Type the code that the other device shows.", 90., 44., 325.);
                draw::text(c, "Passcode", 13., "", (157. - draw::width("Passcode", 13., ""), 70. + 13. + BAR), None, ink);
            }
            Kind::Type { device, code } => {
                self.head(c, "bluetooth", (20., 20.));
                self.asker(c, "Pairing Request from:", device, (90., 20.), 495.);
                small("Type this code on the new keyboard, and then press Return:", 90., 44., 407.);
                draw::centred(c, code, 36., "", 272., 66. + 55. + BAR, 360., ink);
                controls::spinner(c, look, (158., 186. + BAR), self.busy.get_or_insert_with(Instant::now).elapsed());
                soon(Some(controls::SPIN));
            }
            Kind::Stopped { title, text, icon } => {
                let mut icons = crate::apps::Icons::new(None);
                icons.load([icon.as_str()].into_iter());
                draw::image(c, icons.get(icon), rect(20., 20., 64., 64.), 1.);
                let h = controls::label(c, title, 13., "Bold", (92., 20.), 338., ink);
                controls::label(c, text, 11., "", (92., 28. + h), 338., ink);
            }
            Kind::Disk { name } => {
                self.head(c, "disk", (20., 16.));
                let more = controls::label(c, &prompt(name), 13., "", (92., 20. + BAR), 318., ink) - 16.;
                draw::text(c, "Password:", 13., "", (154. - draw::width("Password:", 13., ""), 48. + 13. + BAR + more), None, ink);
            }
        }
        let (busy, disk) = (self.busy.is_some(), matches!(self.kind, Kind::Disk { .. }));
        let held = |part: Part| self.pressed == Some(part) && self.over == Some(part);
        if let Some(t) = p.tick {
            let y = t.y + ((t.h - 16.) / 2.).floor();
            controls::checkbox(c, look, (t.x, y), self.tick(), self.ticked, State { off: busy && disk, pressed: held(Part::Box), default: false }, active);
        }
        if p.yes.w > 0. {
            controls::button(c, look, p.yes, self.yes(), State { off: !self.allowed(), pressed: held(Part::Yes), default: true }, active);
        }
        if let Some(no) = p.no {
            controls::button(c, look, no, "Cancel", State { pressed: held(Part::No), ..State::default() }, active);
        }
        if let Some(f) = p.field {
            soon(self.field.paint(c, look, f, active && !(busy && disk), busy && disk));
        }
        next
    }

    fn event(&mut self, event: Event<Message>, wish: &mut Wish) {
        let field = self.places().field;
        match event {
            Event::Point(at) => {
                let over = self.at(at);
                wish.cursor = Some(if over == Some(Part::Field) { Shape::Text } else { Shape::Default });
                wish.redraw = std::mem::replace(&mut self.over, over) != over && self.pressed.is_some();
                if let Some(f) = field {
                    wish.redraw |= self.field.drag(f, at.0);
                }
            }
            Event::Leave => self.over = None,
            Event::Press(at, clicks) => {
                (self.pressed, self.over) = (self.at(at), self.at(at));
                match (self.pressed, field) {
                    (Some(Part::Field), Some(f)) => self.field.press(f, at.0, clicks, false),
                    (None, _) => wish.drag = true, // by its background, as NSPanel doesn't, but there is no title to take
                    _ => {}
                }
                wish.redraw = true;
            }
            Event::Release(at) => {
                self.field.release();
                let part = self.pressed.take();
                wish.redraw = true;
                if part.is_none() || self.at(at) != part {
                    return;
                }
                match part {
                    Some(Part::Yes) => self.answer(true, wish),
                    Some(Part::No) => self.answer(false, wish),
                    Some(Part::Box) if self.busy.is_none() || !matches!(self.kind, Kind::Disk { .. }) => {
                        self.ticked = !self.ticked;
                        if !matches!(self.kind, Kind::Disk { .. }) {
                            self.field.secret = !self.ticked;
                        }
                    }
                    _ => {}
                }
            }
            Event::Key(k) => match k.key {
                Key::Return => self.answer(true, wish),
                Key::Escape => self.answer(false, wish),
                Key::Tab | Key::BackTab => self.field.select_all(),
                // Command-Period is Cancel, too
                _ if k.down & 64 != 0 && k.plain == Key::Text(".".into()) => self.answer(false, wish),
                _ if field.is_some() && !(self.busy.is_some() && matches!(self.kind, Kind::Disk { .. })) => _ = self.field.key(&k, wish),
                _ => {}
            },
            Event::Paste(text) => {
                self.field.paste(&text);
                wish.redraw = true;
            }
            Event::Look(look) => self.look = look,
            Event::Close => self.answer(false, wish),
            Event::Message(m) => {
                wish.redraw = true;
                match m {
                    Message::Show(kind) => {
                        let field = Field::new("", !matches!(kind, Kind::Enter { .. }));
                        (self.kind, self.field, self.busy, self.ticked) = (kind, field, None, false);
                    }
                    Message::Wrong(text) => {
                        // The Mac shows a new window with the old password in it, or keeps the disk's and shakes it
                        (self.busy, self.error) = (None, text);
                        self.field.select_all();
                        if matches!(self.kind, Kind::Disk { .. }) {
                            std::thread::spawn(shake);
                        }
                    }
                    Message::Done => wish.close = true,
                }
            }
            Event::Scroll(..) | Event::Raw(..) | Event::Shape(..) | Event::Menu(_) | Event::Held(_) | Event::Sideways(..) | Event::Size(..) | Event::Over(_) | Event::Dropped(..) | Event::Carried => {}
        }
    }
}

/// `-[NSWindow _shake]`: _NSShakeForAuthenticationFailureAmplitude is 14, the duration 0.4 s, on the curve of AppKit's alert (three swings, the last half fading).
fn shake() {
    let me = std::process::id();
    let Some(w) = hypr::json("clients").as_array().and_then(|a| a.iter().find(|c| c["pid"] == me).cloned()) else { return };
    let (Some(address), Some(x), Some(y)) = (w["address"].as_str(), w["at"][0].as_i64(), w["at"][1].as_i64()) else { return };
    if w["floating"] != true {
        return;
    }
    let to = |by: f64| format!("hl.dispatch(hl.dsp.window.move({{ x = {}, y = {y}, window = \"address:{address}\" }}))", x + by.round() as i64);
    hypr::eval(&format!("hl.dispatch(hl.dsp.window.set_prop({{ prop = \"no_anim\", value = \"1\", window = \"address:{address}\" }}))"));
    let start = Instant::now();
    while let Some(by) = swing(start.elapsed().as_secs_f64()) {
        hypr::eval(&to(by));
        std::thread::sleep(Duration::from_millis(8));
    }
    hypr::eval(&to(0.));
    hypr::eval(&format!("hl.dispatch(hl.dsp.window.set_prop({{ prop = \"no_anim\", value = \"unset\", window = \"address:{address}\" }}))"));
}
fn swing(seconds: f64) -> Option<f64> {
    let p = seconds / 0.4;
    if !(0. ..1.).contains(&p) {
        return None;
    }
    let fade = if p < 0.5 { 1. } else { (-0.8 * p).exp() };
    Some((p * 6. * std::f64::consts::PI).sin() * fade * 14.)
}
