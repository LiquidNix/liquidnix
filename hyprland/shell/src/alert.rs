//! A question in the middle of the screen: NSAlert, as AppKit lays it out.
use crate::{Action, apps::Icons, controls, leave::TIME, draw::{self, Look, Rect, Text, rect}, keys::Key, menu::Outcome, overlay::{Recipe, Scene}};
use std::time::Instant;

/// At least: a checkbox makes it as wide as itself.
const W: f64 = 260.;
const SIDE: f64 = 20.;
const ICON: f64 = 64.;
const TITLE: f64 = 100.; // from the top
const LINE: f64 = 16.;
const BUTTONS: f64 = 16.; // free around them
/// Only the height: they share the width.
const BUTTON: (f64, f64) = (110., 28.);
const PITCH: f64 = 34.;
/// `pressed` and `over` for the checkbox.
const CHECK: usize = usize::MAX;
const RADIUS: f64 = 26.;
/// `NSWindowAnimationBehaviorAlertPanel`
const POP: f64 = 0.4;

#[derive(Clone, Debug)]
pub struct Question {
    pub icon: String,
    pub title: String,
    pub text: String,
    pub yes: String,
    pub then: Action,
    /// More buttons, between that one and Cancel. With them all are below each other.
    pub more: Vec<(String, Action)>,
    /// Without Cancel it is only told.
    pub cancel: bool,
    /// Nobody answers: then it does it itself after `leave::TIME`. The text has "%" for the time that is left.
    pub timed: bool,
    /// "Reopen windows when logging in", and whether it is ticked.
    pub reopen: Option<bool>,
}

impl Question {
    pub fn new(icon: &str, title: impl Into<String>, text: impl Into<String>, yes: &str, then: Action) -> Self {
        Self { icon: icon.into(), title: title.into(), text: text.into(), yes: yes.into(), then, more: vec![], cancel: true, timed: false, reopen: None }
    }
    /// NSDateComponentsFormatter's, as loginwindow writes it
    fn said(&self, seconds: u64) -> String {
        self.text.replace('%', &if seconds == 1 { "1 second".into() } else { format!("{seconds} seconds") })
    }
}
const REOPEN: &str = "Reopen windows when logging in";

pub struct Alert {
    question: Question,
    /// The part of the screen without the bar and the Dock.
    pub area: Rect,
    since: Instant,
    pressed: Option<usize>,
    over: Option<usize>,
}

impl Alert {
    pub fn new(question: Question) -> Self {
        Self { question, area: rect(0., 0., 0., 0.), since: Instant::now(), pressed: None, over: None }
    }

    fn lines(&self) -> (f64, f64) {
        let lines = |s: &str, weight: &str| if s.is_empty() { 0. } else { wrapped(s, weight, self.width() - 2. * SIDE) };
        // Laid out once, for the first text
        (lines(&self.question.title, "Bold") * LINE, lines(&self.question.said(TIME.as_secs()), "") * LINE)
    }
    fn width(&self) -> f64 {
        self.question.reopen.map_or(W, |_| W.max(2. * SIDE + 4. + controls::checkbox_width(REOPEN)))
    }
    /// The time that is left, in whole seconds.
    fn left(&self) -> u64 {
        TIME.saturating_sub(self.since.elapsed()).as_secs_f64().ceil() as u64
    }
    /// Once a second. What to do when the time is over; None: it isn't timed.
    pub fn tick(&self) -> Option<Outcome> {
        self.question.timed.then(|| if self.left() == 0 { self.choose(0) } else { Outcome::Redraw })
    }
    pub fn same(&self, since: Instant) -> bool {
        self.since == since
    }
    pub fn since(&self) -> Instant {
        self.since
    }
    fn stacked(&self) -> bool {
        !self.question.more.is_empty()
    }
    fn frame(&self) -> Rect {
        let (title, text) = self.lines();
        let count = if self.stacked() { self.question.more.len() + 2 } else { 1 };
        let w = self.width();
        let h = TITLE + title + if text > 0. { 10. + text } else { 0. } + if self.question.reopen.is_some() { 32. } else { 0. } + 2. * BUTTONS + BUTTON.1 + (count - 1) as f64 * PITCH;
        // -[NSWindow center]: a quarter of the free height is above
        rect((self.area.x + (self.area.w - w) / 2.).round(), (self.area.y + (self.area.h - h) / 4.).round(), w, h)
    }
    /// What was asked, the others, and Cancel, which is at the left or below all.
    fn buttons(&self) -> Vec<Rect> {
        let f = self.frame();
        let (w, y) = (f.w - 2. * BUTTONS, f.y + f.h - BUTTONS - BUTTON.1);
        if self.stacked() {
            let all = self.question.more.len() + 2;
            return (0..all).map(|i| rect(f.x + BUTTONS, y - (all - 1 - i) as f64 * PITCH, w, BUTTON.1)).collect();
        }
        if !self.question.cancel {
            return vec![rect(f.x + BUTTONS, y, w, BUTTON.1)];
        }
        let left = ((w - 8.) / 2.).ceil();
        vec![rect(f.x + BUTTONS + left + 8., y, w - 8. - left, BUTTON.1), rect(f.x + BUTTONS, y, left, BUTTON.1)]
    }
    fn names(&self) -> Vec<&str> {
        std::iter::once(self.question.yes.as_str()).chain(self.question.more.iter().map(|m| m.0.as_str())).chain(self.question.cancel.then_some("Cancel")).collect()
    }
    /// The box of the checkbox, 10 under the text.
    fn check(&self) -> Option<Rect> {
        self.question.reopen?;
        let (f, (title, text)) = (self.frame(), self.lines());
        Some(rect(f.x + SIDE + 2., f.y + TITLE + title + 10. + text + 16., controls::checkbox_width(REOPEN), 16.))
    }

    fn scale(p: f64) -> f64 {
        if p <= 0.6 {
            return 1.2 * (0.8 * p / 0.6 + 0.2).powi(3);
        }
        let u = (p - 0.6) / 0.4;
        1. + 0.2 * (0.2 * std::f64::consts::PI * u).cos() * (1. - u).powf(1.5)
    }

    pub fn scene(&self, look: Look, icons: &Icons) -> Result<(Scene, bool), cairo::Error> {
        let p = (self.since.elapsed().as_secs_f64() / POP).min(1.);
        let (f, scale) = (self.frame(), Self::scale(p));
        let (cx, cy) = (f.x + f.w / 2., f.y + f.h / 2.);
        let grown = |r: Rect| rect(cx + (r.x - cx) * scale, cy + (r.y - cy) * scale, r.w * scale, r.h * scale);
        let (mut scene, c) = Scene::new(look, f.grown(f.w.max(f.h) * 0.1 + 2.))?;
        scene.glass(&c, grown(f), RADIUS * scale, Recipe::Menu);
        c.translate(cx * (1. - scale), cy * (1. - scale));
        c.scale(scale, scale);
        draw::image(&c, icons.get(&self.question.icon), rect(f.x + SIDE, f.y + SIDE, ICON, ICON), 1.);
        let (title, _) = self.lines();
        let mut y = f.y + TITLE + 13.;
        for (text, weight, h) in [(&self.question.title, "Bold", title), (&self.question.said(self.left()), "", 0.)] {
            if !text.is_empty() {
                Text::new(&c, text, 13., weight, Some(f.w - 2. * SIDE), 20).pitch(LINE).show(&c, f.x + SIDE, y, look.label());
            }
            y += h + 10.;
        }
        if let (Some(r), Some(on)) = (self.check(), self.question.reopen) {
            let held = self.pressed == Some(CHECK) && self.over == Some(CHECK);
            controls::checkbox(&c, look, (r.x, r.y), REOPEN, on, controls::State { pressed: held, ..Default::default() }, true);
        }
        for (i, (r, label)) in self.buttons().into_iter().zip(self.names()).enumerate() {
            controls::capsule(&c, look, r, label, i == 0, self.pressed == Some(i) && self.over == Some(i));
        }
        scene.alpha = p.max(1. / 256.);
        Ok((scene, p < 1.))
    }

    fn at(&self, at: (f64, f64)) -> Option<usize> {
        self.buttons().iter().position(|b| b.has(at)).or(self.check().filter(|c| c.has(at)).map(|_| CHECK))
    }
    fn choose(&self, i: usize) -> Outcome {
        let action = if i == 0 { &self.question.then } else if let Some(m) = self.question.more.get(i - 1) { &m.1 } else { return Outcome::Close };
        Outcome::Run(match action {
            Action::Leave(how, _) => Action::Leave(*how, self.question.reopen),
            other => other.clone(),
        })
    }
    pub fn point(&mut self, at: (f64, f64)) -> Outcome {
        let over = self.at(at);
        if std::mem::replace(&mut self.over, over) != over && self.pressed.is_some() { Outcome::Redraw } else { Outcome::Nothing }
    }
    pub fn press(&mut self, at: (f64, f64)) -> Outcome {
        self.over = self.at(at);
        self.pressed = self.over;
        Outcome::Redraw
    }
    pub fn release(&mut self, at: (f64, f64)) -> Outcome {
        match self.pressed.take() {
            Some(CHECK) if self.at(at) == Some(CHECK) => {
                self.question.reopen = self.question.reopen.map(|on| !on);
                Outcome::Redraw
            }
            Some(i) if self.at(at) == Some(i) => self.choose(i),
            _ => Outcome::Redraw,
        }
    }
    pub fn key(&self, key: &Key) -> Outcome {
        match key {
            Key::Return => self.choose(0),
            Key::Escape => Outcome::Close,
            _ => Outcome::Nothing,
        }
    }
}

fn wrapped(text: &str, weight: &str, width: f64) -> f64 {
    let Ok(s) = cairo::ImageSurface::create(cairo::Format::A8, 1, 1) else { return 1. };
    cairo::Context::new(&s).map_or(1., |c| Text::new(&c, text, 13., weight, Some(width), 20).lines())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn as_appkit_does() {
        // alert_probe.m on a screen of 1920 by 1080 with a bar of 30 and a Dock of 90 on the right. The number of lines depends on the font.
        let mut a = Alert::new(Question::new("", "A", "B", "OK", Action::Close));
        a.area = rect(0., 30., 1830., 1050.);
        let f = a.frame();
        assert_eq!((f.x, f.w, f.h), (785., 260., 234. - 32.));
        assert_eq!(a.buttons().iter().map(|b| (b.x - f.x, b.y - f.y, b.w)).collect::<Vec<_>>(), [(134., f.h - 44., 110.), (16., f.h - 44., 110.)]);
        assert!((Alert::scale(0.6) - 1.2).abs() < 1e-9 && (Alert::scale(1.) - 1.).abs() < 1e-9);
    }

    #[test]
    fn those_of_loginwindow() {
        // The sizes of its windows and their parts in the VM
        use crate::leave::How;
        let frames = |q: Question| {
            let mut a = Alert::new(q);
            a.area = rect(0., 0., 1920., 1080.);
            let f = a.frame();
            (f.w, f.h, a.check().map(|c| c.y - f.y), a.buttons().iter().map(|b| (b.x - f.x, b.y - f.y, b.w)).collect::<Vec<_>>())
        };
        let ask = |how: How, power| Question { reopen: Some(true), ..how.question(power) };
        assert_eq!(frames(ask(How::LogOut, false)), (267., 266., Some(190.), vec![(138., 222., 113.), (16., 222., 114.)]));
        assert_eq!(frames(ask(How::Restart, false)).1, 266.);
        assert_eq!(frames(ask(How::ShutDown, false)).1, 282.);
        assert_eq!(frames(ask(How::ShutDown, true)), (267., 384., Some(206.), vec![(16., 238., 235.), (16., 272., 235.), (16., 306., 235.), (16., 340., 235.)]));
    }
}
