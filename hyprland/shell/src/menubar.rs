//! Our own menu bar, one surface for each display: the titles on the left and the items
//! on the right (what they show comes from live.rs). What is behind it, the shade over
//! the wallpaper and the pill of an open title, comes from ../plugin. Setting `bar.own`; without it Waybar shows the bar (bar.rs).
use crate::{Event, Popup, State, app_menus, bar, change::{Living, Sign}, draw::{self, Rect, Rgba, rect}, hypr, live::{self, Live, Sensor}, menu::{Anchor, Menu}, motion::Spring, notify, overlay::Gfx, settings, symbols::{self, Battery}, system::Job, tray, tray_host};
use cairo::{Context, ImageSurface};
use calloop::{EventLoop, Interest, Mode, PostAction, generic::Generic, timer::{TimeoutAction, Timer}};
use smithay_client_toolkit::{
    compositor::Region,
    seat::pointer::{PointerEvent, PointerEventKind},
    shell::{WaylandSurface, wlr_layer::{Anchor as Edge, KeyboardInteractivity, Layer, LayerSurface}},
};
use std::{collections::{HashMap, HashSet}, error::Error, ffi::c_int, fs::File, io::{self, Read}, os::fd::{AsRawFd, FromRawFd, OwnedFd}, rc::Rc, time::{Duration, Instant, SystemTime}};
use wayland_client::protocol::{wl_output::WlOutput, wl_shm, wl_surface::WlSurface};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibitor_v1::ZwpIdleInhibitorV1;
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

const LEFT: u32 = 0x110;
const RIGHT: u32 = 0x111;
const MIDDLE: u32 = 0x112;
/// On both sides of an item's content, and what the clock has behind its text as well (`ClockView`, 1001aea84).
const PADDING: f64 = 8.;
const AFTER_CLOCK: f64 = 10.;
/// Between the battery's number and its picture (100317f0c), and the size of the number: SwiftUI's subheadline.
const BATTERY_GAP: f64 = 4.;
const BATTERY_TEXT: f64 = 11.;
/// Between a symbol and its number in the items that macOS doesn't have: as at its battery.
const READING_GAP: f64 = 4.;
/// Between the titles and the items of `bar.left`, and on both sides of the middle: ours.
const GROUP_GAP: f64 = 8.;
/// Desktops, which macOS doesn't have here: buttons, how far apart they start, and how high the highlight is, as in our Waybar theme.
const DESKTOP: (f64, f64, f64) = (26., 28., 16.);
const URGENT: Rgba = (1., 0.271, 0.227, 1.); // the system's red, #ff453a
/// The dot of what is in use: SkyLight's PKGSystemStatusIndicatorsLayerGenerator, 7ff8092208b0.
const DOT: f64 = 5.;
/// Its springs, 7ff80922cec0: response and damping. And how long it keeps a colour at least, 7ff80922cc30.
const DOT_SPRING: (f64, f64) = (0.5, 1.);
const DOT_KEEPS: Duration = Duration::from_secs(3);
/// An icon of the tray in points, as in Waybar: AppKit shows a picture as large as the app made it, and apps here make them in many sizes.
const ICON: f64 = 16.;
/// A wheel's step is 15 in Wayland, and the sound's 5 % as in Waybar.
const STEP: f64 = 15.;

pub struct Bar {
    layer: LayerSurface,
    view: WpViewport,
    pub name: String,
    output: WlOutput,
    scale: f64,
    /// Of the surface, in points. It may be a little higher than the bar, to end on a whole pixel.
    size: (i32, i32),
    asked: i32,
    /// The item that the button went down on.
    pressed: Option<String>,
    dirty: bool,
    /// For the next picture of something that moves.
    waiting: bool,
    shown: Option<Shown>,
    /// Where the plugin was told that the highlight of the active desktop is.
    mark: Rect,
    /// While it is there, the displays stay on.
    awake: Option<ZwpIdleInhibitorV1>,
}

/// The name of a picture of `symbols::item`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Name(&'static str);
impl Sign for Name {
    fn is_slashed(self, plain: Self) -> bool {
        // Of the sound, macOS has the line through another symbol than the one with the waves
        self.0 == "wifi-off" && plain.0.starts_with("wifi-") && plain.0 != "wifi-problem" || (self.0, plain.0) == ("mic-muted", "mic")
    }
}
/// The same symbol with more or less of it filled isn't replaced.
fn same_symbol(a: &str, b: &str) -> bool {
    let of = |n: &str| ["wifi-0", "wifi-1", "wifi-2", "wifi-3"].iter().position(|m| *m == n).map(|_| 0).or(["sound-1", "sound-2", "sound-3"].iter().position(|m| *m == n).map(|_| 1));
    a == b || of(a).is_some() && of(a) == of(b)
}

/// What is in use, as the window server shows it.
#[derive(Default)]
struct Light {
    wanted: Option<Sensor>,
    shown: Option<Sensor>,
    since: Option<Instant>,
    /// Its size and its opacity.
    springs: Option<(Spring, Spring)>,
}
impl Light {
    /// What matters more is shown at once, everything else after the time of what is there.
    fn settle(&mut self, now: Instant) {
        let kept = self.since.is_some_and(|t| now.duration_since(t) < DOT_KEEPS);
        let to = |x: f64, target: f64| {
            let mut s = Spring::new(x);
            s.response(target, DOT_SPRING.0, DOT_SPRING.1);
            s
        };
        let (size, opacity) = self.springs.map_or((0., 1.), |s| (s.0.x, s.1.x));
        match self.wanted {
            Some(w) if self.shown != Some(w) && (self.shown.is_none_or(|s| w < s) || !kept) => (self.shown, self.since) = (Some(w), Some(now)),
            None if self.shown.is_some() && !kept && self.springs.is_some_and(|s| s.0.target > 0.) => self.springs = Some((to(size, 0.), to(opacity, 0.))),
            _ => {}
        }
        if self.wanted.is_some() && self.springs.is_none_or(|s| s.0.target < 1.) {
            self.springs = Some((to(size, 1.), to(opacity, 1.)));
        }
    }
    fn step(&mut self, dt: f64) {
        let Some((size, opacity)) = &mut self.springs else { return };
        for s in [size, opacity] {
            s.step(dt);
            s.rest();
        }
        if self.springs.is_some_and(|s| s.0.x == 0. && s.0.target == 0. && s.1.x == 0.) {
            *self = Light { wanted: self.wanted, ..Default::default() };
        }
    }
    fn moving(&self) -> bool {
        self.springs.is_some_and(|s| !s.0.settled() || !s.1.settled())
    }
}

/// What a bar shows, to see what is different.
#[derive(Clone, PartialEq)]
struct Shown {
    titles: bar::Laid,
    dark: bool,
    /// Of the text.
    size: f64,
    items: Vec<Item>,
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.awake.take().iter().for_each(ZwpIdleInhibitorV1::destroy);
        self.view.destroy();
    }
}

#[derive(Default)]
pub struct Bars {
    /// This process may show them.
    pub on: bool,
    pub all: Vec<Bar>,
    /// Of the app that has the focus.
    pub titles: bar::Titles,
    clock: String,
    /// Displays whose wallpaper is light behind the bar.
    bright: HashSet<String>,
    timer: Option<OwnedFd>,
    pub live: Live,
    sources: live::Sources,
    /// Runs while the tray is in the bar.
    host: Option<tray_host::Host>,
    /// Addresses of all icons, and what is known of them.
    signed: Vec<String>,
    icons: HashMap<String, Rc<Icon>>,
    /// What a wheel has turned over an item, for less than a step.
    turned: f64,
    /// The symbols that change, by their items.
    symbols: HashMap<&'static str, Living<Name>>,
    light: Light,
    /// When these two last moved.
    moved: Option<Instant>,
    /// Keep Awake is on. It ends with this process, as Waybar's does.
    awake: bool,
}

pub fn on() -> bool {
    settings::on("bar.own")
}

/// An icon in the tray.
#[derive(Debug)]
pub struct Icon {
    /// Its name on the bus and its path.
    address: String,
    id: String,
    shown: bool,
    only_menu: bool,
    /// The largest first.
    sizes: Vec<ImageSurface>,
    shape: bool,
}
impl PartialEq for Icon {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self, other) // each change makes a new one
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Content {
    Icon(Rc<Icon>),
    /// The name of a picture and the width that macOS gives it.
    Symbol(Living<Name>, f64),
    Clock(String),
    Battery(Battery, bool),
    /// The desktops, and which one this display shows.
    Desktops(Vec<(String, String, bool)>, String),
    Title(String),
    /// With its size and its opacity.
    Dot(Sensor, f64, f64),
    /// A symbol, its width and a number, with room for `most`, so that the bar doesn't move with every number.
    Reading(&'static str, f64, String, &'static str),
}
impl Content {
    /// In points of the Mac's text size.
    fn width(&self, k: f64) -> f64 {
        match self {
            Content::Icon(_) => (ICON * k).round(),
            Content::Symbol(_, w) => (w * k).round(),
            Content::Reading(_, w, text, most) => ((w + READING_GAP) * k).round() + clock_width(text).max(clock_width(most)),
            Content::Desktops(all, _) => desktops(all, k).last().map_or(0., |p| p.0 + p.1),
            Content::Title(text) => draw::measure(text, bar::text(), "").ceil(),
            Content::Dot(..) => DOT * k,
            Content::Clock(text) => clock_width(text) + (AFTER_CLOCK * k).round(),
            Content::Battery(b, number) => (26. * k).round() + if *number { (draw::measure(&percent(b), BATTERY_TEXT * k, "") + BATTERY_GAP * k).ceil() } else { 0. },
        }
    }
}
/// Left edge and width of each button. A name needs more room than a number.
fn desktops(all: &[(String, String, bool)], k: f64) -> Vec<(f64, f64)> {
    let mut x = 0.;
    all.iter().map(|(_, name, _)| {
        let w = (DESKTOP.0 * k).round().max((draw::measure(name, bar::text(), "") + 10. * k).ceil());
        let at = x;
        x += w + ((DESKTOP.1 - DESKTOP.0) * k).round();
        (at, w)
    }).collect()
}
/// SkyLight 7ff8092208b0, in the order there: camera, microphone, and two more. That those are the screen and the sound is what we take them for.
fn dot_colour(s: Sensor, dark_ink: bool) -> Rgba {
    let (r, g, b) = match (s, dark_ink) {
        (Sensor::Camera, false) => (50, 215, 75),
        (Sensor::Camera, true) => (40, 205, 65),
        (Sensor::Microphone, false) => (255, 159, 10),
        (Sensor::Microphone, true) => (255, 149, 0),
        (Sensor::Screen, false) => (99, 97, 241),
        (Sensor::Screen, true) => (84, 82, 204),
        (Sensor::Sound, false) => (191, 90, 242),
        (Sensor::Sound, true) => (175, 82, 222),
    };
    (r as f64 / 255., g as f64 / 255., b as f64 / 255., 1.)
}
fn percent(b: &Battery) -> String {
    format!("{}%", b.percent)
}

/// An item: its name, and its content without the padding.
#[derive(Clone, Debug, PartialEq)]
struct Item {
    name: &'static str,
    content: Content,
    x: f64,
    w: f64,
    /// Where it takes the mouse.
    area: Rect,
}

impl Item {
    /// Tells icons apart, too.
    fn key(&self) -> &str {
        if let Content::Icon(i) = &self.content { &i.address } else { self.name }
    }
}

/// The menu of an item (bar.rs), which opens with either button. The others do something, and have a menu for the right button at most.
fn menu_of(name: &str) -> Option<&'static str> {
    [("battery", "battery"), ("volume", "volume"), ("network", "network"), ("clock", "clock"), ("mic", "mic"), ("clipboard", "clipboard"), ("keys", "keys"), ("cpu", "system"), ("memory", "system"), ("cpu-temperature", "system"), ("gpu-temperature", if bar::hyde_there() { "gpu" } else { "system" }), ("updates", "updates"), ("window", "window"), ("workspaces", "workspaces"), ("privacy", "privacy"),
        ("hyde", "hyde"), ("wallpaper", "wallpaper"), ("theme", "theme")].into_iter().find(|m| m.0 == name).map(|m| m.1)
}
fn message_of(name: &str) -> Option<&'static str> {
    [("clock", "notifications"), ("control-center", "control-center"), ("brightness", "control-center"), ("search", "spotlight"), ("awake", "awake")].into_iter().find(|m| m.0 == name).map(|m| m.1)
}

fn clock_width(text: &str) -> f64 {
    draw::measure(text, bar::text(), "Digits").ceil()
}

impl Shown {
    /// From where to where another picture is different, if only items are. A symbol may be a little wider than its place.
    fn changed(&self, new: &Shown) -> Option<(f64, f64)> {
        if (&self.titles, self.dark, self.size) != (&new.titles, new.dark, new.size) {
            return None;
        }
        let other = |a: &[Item], b: &[Item]| a.iter().filter(|i| !b.contains(i)).map(|i| i.area).collect::<Vec<_>>();
        let all = other(&self.items, &new.items).into_iter().chain(other(&new.items, &self.items)).reduce(Rect::union)?;
        Some((all.x, all.x + all.w))
    }
}

impl Bars {
    fn of(&self, surface: &WlSurface) -> Option<usize> {
        self.all.iter().position(|b| b.layer.wl_surface() == surface)
    }
    pub fn unplugged(&mut self, output: &WlOutput) {
        self.all.retain(|b| b.output != *output);
    }
    fn dirty(&mut self) {
        self.all.iter_mut().for_each(|b| b.dirty = true);
    }
    /// What the items with a changing symbol show now.
    fn signs(&self) -> [(&'static str, Option<&'static str>); 4] {
        [("network", self.live.network), ("volume", self.live.volume), ("mic", self.live.mic), ("awake", Some(if self.awake { "awake" } else { "awake-off" }))]
    }
    fn symbol(&self, item: &str, name: &'static str) -> Living<Name> {
        self.symbols.get(item).copied().unwrap_or(Living::new(Name(name)))
    }
    /// Everything that moves goes on, up to now.
    fn step(&mut self) -> bool {
        let now = Instant::now();
        let dt = self.moved.map_or(0., |t| now.duration_since(t).as_secs_f64());
        self.light.step(dt);
        self.light.settle(now);
        for (item, name) in self.signs() {
            let Some(name) = name else {
                self.symbols.remove(item);
                continue;
            };
            let living = self.symbols.entry(item).or_insert(Living::new(Name(name)));
            living.step(dt);
            if same_symbol(living.now().0, name) { living.becomes(Name(name)) } else { living.show(Name(name)) }
        }
        let moving = self.light.moving() || self.symbols.values().any(Living::moving);
        self.moved = moving.then_some(now);
        moving
    }
    /// What an item shows now, or None if there is nothing to show.
    fn content(&self, name: &str, monitor: &str) -> Option<Content> {
        Some(match name {
            "clock" => Content::Clock(self.clock.clone()),
            "control-center" => Content::Symbol(Living::new(Name("control-center")), 26.), // BentoBoxMenuExtraView, 10026b50e
            "search" => Content::Symbol(Living::new(Name("search")), 15.),
            "network" => Content::Symbol(self.symbol(name, self.live.network?), 22.),      // WiFiMenuExtraView, 1003a2cc8
            "volume" => Content::Symbol(self.symbol(name, self.live.volume?), 22.),        // SoundMenuExtraView, 1004c12b0
            "battery" => Content::Battery(self.live.battery?, settings::on("bar.battery-percent")),
            // What macOS doesn't have: its symbols, 14 points and as wide as they are, like the other items of Control Center
            "mic" => self.live.mic.map(|sign| Content::Symbol(self.symbol(name, sign), if sign == "mic" { 15. } else { 14. }))?,
            "awake" => Content::Symbol(self.symbol(name, if self.awake { "awake" } else { "awake-off" }), 23.),
            "clipboard" => Content::Symbol(Living::new(Name("clipboard")), 19.),
            "keys" => Content::Symbol(Living::new(Name("keys")), 22.),
            "hyde" | "wallpaper" | "theme" if !bar::hyde_there() => return None,
            "hyde" => Content::Symbol(Living::new(Name("hyde")), 17.),
            "wallpaper" => Content::Symbol(Living::new(Name("wallpaper")), 21.),
            "theme" => Content::Symbol(Living::new(Name("theme")), 19.),
            "cpu" => Content::Reading("cpu", 18., format!("{}%", self.live.cpu?), "00%"),
            "memory" => Content::Reading("memory", 19., self.live.memory.map(|m| format!("{}.{} GB", m / 10, m % 10))?, "0.0 GB"),
            "cpu-temperature" => Content::Reading("temperature", 12., format!("{}°", self.live.processor?), "00°"),
            "gpu-temperature" => Content::Reading("display", 21., format!("{}°", self.live.graphics?), "00°"),
            "updates" => Content::Reading("updates", 17., self.live.updates?.to_string(), "0"),
            "brightness" => Content::Reading("brightness", 18., format!("{}%", self.live.brightness?), "00%"),
            "workspaces" => Content::Desktops(Some(self.live.desktops.all.clone()).filter(|a| !a.is_empty())?, self.live.desktops.shown.get(monitor).map(|s| s.0.clone()).unwrap_or_default()),
            "window" => Content::Title(self.live.desktops.shown.get(monitor).map(|s| s.1.clone()).filter(|t| !t.is_empty())?),
            "privacy" => Content::Dot(self.light.shown?, self.light.springs?.0.x, self.light.springs?.1.x),
            // "bars" chooses among HyDE's layouts for Waybar and would start it beside this bar
            _ => return None,
        })
    }
    /// The icons that are to be seen, in the user's order. New ones come last.
    fn tray(&self) -> Vec<Rc<Icon>> {
        let (order, away) = (tray::lines("tray.order"), tray::lines("tray.hidden"));
        let mut all: Vec<_> = self.signed.iter().filter_map(|a| self.icons.get(a)).filter(|i| i.shown && !i.sizes.is_empty() && !away.contains(&i.id)).cloned().collect();
        all.sort_by_key(|i| order.iter().position(|o| *o == i.id).unwrap_or(usize::MAX));
        all
    }
    /// The items from the left, in a bar this wide whose titles end at `titles`. The right side comes first: what doesn't fit beside the titles is left out, from the
    /// left. Then the left side, after the titles, and the middle, in the middle or as near to it as there is room.
    fn items(&self, monitor: &str, width: f64, titles: f64) -> Vec<Item> {
        let k = bar::text() / 13.;
        let (padding, gap) = ((PADDING * k).round(), (GROUP_GAP * k).round());
        let group = |place: &str| {
            let names = settings::text(place);
            names.split_whitespace().filter_map(|n| settings::items().find(|i| i.0 == n)).flat_map(|(name, ..)| {
                let all = if *name == "tray" { self.tray().into_iter().map(Content::Icon).collect() } else { Vec::from_iter(self.content(name, monitor)) };
                all.into_iter().map(|c| (*name, c.width(k), c))
            }).collect::<Vec<_>>()
        };
        let place = |from: f64, (name, w, content): (&'static str, f64, Content)| {
            Item { name, content, x: from + padding, w, area: rect(from, 0., w + 2. * padding, bar::height()) }
        };
        let (mut right, mut end) = (vec![], width);
        for i in group("bar.right").into_iter().rev() {
            let from = end - i.1 - 2. * padding;
            if from < titles {
                break;
            }
            right.push(place(from, i));
            end = from;
        }
        right.reverse();
        let (mut all, mut start) = (vec![], titles + gap);
        for i in group("bar.left") {
            let to = start + i.1 + 2. * padding;
            if to > end {
                break;
            }
            all.push(place(start, i));
            start = to;
        }
        let mut middle = group("bar.center");
        let long = |m: &[(&str, f64, Content)]| m.iter().map(|i| i.1 + 2. * padding).sum::<f64>();
        let (low, high) = (if all.is_empty() { start } else { start + gap }, end - gap);
        while !middle.is_empty() && long(&middle) > high - low {
            middle.pop();
        }
        let long = long(&middle);
        let mut x = ((width - long) / 2.).round().min(high - long).max(low);
        for i in middle {
            let to = x + i.1 + 2. * padding;
            all.push(place(x, i));
            x = to;
        }
        all.extend(right);
        all
    }
    /// The titles keep this much free on the right: the clock and Control Center. AppKit asks the window server for the number (SLSStatusBarGetRequiredSpace), which
    /// gives none; the two that can't be taken out of the Mac's bar are our guess.
    pub fn reserved(&self) -> f64 {
        let k = bar::text() / 13.;
        ["control-center", "clock"].iter().filter_map(|n| self.content(n, "")).map(|c| c.width(k) + 2. * (PADDING * k).round()).sum()
    }
    pub fn width(&self, monitor: &str) -> f64 {
        self.all.iter().find(|b| b.name == monitor).map_or(0., |b| b.size.0 as f64)
    }
    fn laid(&self, width: f64) -> bar::Laid {
        self.titles.lay(bar::height(), width, self.reserved())
    }
    fn here(&self, monitor: &str, width: f64) -> Vec<Item> {
        self.items(monitor, width, self.laid(width).places.last().map_or(0., |p| p.x + p.w))
    }
    /// The pill of an item on that display.
    pub fn place(&self, monitor: &str, name: &str) -> Option<Rect> {
        self.here(monitor, self.width(monitor)).into_iter().find(|i| i.name == name || menu_of(i.name) == Some(name)).map(|i| bar::around(i.x, i.w, bar::height()))
    }
}

impl Bar {
    fn tell_mark(&self) {
        let m = self.mark;
        hypr::request(&format!("liquidnix workspace {} {} {} {} {}", self.name, m.x, m.y, m.w, m.h));
    }
    fn new(gfx: &Gfx, output: WlOutput, name: String) -> Self {
        let layer = gfx.shell.create_layer_surface(&gfx.qh, gfx.compositor.create_surface(&gfx.qh), Layer::Top, Some("liquidnix-bar"), Some(&output));
        layer.set_anchor(Edge::TOP | Edge::LEFT | Edge::RIGHT);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let view = gfx.viewporter.get_viewport(layer.wl_surface(), &gfx.qh, ());
        Self { layer, view, name, output, scale: 1., size: (0, 0), asked: 0, pressed: None, dirty: true, waiting: false, shown: None, mark: Rect::default(), awake: None }
    }
    /// Asks for the height that the text and the display's scale need.
    fn fit(&mut self, gfx: &Gfx, scale: f64) -> Result<(), Box<dyn Error>> {
        let (height, grid) = (bar::height(), draw::grid(scale));
        let whole = ((height / grid).ceil() * grid) as i32;
        if (self.scale, self.asked) == (scale, whole) && self.shown.as_ref().is_none_or(|s| s.size == bar::text()) {
            return Ok(());
        }
        (self.scale, self.asked, self.shown, self.dirty) = (scale, whole, None, true);
        self.layer.set_size(0, whole as u32);
        self.layer.set_exclusive_zone(height as i32);
        let area = Region::new(&gfx.compositor)?;
        area.add(0, 0, i32::MAX, height as i32);
        self.layer.set_input_region(Some(area.wl_region()));
        self.layer.commit();
        Ok(())
    }
}

/// Titles and items in a bar this wide.
fn paint(c: &Context, shown: &Shown) {
    let (dark, size, height) = (shown.dark, shown.size, bar::height());
    let ink = if dark { (0., 0., 0., 1.) } else { (1., 1., 1., 1.) };
    // -[NSMenuBarItemView …] 7ff8078d8c77: from the bottom of the bar
    let base = height - ((height - CAPITALS * size) / 2.).floor() - 1.;
    symbols::logo(c, draw::snap(c, shown.titles.logo), height / 2., size, ink);
    for (i, (title, x, w)) in shown.titles.texts.iter().enumerate() {
        draw::text(c, title, size, if i == 0 { "Bold" } else { "" }, (*x, base), Some(w + 1.), ink);
    }
    let k = size / 13.;
    for i in &shown.items {
        match &i.content {
            // In the middle, as AppKit puts a button's picture
            Content::Icon(icon) => draw_icon(c, icon, rect(draw::snap(c, i.x), draw::snap(c, (height - i.w) / 2.), i.w, i.w), ink),
            // StatusItemLabel, 1002d6b8a: text stands 15 below the top of the content, which is the line of the titles, and symbols 16
            Content::Clock(text) => drop(draw::text(c, text, size, "Digits", (i.x, base), None, ink)),
            Content::Symbol(sign, _) => {
                let middle = (i.x + i.w / 2., base + k - 5. * k);
                sign.paint(c, middle, 14. * k, |c, name| symbols::item(c, name.0, (-i.w / 2., i.w), 5. * k, k, ink));
            }
            Content::Title(text) => drop(draw::text(c, text, size, "", (i.x, base), None, ink)),
            Content::Dot(s, size, opacity) => {
                let (w, (r, g, b, _)) = (i.w * size, dot_colour(*s, dark));
                draw::fill(c, rect(i.x + (i.w - w) / 2., (height - w) / 2., w, w), w / 2., (r, g, b, *opacity));
            }
            Content::Desktops(all, _) => for ((_, name, urgent), at) in all.iter().zip(places_of(c, i, all, k, height)) {
                if *urgent {
                    draw::fill(c, at, at.h / 2., URGENT);
                }
                draw::text(c, name, size, "", (at.x + (at.w - draw::measure(name, size, "")) / 2., base), None, if *urgent { (1., 1., 1., 1.) } else { ink });
            },
            Content::Reading(name, w, text, _) => {
                symbols::item(c, name, (i.x, w * k), base + k, k, ink);
                draw::text(c, text, size, "Digits", (i.x + ((w + READING_GAP) * k).round(), base), None, ink);
            }
            Content::Battery(b, number) => {
                if *number {
                    draw::text(c, &percent(b), BATTERY_TEXT * k, "", (i.x, base), None, ink);
                }
                symbols::battery(c, (i.x + i.w - (26. * k).round(), draw::snap(c, base - 11. * k)), k, *b, dark);
            }
        }
    }
}
fn places_of(c: &Context, i: &Item, all: &[(String, String, bool)], k: f64, height: f64) -> Vec<Rect> {
    let h = draw::snap(c, DESKTOP.2 * k);
    desktops(all, k).into_iter().map(|(x, w)| rect(i.x + x, draw::snap(c, (height - h) / 2.), w, h)).collect()
}
fn draw_icon(c: &Context, icon: &Icon, at: Rect, ink: Rgba) {
    // The smallest that needn't be enlarged
    let Some(image) = icon.sizes.iter().rev().find(|s| s.width().max(s.height()) as f64 >= at.w * draw::dense(c)).or(icon.sizes.first()) else { return };
    let k = at.w / image.width().max(image.height()) as f64;
    let _ = c.save();
    c.translate(at.x + (at.w - image.width() as f64 * k) / 2., at.y + (at.h - image.height() as f64 * k) / 2.);
    c.scale(k, k);
    let picture = cairo::SurfacePattern::create(image);
    picture.set_filter(cairo::Filter::Best);
    picture.set_extend(cairo::Extend::Pad); // or its edge would fade into the next pixel
    c.rectangle(0., 0., image.width() as f64, image.height() as f64);
    c.clip();
    if icon.shape {
        c.set_source_rgba(ink.0, ink.1, ink.2, ink.3);
        let _ = c.mask(&picture);
    } else {
        let _ = c.set_source(&picture);
        let _ = c.paint();
    }
    let _ = c.restore();
}
/// From alpha, red, green, blue to cairo's order, multiplied with the opacity.
fn pixels((w, h, mut data): (i32, i32, Vec<u8>)) -> Option<ImageSurface> {
    for p in data.chunks_exact_mut(4) {
        let a = p[0] as u32;
        let by = |v: u8| ((v as u32 * a + 127) / 255) as u8;
        let all = [by(p[3]), by(p[2]), by(p[1]), a as u8];
        p.copy_from_slice(&all);
    }
    ImageSurface::create_for_data(data, cairo::Format::ARgb32, w, h, w * 4).ok()
}
/// Height of San Francisco's capital letters, for 1 point.
const CAPITALS: f64 = 1443. / 2048.;

impl State {
    /// A bar on every display, or none.
    pub fn place_bars(&mut self) {
        if !self.bars.on || !on() {
            self.bars.all.clear();
            self.bars.sources.want(&[], &self.sender);
            self.show_tray(false);
            if self.bars.on {
                app_menus::want(&self.sender);
            }
            return;
        }
        let names: Vec<(String, WlOutput)> = self.outputs.outputs().filter_map(|o| Some((self.outputs.info(&o)?.name?, o))).collect();
        self.bars.all.retain(|b| names.iter().any(|(n, o)| *n == b.name && *o == b.output));
        for (name, output) in names {
            let at = self.bars.all.iter().position(|b| b.name == name).unwrap_or_else(|| {
                self.bars.all.push(Bar::new(&self.gfx, output, name.clone()));
                self.bars.all.len() - 1
            });
            if let Err(e) = self.bars.all[at].fit(&self.gfx, hypr::monitor(Some(&name)).look.scale) {
                eprintln!("liquidnix-shell: no menu bar on {name}: {e}");
                self.bars.all.remove(at);
            }
        }
        let names = ["bar.left", "bar.center", "bar.right"].map(settings::text).join(" ");
        self.bars.sources.want(&names.split_whitespace().collect::<Vec<_>>(), &self.sender);
        self.show_tray(names.split_whitespace().any(|n| n == "tray"));
        self.keep_awake(self.bars.awake && names.split_whitespace().any(|n| n == "awake"));
        app_menus::want(&self.sender);
        self.tick();
        self.bars.dirty();
    }

    pub fn draw_bars(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.bars.all.iter().any(|b| b.dirty && !b.waiting) {
            return Ok(());
        }
        let moving = self.bars.step();
        for i in 0..self.bars.all.len() {
            let (size, scale) = (self.bars.all[i].size, self.bars.all[i].scale);
            if !self.bars.all[i].dirty || self.bars.all[i].waiting || size.0 == 0 || size.1 == 0 {
                continue;
            }
            let dark = self.bars.bright.contains(&self.bars.all[i].name);
            let (items, titles) = (self.bars.here(&self.bars.all[i].name, size.0 as f64), self.bars.laid(size.0 as f64));
            let b = &mut self.bars.all[i];
            b.dirty = false;
            let now = Shown { titles, dark, size: bar::text(), items };
            if moving {
                (b.dirty, b.waiting) = (true, true);
                let surface = b.layer.wl_surface();
                surface.frame(&self.gfx.qh, surface.clone());
            }
            if b.shown.as_ref() == Some(&now) {
                if moving {
                    b.layer.commit();
                }
                continue;
            }
            let picture = draw::canvas(size.0 as f64, size.1 as f64, scale)?;
            let c = Context::new(&picture)?;
            paint(&c, &now);
            // The highlight is the plugin's (Workspaces.hpp)
            let mark = now.items.iter().find_map(|i| {
                let Content::Desktops(all, shown) = &i.content else { return None };
                places_of(&c, i, all, now.size / 13., bar::height()).into_iter().nth(all.iter().position(|d| d.0 == *shown)?)
            }).unwrap_or_default();
            drop(c);
            if b.mark != mark {
                b.mark = mark;
                b.tell_mark();
            }
            picture.flush();
            let (w, h) = (picture.width(), picture.height());
            let (buffer, canvas) = self.gfx.pool.create_buffer(w, h, picture.stride(), wl_shm::Format::Argb8888)?;
            picture.with_data(|d| canvas[..d.len()].copy_from_slice(d))?;
            let surface = b.layer.wl_surface();
            buffer.attach_to(surface)?;
            b.view.set_destination(size.0, size.1);
            let (from, to) = b.shown.as_ref().and_then(|s| s.changed(&now)).unwrap_or((0., size.0 as f64));
            let (from, to) = ((from * scale).floor().max(0.) as i32, ((to * scale).ceil() as i32).min(w));
            surface.damage_buffer(from, 0, to - from, h);
            surface.commit();
            b.shown = Some(now);
        }
        Ok(())
    }

    pub fn bar_configured(&mut self, layer: &LayerSurface, size: (i32, i32)) {
        let Some(i) = self.bars.of(layer.wl_surface()) else { return };
        let b = &mut self.bars.all[i];
        if b.size != size {
            (b.size, b.shown) = (size, None);
        }
        (b.dirty, b.waiting) = (true, false);
    }
    pub fn bar_closed(&mut self, layer: &LayerSurface) {
        let surface = layer.wl_surface();
        self.bars.all.retain(|b| b.layer.wl_surface() != surface);
    }
    /// The answer to `liquidnix ink`.
    pub fn bar_inks(&mut self, answer: &str) {
        self.bars.all.iter().filter(|b| b.mark.w > 0.).for_each(Bar::tell_mark); // the plugin may have just come
        self.bars.bright = answer.lines().filter_map(|l| l.strip_suffix(" dark")).map(Into::into).collect();
        self.bars.dirty();
    }
    /// The displays stay on and the computer awake while a bar is there to ask for it.
    pub fn keep_awake(&mut self, on: bool) {
        self.bars.awake = on;
        for b in &mut self.bars.all {
            match (&self.gfx.idle, on) {
                (Some(idle), true) if b.awake.is_none() => b.awake = Some(idle.create_inhibitor(b.layer.wl_surface(), &self.gfx.qh, ())),
                (_, false) => b.awake.take().iter().for_each(ZwpIdleInhibitorV1::destroy),
                _ => {}
            }
        }
        self.bars.dirty();
    }
    fn show_tray(&mut self, on: bool) {
        if !on {
            (self.bars.host, self.bars.signed) = (None, vec![]);
            self.bars.icons.clear();
        } else if self.bars.host.is_none() {
            self.bars.host = Some(tray_host::start(&self.sender));
        }
    }
    pub fn bar_tray(&mut self, change: tray_host::Change) {
        if self.bars.host.is_none() {
            return; // it had just been sent
        }
        match change {
            tray_host::Change::All(all) => {
                self.bars.icons.retain(|a, _| all.contains(a));
                self.bars.signed = all;
            }
            tray_host::Change::One(address, r) => {
                let named = r.look.name.as_deref().and_then(|n| self.icons.tray(n));
                let (sizes, shape) = named.unwrap_or_else(|| (r.look.pixels.and_then(pixels).into_iter().collect(), false));
                let icon = Icon { address: address.clone(), id: r.id, shown: r.shown, only_menu: r.only_menu, sizes, shape };
                self.bars.icons.insert(address, Rc::new(icon));
            }
        }
        self.bars.dirty();
    }
    /// Hands it to the app, whose menu may come back.
    fn click_icon(&self, icon: &Icon, how: tray::Click, monitor: String, place: Rect) {
        let (sender, address) = (self.sender.clone(), icon.address.clone());
        std::thread::spawn(move || {
            let mouse = hypr::json("cursorpos");
            let at = ["x", "y"].map(|k| mouse[k].as_f64().unwrap_or(0.) as i32);
            match tray::click(&address, how, at.into()) {
                Ok(items) if items.is_empty() => {}
                Ok(items) => drop(sender.send(Event::TrayMenu(monitor, place, items))),
                Err(e) => eprintln!("liquidnix-shell: tray: {e}"),
            }
        });
    }
    pub fn bar_frame(&mut self, surface: &WlSurface) {
        if let Some(i) = self.bars.of(surface) {
            self.bars.all[i].waiting = false;
        }
    }
    pub fn bar_live(&mut self, change: live::Change) {
        if self.bars.live.take(change) {
            let wanted = self.bars.live.sensors.first().map(|s| s.0);
            if self.bars.light.wanted != wanted {
                self.bars.light.wanted = wanted;
                // It may have to wait for the colour that is there
                let left = self.bars.light.since.map_or(Duration::ZERO, |t| DOT_KEEPS.saturating_sub(t.elapsed()));
                let _ = self.events.insert_source(Timer::from_duration(left + Duration::from_millis(10)), |_, _, state| {
                    state.bars.dirty();
                    TimeoutAction::Drop
                });
            }
            self.bars.dirty();
        }
    }
    pub fn bar_app(&mut self, front: app_menus::Front) {
        let same = self.bars.titles.front.is(&front);
        self.bars.titles = bar::Titles::new(&self.apps, front);
        self.bars.dirty();
        // An open menu shows what is new in it, as long as its app is in front
        let titles = self.bars.titles.clone();
        if let Some(m) = &mut self.modal && let Popup::Bar(menu, title, old) = &mut m.popup && same && !menu.flashing() && let Some(was) = old.name(*title) {
            let Some(at) = (0..titles.count()).find(|&i| titles.name(i).as_deref() == Some(was.as_str())) else { return self.close_popup() };
            if let Some(own) = titles.own(at) && !own.rows.is_empty() {
                menu.replace(own.rows.clone());
            }
            (*title, *old) = (at, titles);
            m.overlay.dirty = true;
        }
    }

    // -- The mouse --

    /// Whether this was for a bar.
    pub fn bar_pointer(&mut self, e: &PointerEvent) -> bool {
        let Some(i) = self.bars.of(&e.surface) else { return false };
        if self.bar_held(i, e) {
            return true;
        }
        let (name, width, mut at) = (self.bars.all[i].name.clone(), self.bars.all[i].size.0 as f64, e.position);
        if self.bars.all[i].pressed.is_some() && matches!(e.kind, PointerEventKind::Release { .. }) {
            at = hypr::mouse_on(&name); // Hyprland tells a layer nothing about a mouse that leaves it with the button down
        }
        let hit = self.bars.here(&name, width).into_iter().find(|i| i.area.has(at));
        let item = || hit.clone();
        if let Some(on) = item() && let Content::Icon(icon) = &on.content {
            let place = bar::around(on.x, on.w, bar::height());
            let how = match e.kind {
                PointerEventKind::Press { button: LEFT, .. } if icon.only_menu => tray::Click::Right,
                PointerEventKind::Press { button: LEFT, .. } => {
                    self.bars.all[i].pressed = Some(on.key().into());
                    return true;
                }
                PointerEventKind::Release { button: LEFT, .. } if self.bars.all[i].pressed.take().is_some_and(|p| p == on.key()) => tray::Click::Left,
                PointerEventKind::Press { button: MIDDLE, .. } => tray::Click::Middle,
                PointerEventKind::Press { button: RIGHT, .. } => tray::Click::Right,
                PointerEventKind::Axis { vertical, horizontal, .. } => {
                    let across = horizontal.absolute.abs() > vertical.absolute.abs();
                    self.bars.turned += if across { horizontal.absolute } else { vertical.absolute };
                    let steps = (self.bars.turned / STEP).trunc();
                    self.bars.turned -= steps * STEP;
                    if steps == 0. {
                        return true;
                    }
                    tray::Click::Wheel((steps * -120.) as i32, across)
                }
                _ => return true,
            };
            self.click_icon(icon, how, name, place);
            return true;
        }
        if let Some(on) = item() && let Content::Desktops(all, _) = &on.content {
            match e.kind {
                PointerEventKind::Press { button: LEFT, .. } => {
                    let x = at.0 - on.x;
                    if let Some(i) = desktops(all, bar::text() / 13.).iter().position(|p| x >= p.0 && x < p.0 + p.1) {
                        hypr::dispatch(&format!("focus({{ workspace = {:?} }})", all[i].0));
                    }
                    return true;
                }
                PointerEventKind::Axis { vertical, .. } => {
                    self.bars.turned += vertical.absolute;
                    let steps = (self.bars.turned / STEP).trunc();
                    self.bars.turned -= steps * STEP;
                    for _ in 0..steps.abs() as i32 {
                        hypr::dispatch(if steps < 0. { "focus({ workspace = \"e-1\" })" } else { "focus({ workspace = \"e+1\" })" });
                    }
                    return true;
                }
                _ => {}
            }
        }
        match e.kind {
            PointerEventKind::Press { button: LEFT, .. } => {
                let titles = self.bars.titles.clone();
                match bar::title_at(&self.bars.laid(width).places, at.0) {
                    Some(title) => {
                        let held = (Instant::now(), (at.0, at.1 - self.screen_of(i).1));
                        self.open_bar_menu(title, titles, Some(name), Some(held));
                    }
                    None => match item() {
                        Some(on) if message_of(on.name).is_some() => self.bars.all[i].pressed = Some(on.name.into()),
                        Some(on) => if let Some(menu) = menu_of(on.name) {
                            self.open_item_menu(menu, name, Some(bar::around(on.x, on.w, bar::height())));
                        },
                        None => {}
                    },
                }
            }
            PointerEventKind::Release { button: LEFT, .. } => {
                let over = item().map(|i| i.name);
                match self.bars.all[i].pressed.take().filter(|p| Some(p.as_str()) == over).and_then(|p| message_of(&p)) {
                    Some("awake") => self.keep_awake(!self.bars.awake),
                    Some(message) => self.message(message),
                    None => {}
                }
            }
            PointerEventKind::Press { button: RIGHT, .. } => {
                if let Some((on, menu)) = item().and_then(|i| Some((menu_of(i.name)?, i))).map(|(m, i)| (i, m)) {
                    self.open_item_menu(menu, name, Some(bar::around(on.x, on.w, bar::height())));
                }
            }
            PointerEventKind::Axis { vertical, .. } if item().is_some_and(|i| i.name == "volume" || i.name == "brightness") => {
                self.bars.turned += vertical.absolute;
                let steps = (self.bars.turned / STEP).trunc();
                self.bars.turned -= steps * STEP;
                if steps != 0. {
                    let by = if item().is_some_and(|i| i.name == "brightness") {
                        // Never black: the way back must stay visible
                        format!("brightnessctl -q -c backlight -n5% set {}%{}", (steps.abs() * 5.) as i32, if steps < 0. { '+' } else { '-' })
                    } else {
                        crate::system::sound_command(false, crate::system::Sound::By(steps * -0.05))
                    };
                    let _ = self.jobs.send(Job::Run(by));
                }
            }
            _ => {}
        }
        true
    }

    fn screen_of(&self, bar: usize) -> (f64, f64) {
        self.outputs.info(&self.bars.all[bar].output).and_then(|i| i.logical_size).map_or((0., 0.), |(w, h)| (w as f64, h as f64))
    }

    /// The button that opened the menu is still down, so the mouse still belongs to the bar.
    fn bar_held(&mut self, i: usize, e: &PointerEvent) -> bool {
        let size = self.screen_of(i);
        if !self.menu().is_some_and(|m| m.held.is_some() && !m.flashing()) {
            return false;
        }
        match e.kind {
            PointerEventKind::Motion { .. } => self.bar_menu_moves(size, e.position),
            PointerEventKind::Release { .. } => {
                let Some(outcome) = self.menu().map(|m| m.release(size, e.position, Instant::now())) else { return false };
                if let Some(m) = &self.modal {
                    m.take_keys();
                }
                self.outcome(outcome);
            }
            _ => return false,
        }
        true
    }

    /// Another title: its menu opens at once, as long as one is open.
    pub fn bar_menu_moves(&mut self, size: (f64, f64), at: (f64, f64)) {
        let Some(m) = &mut self.modal else { return };
        let Popup::Bar(menu, title, titles) = &mut m.popup else { return };
        let over = bar::title_at(&titles.lay(m.top, size.0, self.bars.reserved()).places, at.0).filter(|t| at.1 < m.top && t != title);
        if let Some(t) = over {
            let (titles, held) = (titles.clone(), menu.held);
            return self.open_bar_menu(t, titles, None, held);
        }
        let outcome = menu.point(size, at, Instant::now());
        self.outcome(outcome);
    }

    /// `place`: its pill, if that is known.
    pub fn open_item_menu(&mut self, name: &str, monitor: String, place: Option<Rect>) {
        let own = place.or_else(|| self.bars.place(&monitor, name));
        let Some(place) = own.or_else(|| bar::item_place(&monitor, hypr::mouse_on(&monitor).0)) else { return };
        let mut menu = Menu::new(self.item_menu(name), Anchor::At(place.x + 1., bar::below(hypr::monitor(Some(&monitor)).reserved_top) + 1.));
        menu.watch = (name == "network").then_some(crate::menu::Watch::Wifi);
        menu.title = Some(place);
        self.open_popup(Popup::Menu(menu), Some(monitor));
    }

    // -- The clock --

    /// Shows the time of now, and sets the timer to the next change.
    pub fn tick(&mut self) {
        let Some(timer) = self.bars.timer.as_ref().map(|t| t.as_raw_fd()) else { return };
        let now = SystemTime::now();
        let text = notify::written(now, &bar::clock_format());
        let now = now.duration_since(SystemTime::UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
        if text != self.bars.clock {
            self.bars.clock = text;
            self.bars.dirty();
        }
        let every = if settings::on("clock.seconds") { 1 } else { 60 };
        let next = [0, 0, if on() { now - now.rem_euclid(every) + every } else { 0 }, 0];
        // SAFETY: `next` is an itimerspec: the interval, then when.
        unsafe { timerfd_settime(timer, ABSOLUTE | CANCEL_ON_SET, &next, std::ptr::null_mut()) };
    }

    /// The clock's timer counts in the time of day, so it is right after sleep, and it rings if the time is set.
    pub fn start_bars(&mut self, events: &EventLoop<'static, State>) -> Result<(), Box<dyn Error>> {
        // SAFETY: a new file, owned here.
        let timer = unsafe {
            let fd = timerfd_create(0 /* CLOCK_REALTIME */, 0o4000 /* TFD_NONBLOCK */ | 0o2000000 /* TFD_CLOEXEC */);
            if fd < 0 {
                return Err(io::Error::last_os_error().into());
            }
            OwnedFd::from_raw_fd(fd)
        };
        events.handle().insert_source(Generic::new(File::from(timer.try_clone()?), Interest::READ, Mode::Level), |_, fd, state| {
            let _ = (&**fd).read(&mut [0; 8]); // it fails if the time was set, which is a reason to look, too
            state.tick();
            Ok(PostAction::Continue)
        })?;
        self.bars.timer = Some(timer);
        self.bars.on = true;
        self.bars.titles = bar::Titles::new(&self.apps, app_menus::Front { class: self.front_class(), ..Default::default() });
        self.place_bars();
        // The plugin may still be on its way; it says when the ink changes.
        let sender = self.sender.clone();
        let _ = events.handle().insert_source(calloop::timer::Timer::from_duration(Duration::from_millis(300)), move |_, _, _| {
            let _ = sender.send(Event::Ink(hypr::request("liquidnix ink").unwrap_or_default()));
            calloop::timer::TimeoutAction::Drop
        });
        Ok(())
    }
}

const ABSOLUTE: c_int = 1;
const CANCEL_ON_SET: c_int = 2;

unsafe extern "C" {
    fn timerfd_create(clock: c_int, flags: c_int) -> c_int;
    fn timerfd_settime(fd: c_int, flags: c_int, new: *const [i64; 4], old: *mut [i64; 4]) -> c_int;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dot_grows_keeps_its_colour_and_leaves() {
        let (start, after) = (Instant::now(), Duration::from_secs_f64);
        let mut l = Light { wanted: Some(Sensor::Screen), ..Default::default() };
        l.settle(start);
        assert!(l.moving() && l.shown == Some(Sensor::Screen));
        assert_eq!(l.springs.map(|s| (s.0.x, s.1.x)), Some((0., 1.)), "it comes by its size only");
        l.step(0.25); // critically damped with a response of .5: 1 - (1 + pi) / e^pi
        assert!((l.springs.unwrap().0.x - 0.8210).abs() < 1e-3);
        l.step(2.);
        assert!(!l.moving());
        l.wanted = Some(Sensor::Camera);
        l.settle(start + after(0.1));
        assert_eq!(l.shown, Some(Sensor::Camera), "what matters more doesn't wait");
        l.wanted = Some(Sensor::Sound);
        l.settle(start + after(3.));
        assert_eq!(l.shown, Some(Sensor::Camera));
        l.settle(start + after(3.2));
        assert_eq!(l.shown, Some(Sensor::Sound));
        l.wanted = None;
        l.settle(start + after(4.));
        assert!(!l.moving(), "three seconds at least");
        l.settle(start + after(6.3));
        l.step(0.25);
        let s = l.springs.unwrap();
        assert!((s.0.x - 0.179).abs() < 1e-3 && s.0.x == s.1.x, "it goes by both");
        l.step(2.);
        assert!(l.shown.is_none() && !l.moving());
    }

    #[test]
    fn another_strength_is_no_other_symbol() {
        assert!(same_symbol("wifi-0", "wifi-3") && same_symbol("sound-1", "sound-3") && !same_symbol("sound-1", "sound-muted") && !same_symbol("wifi-3", "wifi-off"));
        assert!(Name("wifi-off").is_slashed(Name("wifi-2")) && !Name("sound-muted").is_slashed(Name("sound-2")));
    }

    fn bars() -> Bars {
        for (key, names) in [("bar.right", "battery volume network search control-center clock"), ("bar.left", ""), ("bar.center", "cpu memory")] {
            settings::force(key, serde_json::json!(names));
        }
        let live = Live { network: Some("wifi-3"), volume: Some("sound-2"), battery: None, ..Live::default() };
        Bars { clock: "Wed Dec 23  12:32\u{202f}AM".into(), live, ..Default::default() }
    }

    /// The windows of a Mac's items.
    #[test]
    fn items_as_wide_as_on_the_mac() {
        let all = bars().items("", 1920., 400.);
        let widths: Vec<_> = all.iter().map(|i| (i.name, i.area.w)).collect();
        let clock = if crate::font::file("SFNS.ttf").is_file() { 166. } else { all[4].area.w };
        assert_eq!(widths, [("volume", 38.), ("network", 38.), ("search", 31.), ("control-center", 42.), ("clock", clock)]);
        assert_eq!((all[4].area.x + all[4].area.w, all[0].x - all[0].area.x), (1920., 8.));
        assert!(all.windows(2).all(|w| w[0].area.x + w[0].area.w == w[1].area.x));
    }
    #[test]
    fn items_give_way_to_the_titles() {
        let names = |titles: f64| bars().items("", 1920., titles).iter().map(|i| i.name).collect::<Vec<_>>();
        let first = bars().items("", 1920., 0.)[0].area.x;
        assert_eq!((names(first).len(), names(first + 1.)[0]), (5, "network"));
    }
    #[test]
    fn the_middle_moves_out_of_the_way() {
        let mut bars = bars();
        (bars.live.cpu, bars.live.memory) = (Some(5), Some(104));
        let middle = |titles: f64| bars.items("", 1920., titles).into_iter().filter(|i| ["cpu", "memory"].contains(&i.name)).map(|i| (i.name, i.area)).collect::<Vec<_>>();
        let m = middle(300.);
        assert!((m[0].1.x + (m[1].1.x + m[1].1.w) - 1920.).abs() <= 1. && m[1].1.x == m[0].1.x + m[0].1.w);
        assert_eq!(middle(1000.)[0].1.x, 1008.);
        assert_eq!(middle(1500.).iter().map(|i| i.0).collect::<Vec<_>>(), ["cpu"]);
        // A load of one digit takes the room of two
        let w = m[0].1.w;
        bars.live.cpu = Some(55);
        assert_eq!(bars.items("", 1920., 300.)[0].area.w, w);
    }
    #[test]
    fn only_what_changed_is_drawn_again() {
        let mut bars = bars();
        let shown = |b: &Bars| Shown { titles: Default::default(), dark: false, size: 13., items: b.items("", 1920., 400.) };
        let old = shown(&bars);
        assert_eq!(old.changed(&old.clone()), None);
        assert!(bars.live.take(live::Change::Network(Some("wifi-1"))));
        let new = shown(&bars);
        assert_eq!(old.changed(&new), Some((new.items[1].area.x, new.items[1].area.x + 38.)));
        // Another one comes in the middle: everything to its left moves
        assert!(bars.live.take(live::Change::Battery(Some(Battery { percent: 50, ..Default::default() }))));
        assert_eq!(new.changed(&shown(&bars)), Some((new.items[0].area.x - 42., new.items[0].area.x)));
    }
}
