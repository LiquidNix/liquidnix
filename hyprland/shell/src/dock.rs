//! The Dock, on one monitor or on several. Geometry: layout.rs. All Docks show the same apps; a minimised window is in the one of
//! its monitor.
use crate::{Action, State, alert::Question, apps::{self, App}, badges::{self, Asking}, draw::{self, Look, Rect, Text, rect}, hypr, layout::{self, DROP, MOVE, SEPARATOR, Side}, menu::{Anchor as MenuAnchor, Item, Menu}, overlay::{Gfx, Marker, Overlay, Recipe, Scene}, settings, trash};
use cairo::{Context, ImageSurface};
use calloop::timer::{TimeoutAction, Timer};
use smithay_client_toolkit::{
    compositor::Region,
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerSurface}},
};
use std::{error::Error, time::{Duration, Instant}};
use wayland_client::protocol::{wl_output::WlOutput, wl_shm};
use wayland_protocols::wp::viewporter::client::wp_viewport::WpViewport;

#[derive(Clone)]
enum Tile {
    App(App),
    Separator,
    Window(Minimized),
    Trash,
    /// Room for an icon that is being dragged, and its share of the full width.
    Gap(Place, f64),
    /// An app that isn't kept, while its icon comes or goes: its size and its opacity.
    Passing(App, f64, f64),
    /// The place of the divider before the other apps, while it closes.
    Space(f64),
}

/// Between which apps an icon goes: of those that stay in the Dock, or of the others that run. The one that is dragged doesn't count.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Place {
    Kept(usize),
    Running(usize),
}

struct Gap {
    place: Place,
    move_: Fish,
}

/// A minimised window. Its tile opens while the window flies in, and closes when it leaves.
#[derive(Clone)]
struct Minimized {
    id: i32,
    address: String,
    monitor: String,
    title: String,
    app: App,
    since: Instant,
    closing: bool,
    /// Of the window.
    size: (f64, f64),
}

/// As long as the genie effect, with the same easing as the bending window.
const TILE_SECONDS: f64 = 0.5;

/// layout() tells a divider by its width.
fn share(w: f64) -> f64 {
    if w == SEPARATOR { w + 1e-9 } else { w }
}

impl Minimized {
    fn moving(&self) -> bool {
        self.since.elapsed().as_secs_f64() < TILE_SECONDS
    }
    /// Share of the full width.
    fn width(&self) -> f64 {
        let open = layout::ease(self.since.elapsed().as_secs_f64() / TILE_SECONDS);
        share(if self.closing { 1. - open } else { open })
    }
}

/// An app that is only in the Dock while it runs. Its icon comes in 350 ms, from a tenth of its size (-[DockBar handleDockEventAppLaunch:...], 0x1001318df), and
/// goes to nothing in 500 ms (handleDockEventAppDeath, 0x100132453), both with the Dock's cosine. The room for it is as wide as the icon.
struct Runner {
    id: String,
    size: Fish,
    alpha: Fish,
}

impl Runner {
    fn new(id: String, quiet: bool) -> Self {
        let fish = |from: f64| if quiet { Fish::at(1.) } else { Fish { from, to: 1., start: Instant::now(), ms: 350. } };
        Self { id, size: fish(0.1), alpha: fish(0.) }
    }
    fn go(&mut self, to: f64, ms: f64) {
        self.size.go(to, ms);
        self.alpha.go(to, ms);
    }
}

/// Goes from one value to the other with the Dock's easing: magnification, room for an icon, hiding.
struct Fish {
    from: f64,
    to: f64,
    start: Instant,
    ms: f64,
}

impl Fish {
    fn at(value: f64) -> Self {
        Self { from: value, to: value, start: Instant::now(), ms: 1. }
    }
    fn value(&self) -> f64 {
        self.by(layout::ease)
    }
    fn by(&self, ease: fn(f64) -> f64) -> f64 {
        self.from + (self.to - self.from) * ease((self.start.elapsed().as_secs_f64() * 1000. / self.ms).min(1.))
    }
    fn moving(&self) -> bool {
        self.from != self.to && self.start.elapsed().as_secs_f64() * 1000. < self.ms
    }
    fn go(&mut self, to: f64, ms: f64) {
        if self.to != to {
            *self = Fish { from: self.value(), to, start: Instant::now(), ms };
        }
    }
}

/// The name above a tile. It appears at once, and fades when the mouse leaves the Dock (`blendAwayLabel`, 0x1000c2164).
struct Label {
    tile: usize,
    leaving: Option<Instant>,
}

impl Label {
    const FADE: f64 = 0.3;
    fn alpha(&self) -> f64 {
        self.leaving.map_or(1., |t| 1. - layout::ease(t.elapsed().as_secs_f64() / Self::FADE))
    }
}

struct Launch {
    id: String,
    start: Instant,
    /// When the hop in progress ends the animation.
    end: Option<f64>,
}

enum End {
    /// Flies from there to its place.
    Home(Rect),
    /// Fades where it is.
    Gone(Rect),
}

/// An icon that is being dragged (DockBarMouseEventHandler, 0x10013e8d0).
struct Drag {
    /// Monitor of the Dock it comes from.
    dock: String,
    app: App,
    from: Place,
    /// From its corner to the pointer.
    grab: (f64, f64),
    size: f64,
    /// The pointer, on that monitor.
    at: (f64, f64),
    along: f64,
    place: Option<Place>,
    /// Since then it is far enough away to be removed.
    away: Option<Instant>,
    /// It is over the Trash, which removes it as well.
    binned: bool,
    /// "Remove" above it.
    remove: Fish,
    end: Option<(Instant, End)>,
    layers: Vec<(Overlay, (f64, f64))>,
    /// Its picture is on the screen: until then the Dock shows it.
    shown: bool,
}

/// So far the pointer moves before it is a drag (0x100360550).
const SLOP: f64 = 5.;
/// `popup-delay`: a button held this long opens the menu.
const HOLD: Duration = Duration::from_millis(500);
/// So long an icon has to be outside before it is removed.
const AWAY: Duration = Duration::from_millis(500);
/// CATransaction's own duration, for the label "Remove".
const LABEL: f64 = 250.;
/// The removed icon and its label: .25 s at speed .75.
const GONE: f64 = 0.25 / 0.75;

impl Drag {
    fn picture(&self) -> Rect {
        let here = rect(self.at.0 - self.grab.0, self.at.1 - self.grab.1, self.size, self.size);
        match &self.end {
            Some((_, End::Home(r) | End::Gone(r))) => *r,
            None => here,
        }
    }
    fn ending(&self) -> f64 {
        self.end.as_ref().map_or(0., |(t, e)| t.elapsed().as_secs_f64() / if matches!(e, End::Home(_)) { DROP } else { GONE })
    }
    fn removes(&self) -> bool {
        self.away.is_some_and(|t| t.elapsed() >= AWAY)
    }
}

/// What all Docks share.
#[derive(Default)]
pub struct Docks {
    /// This process shows them.
    pub on: bool,
    /// A plain bar instead of glass.
    pub plain: bool,
    pub all: Vec<Dock>,
    pub pins: Vec<String>,
    /// Other apps that run, in the order in which they came.
    running: Vec<Runner>,
    /// The dots of the others, which fade in 500 ms when the app is gone.
    dots: Vec<(String, Fish)>,
    divider: Option<Fish>,
    /// What ran before the Dock is known: from now on icons come and go visibly.
    pub settled: bool,
    minimized: Vec<Minimized>,
    launches: Vec<Launch>,
    /// The apps that want attention.
    asking: Vec<Asking>,
    trash_full: bool,
    gaps: Vec<Gap>,
    drag: Option<Drag>,
}

impl Docks {
    pub fn of(&mut self, surface: &wayland_client::protocol::wl_surface::WlSurface) -> Option<usize> {
        self.all.iter().position(|d| d.layer.wl_surface() == surface)
    }
    /// The one whose menu is open.
    pub fn with_menu(&mut self) -> Option<&mut Dock> {
        self.all.iter_mut().find(|d| d.menu.is_some())
    }
    /// The surfaces that carry a dragged icon.
    pub fn layers(&mut self) -> impl Iterator<Item = &mut Overlay> + use<'_> {
        self.drag.iter_mut().flat_map(|d| &mut d.layers).map(|l| &mut l.0)
    }
    pub fn unplugged(&mut self, output: &WlOutput) {
        self.all.retain(|d| d.output != *output);
    }
    fn dirty(&mut self) {
        self.all.iter_mut().for_each(|d| d.dirty = true);
    }
    /// Makes room there, and closes the place that was open.
    fn room(&mut self, place: Option<Place>) {
        for g in &mut self.gaps {
            g.move_.go(if Some(g.place) == place { 1. } else { 0. }, MOVE * 1000.);
        }
        if let Some(place) = place.filter(|p| !self.gaps.iter().any(|g| g.place == *p)) {
            self.gaps.push(Gap { place, move_: Fish { from: 0., to: 1., start: Instant::now(), ms: MOVE * 1000. } });
        }
    }
    fn hop(&mut self, id: &str, cell: f64) -> f64 {
        let Some(i) = self.launches.iter().position(|l| l.id == id) else { return self.asking.iter().find(|a| a.id == id).map_or(0., |a| a.hop(cell)) };
        let ms = self.launches[i].start.elapsed().as_secs_f64() * 1000.;
        if ms >= self.launches[i].end.unwrap_or(20. * layout::HOP_MS) {
            return 0.;
        }
        layout::launch_hop(ms, cell)
    }
}

/// Keeps room beside a Dock at a side. A surface of its own, because it tells how much of the side the menu bar leaves, and because one on a lower layer
/// comes after the bar: with the Dock's own room first, a bar that starts later would begin beside it.
struct Room {
    layer: LayerSurface,
    view: WpViewport,
    size: (i32, i32),
}

impl Drop for Room {
    fn drop(&mut self) {
        self.view.destroy();
    }
}

pub struct Dock {
    pub layer: LayerSurface,
    view: WpViewport, // the picture is in pixels
    pub name: String,
    output: WlOutput,
    pub side: Side,
    room: Option<Room>,
    glass: Marker,
    tiles: Vec<Tile>,
    markers: Vec<Marker>,
    /// Dots and divider of the light Dock.
    dark_marks: Vec<Marker>,
    label: Option<Label>,
    look: Look,
    label_glass: Marker,
    picture: Option<ImageSurface>,
    /// Of the surface.
    pub width: i32,
    pub height: i32,
    /// The surface's extent away from the edge of the screen.
    depth: f64,
    size: f64,
    /// 0: no magnification.
    magnified: f64,
    reserved: i32,
    drawn: (i32, i32),
    mouse: Option<f64>,
    hovered: Option<usize>,
    pub pressed: Option<usize>,
    press: (Instant, (f64, f64)),
    /// The tile whose menu is open: the Dock keeps its shape until the menu closes.
    pub menu: Option<usize>,
    fish: Fish,
    /// 1: behind the edge of the screen.
    hidden: Fish,
    inside: bool,
    /// Files are over it, and whether over the Trash, which takes them.
    pub takes: Option<bool>,
    pub waiting: bool,
    pub dirty: bool,
}

/// Room for the largest icon at the top of a hop, and its label.
fn depth(size: f64, magnified: f64, scale: f64) -> f64 {
    let grid = draw::grid(scale); // whole pixels, so that the picture is shown as it is
    ((layout::largest_cell(size + 6., magnified) + 90.).ceil() / grid).ceil() * grid
}
fn sizes() -> (f64, f64) {
    (settings::number("dock.size"), if settings::on("dock.magnification") { settings::number("dock.magnified") } else { 0. })
}

impl Dock {
    /// Asks for another depth if the icons or the display's scale need one.
    fn deepen(&mut self) {
        let new = depth(self.size, self.magnified, self.look.scale);
        if self.depth != new {
            self.depth = new;
            let (w, h) = if self.side == Side::Bottom { (0, new as u32) } else { (new as u32, 0) };
            self.layer.set_size(w, h);
            self.layer.commit();
            (self.waiting, self.picture) = (true, None); // until it is configured
        }
    }
    /// Where a point is in the picture.
    fn pixels(&self, at: f64) -> i32 {
        (at * self.look.scale).round() as i32
    }
    fn new(gfx: &Gfx, output: WlOutput, name: String, side: Side) -> Result<Self, Box<dyn Error>> {
        let (size, magnified) = sizes();
        let look = hypr::monitor(Some(&name)).look;
        let depth = depth(size, magnified, look.scale);
        let layer = gfx.shell.create_layer_surface(&gfx.qh, gfx.compositor.create_surface(&gfx.qh), Layer::Top, Some("liquidnix-dock"), Some(&output));
        let room = if side == Side::Bottom {
            layer.set_anchor(Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT);
            layer.set_size(0, depth as u32);
            None
        } else {
            let edge = if side == Side::Left { Anchor::LEFT } else { Anchor::RIGHT };
            layer.set_anchor(Anchor::TOP | Anchor::BOTTOM | edge);
            layer.set_size(depth as u32, 0);
            layer.set_exclusive_zone(-1);
            let room = gfx.shell.create_layer_surface(&gfx.qh, gfx.compositor.create_surface(&gfx.qh), Layer::Bottom, Some("liquidnix-room"), Some(&output));
            room.set_anchor(Anchor::TOP | Anchor::BOTTOM | edge);
            room.set_size(1, 0);
            room.set_input_region(Some(Region::new(&gfx.compositor)?.wl_region()));
            let view = gfx.viewporter.get_viewport(room.wl_surface(), &gfx.qh, ());
            room.commit();
            Some(Room { layer: room, view, size: (0, 0) })
        };
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let label_glass = Marker::new(gfx, layer.wl_surface())?; // below the Dock's glass in the list, which is above it on the screen
        let glass = Marker::new(gfx, layer.wl_surface())?;
        layer.set_input_region(Some(Region::new(&gfx.compositor)?.wl_region()));
        layer.commit();
        let view = gfx.viewporter.get_viewport(layer.wl_surface(), &gfx.qh, ());
        Ok(Self {
            layer, view, name, output, side, room, glass, tiles: vec![], markers: vec![], dark_marks: vec![], label: None, look, label_glass, picture: None, width: 0, height: 0, depth, size, magnified, reserved: 0, drawn: (0, 0), mouse: None,
            hovered: None, pressed: None, press: (Instant::now(), (0., 0.)), menu: None, fish: Fish::at(0.), hidden: Fish::at(settings::on("dock.hide") as u8 as f64), inside: false, takes: None, waiting: false, dirty: false,
        })
    }

    /// The length of the edge that the Dock has, and where that begins: at a side it is below the menu bar.
    fn along(&self) -> (f64, f64) {
        match &self.room {
            None => (self.width as f64, 0.),
            Some(r) => (r.size.1 as f64, (self.height - r.size.1) as f64),
        }
    }
    pub fn ready(&self) -> bool {
        self.dirty && !self.waiting && self.width > 0 && self.height > 0 && self.room.as_ref().is_none_or(|r| r.size.1 > 0)
    }

    /// For a Dock at the bottom: `turned` puts it at its side.
    fn layout(&self) -> layout::Dock {
        let units: Vec<f64> = self.tiles.iter().map(|t| match t {
            Tile::Separator => SEPARATOR,
            Tile::Window(m) => m.width(),
            Tile::Gap(_, w) => *w,
            Tile::Passing(_, w, _) | Tile::Space(w) => share(*w),
            _ => 1.,
        }).collect();
        let mut l = layout::layout(&units, self.size, self.along().0, self.depth, self.magnified, self.mouse, self.fish.value());
        // autoHideOffset
        let down = self.hidden.value() * (self.depth - l.bar.y);
        l.bar.y += down;
        l.tiles.iter_mut().chain(&mut l.contents).for_each(|t| t.y += down);
        l
    }
    fn turned(&self, r: Rect) -> Rect {
        if self.side == Side::Bottom { r } else { self.side.turn(r, self.depth).moved(0., self.along().1) }
    }
    fn flat(&self, (x, y): (f64, f64)) -> (f64, f64) {
        self.side.flat((x, y - self.along().1), self.depth)
    }
    /// Where the surface is on its monitor.
    fn corner(&self, (w, h): (f64, f64)) -> (f64, f64) {
        match self.side {
            Side::Bottom => (0., h - self.height as f64),
            Side::Left => (0., 0.),
            Side::Right => (w - self.width as f64, 0.),
        }
    }

    fn app(&self, tile: usize) -> Option<&App> {
        self.tiles.get(tile).and_then(|t| if let Tile::App(a) | Tile::Passing(a, ..) = t { Some(a) } else { None })
    }

    pub fn over_trash(&self, at: (f64, f64)) -> bool {
        self.tile_at(at).is_some_and(|i| matches!(self.tiles[i], Tile::Trash))
    }
    pub fn tile_at(&self, at: (f64, f64)) -> Option<usize> {
        let (x, y) = self.flat(at);
        let hit = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y;
        self.layout().tiles.iter().position(hit).filter(|&i| match &self.tiles[i] {
            Tile::Separator | Tile::Gap(..) | Tile::Passing(..) | Tile::Space(_) => false,
            Tile::Window(m) => !m.closing,
            _ => true,
        })
    }

    fn magnify(&mut self, on: bool, ms: Option<f64>) {
        let distance = layout::largest_cell(0., self.magnified) - self.layout().cell;
        if distance > 0. {
            let to = if on { 1. } else { 0. };
            self.fish.go(to, ms.unwrap_or_else(|| layout::fish_milliseconds(distance * (to - self.fish.value()))));
        }
    }

    pub fn point(&mut self, at: Option<(f64, f64)>) {
        self.inside = at.is_some();
        if self.menu.is_some() {
            return;
        }
        if at.is_none() && settings::on("dock.hide") {
            self.hide(true);
        }
        if let Some(at) = at {
            self.mouse = Some(self.flat(at).0);
        }
        self.magnify(at.is_some(), None);
        self.hovered = at.and_then(|at| self.tile_at(at));
        self.label = match (self.hovered, self.label.take()) {
            (Some(tile), _) => Some(Label { tile, leaving: None }),
            (None, Some(l)) => Some(Label { leaving: l.leaving.or_else(|| Some(Instant::now())), ..l }),
            _ => None,
        };
        self.dirty = true;
    }

    fn hide(&mut self, on: bool) {
        // startAutoHide: the rest of the way. startAutoShow (0x1000c1c1f): from what is to be seen to a tile's size
        let all = self.layout().bar.h;
        let seen = all * (1. - self.hidden.value());
        let distance = if on { seen } else { self.size - seen };
        self.hidden.go(on as u8 as f64, layout::hide_milliseconds(distance));
        self.dirty = true;
    }
}

impl State {
    /// Whether an app has a window or an icon in the tray.
    pub fn running(&self, id: &str) -> bool {
        self.windows.iter().any(|w| w.app == id) || self.trays.iter().any(|t| t.app == id)
    }

    /// Opens and closes Docks until they are where the settings want them.
    pub fn place_docks(&mut self) {
        if !self.docks.on {
            return;
        }
        let names: Vec<(String, WlOutput)> = self.outputs.outputs().filter_map(|o| Some((self.outputs.info(&o)?.name?, o))).collect();
        let wanted = settings::text("dock.monitors");
        let mut on: Vec<&(String, WlOutput)> = names.iter().filter(|(n, _)| wanted == "all" || wanted.split([' ', ',']).any(|w| w == n)).collect();
        if on.is_empty() {
            // None of them is connected, or nothing was said: it stays where it is, or goes to the monitor with the mouse.
            let here = self.docks.all.first().map(|d| d.name.clone()).filter(|n| wanted.is_empty() && names.iter().any(|(m, _)| m == n));
            let here = here.unwrap_or_else(|| hypr::monitor(None).name);
            on.extend(names.iter().find(|(n, _)| *n == here).or(names.first()));
        }
        let side = Side::named(&settings::text("dock.position"));
        self.docks.all.retain(|d| d.side == side && on.iter().any(|(n, o)| *n == d.name && *o == d.output));
        for (name, output) in on {
            if self.docks.all.iter().any(|d| d.name == *name) {
                continue;
            }
            match Dock::new(&self.gfx, output.clone(), name.clone(), side) {
                Ok(d) => self.docks.all.push(d),
                Err(e) => eprintln!("liquidnix-shell: no Dock on {name}: {e}"),
            }
        }
        let (size, magnified) = sizes();
        for d in &mut self.docks.all {
            (d.size, d.magnified) = (size, magnified);
            d.deepen();
            d.hide(settings::on("dock.hide") && !d.inside);
        }
        self.arrange();
    }

    /// Which tiles there are: the chosen apps, the divider, then other running apps.
    pub fn arrange(&mut self) {
        if !self.docks.on {
            return;
        }
        self.docks.gaps.retain(|g| g.move_.to > 0. || g.move_.moving());
        // An icon in the hand isn't in the Dock.
        let hand = self.docks.drag.as_ref().filter(|d| !matches!(d.end, Some((_, End::Gone(_))))).map(|d| d.app.id.clone());
        let kept: Vec<App> = self.docks.pins.iter().map(|id| apps::find(&self.apps, id)).collect();
        let mut now: Vec<String> = vec![];
        for id in self.windows.iter().map(|w| &w.app).filter(|a| !a.is_empty()).chain(self.trays.iter().map(|t| &t.app)) {
            if !now.contains(id) && !kept.iter().any(|a| a.id == *id) {
                now.push(id.clone());
            }
        }
        let early = !self.docks.settled;
        self.docks.running.retain(|r| !kept.iter().any(|a| a.id == r.id) && (r.size.to > 0. || r.size.moving()));
        for r in &mut self.docks.running {
            let here = now.contains(&r.id);
            r.go(here as u8 as f64, if here { 350. } else { 500. });
        }
        let known = self.docks.running.len();
        for id in now {
            if !self.docks.running.iter().any(|r| r.id == id) {
                let shown = self.docks.all.iter().any(|d| d.tiles.iter().any(|t| matches!(t, Tile::App(a) if a.id == id))) || hand.as_ref() == Some(&id);
                self.docks.running.push(Runner::new(id, early || shown));
            }
        }
        for a in &kept {
            let runs = self.running(&a.id);
            match self.docks.dots.iter_mut().find(|d| d.0 == a.id) {
                Some(d) => if runs { d.1 = Fish::at(1.) } else { d.1.go(0., 500.) },
                None if runs => self.docks.dots.push((a.id.clone(), Fish::at(1.))),
                None => {}
            }
        }
        let others: Vec<String> = self.docks.running.iter().filter(|r| r.size.to > 0.).map(|r| r.id.clone()).collect();
        self.docks.dots.retain(|d| (d.1.to > 0. || d.1.moving()) && (others.contains(&d.0) || kept.iter().any(|a| a.id == d.0)));
        for id in others {
            if !self.docks.dots.iter().any(|d| d.0 == id) {
                self.docks.dots.push((id, Fish::at(1.)));
            }
        }
        for l in self.docks.launches.iter_mut().filter(|l| l.end.is_none()) {
            if self.windows.iter().any(|w| w.app == l.id) {
                l.end = Some((l.start.elapsed().as_secs_f64() * 1000. / layout::HOP_MS).ceil() * layout::HOP_MS);
            }
        }
        self.docks.asking.retain(|a| !self.windows.iter().any(|w| w.app == a.id && w.active)); // looked at
        self.docks.minimized.retain(|m| !m.closing || m.moving());
        let running: Vec<Tile> = self.docks.running.iter().map(|r| {
            let app = apps::find(&self.apps, &r.id);
            if r.size.moving() || r.size.to == 0. { Tile::Passing(app, r.size.value(), r.alpha.value()) } else { Tile::App(app) }
        }).collect();
        let others = !running.is_empty() || self.docks.gaps.iter().any(|g| matches!(g.place, Place::Running(_)));
        let divider = self.docks.divider.get_or_insert_with(|| Fish::at(others as u8 as f64));
        if others {
            *divider = Fish::at(1.); // addRecentSeparatorAtIndexIfNecessary:, 0x1000bfb3e: there at once, while the tiles make room
        } else {
            divider.go(0., MOVE * 1000.); // removed after the last icon; the others then move together
        }
        let divider = divider.value();
        let row = |apps: Vec<Tile>, place: fn(usize) -> Place| {
            let gap = |i: usize| self.docks.gaps.iter().find(|g| g.place == place(i)).map(|g| Tile::Gap(g.place, share(g.move_.value())));
            let apps: Vec<Tile> = apps.into_iter().filter(|t| !matches!(t, Tile::App(a) | Tile::Passing(a, ..) if Some(&a.id) == hand.as_ref())).collect();
            let last = gap(apps.len());
            let mut tiles: Vec<Tile> = apps.into_iter().enumerate().flat_map(|(i, a)| gap(i).into_iter().chain([a])).collect();
            tiles.extend(last);
            tiles
        };
        let names: Vec<String> = self.docks.all.iter().map(|d| d.name.clone()).collect();
        let mut all = vec![];
        for (i, name) in names.iter().enumerate() {
            let mut tiles = row(kept.iter().cloned().map(Tile::App).collect(), Place::Kept);
            let others = row(running.clone(), Place::Running);
            if !tiles.is_empty() && divider > 0. {
                tiles.push(if divider < 1. { Tile::Space(SEPARATOR * divider) } else { Tile::Separator });
            }
            tiles.extend(others);
            tiles.push(Tile::Separator);
            let mine = |m: &&Minimized| m.monitor == *name || i == 0 && !names.contains(&m.monitor);
            tiles.extend(self.docks.minimized.iter().filter(mine).cloned().map(Tile::Window));
            tiles.push(Tile::Trash);
            all.push(tiles);
        }
        self.icons.load(all.iter().flatten().filter_map(|t| match t {
            Tile::App(a) | Tile::Passing(a, ..) => Some(a.icon.as_str()),
            Tile::Window(m) => Some(m.app.icon.as_str()),
            _ => None,
        }).chain(TRASH));
        for r in &mut self.docks.running[known..] {
            (r.size.start, r.alpha.start) = (Instant::now(), Instant::now()); // reading a new icon takes a while, which the animation shouldn't lose
        }
        for (dock, tiles) in self.docks.all.iter_mut().zip(all) {
            if tiles.len() != dock.tiles.len() {
                dock.label = None;
            }
            dock.tiles = tiles;
            dock.dirty = true;
        }
    }

    /// Compares the Dock's minimised windows with the plugin's.
    pub fn minimized(&mut self) {
        if !self.docks.on {
            return;
        }
        let now = hypr::minimized();
        let known = &mut self.docks.minimized;
        for m in known.iter_mut().filter(|m| !m.closing && !now.iter().any(|(id, ..)| *id == m.id)) {
            // If it was still opening, it closes from there.
            let left = (TILE_SECONDS - m.since.elapsed().as_secs_f64()).max(0.);
            (m.closing, m.since) = (true, Instant::now().checked_sub(Duration::from_secs_f64(left)).unwrap_or_else(Instant::now));
        }
        let new: Vec<_> = now.into_iter().filter(|(id, ..)| !known.iter().any(|m| m.id == *id)).collect();
        let clients = if new.is_empty() { vec![] } else { hypr::clients() };
        for (id, address, monitor, size) in new {
            let c = clients.iter().find(|c| c.address == address);
            let app = apps::find(&self.apps, c.map_or("", |c| &c.class));
            known.push(Minimized { id, address, monitor, title: c.map(|c| c.title.clone()).unwrap_or_default(), app, since: Instant::now(), closing: false, size });
        }
        self.arrange();
    }

    /// A window that Hyprland calls urgent, or an app that says so: its icon bounces until the app is looked at.
    pub fn wants_attention(&mut self, id: String) {
        if !self.docks.on || id.is_empty() || self.docks.asking.iter().any(|a| a.id == id) || self.windows.iter().any(|w| w.app == id && w.active) {
            return;
        }
        self.docks.asking.push(Asking { id, since: Instant::now() });
        self.docks.dirty();
        // While it rests nothing is drawn, so somebody has to begin again
        let _ = self.events.insert_source(Timer::from_duration(Duration::from_secs(60)), |_, _, state| {
            state.docks.dirty();
            match state.docks.asking.iter().filter_map(Asking::rest).min_by(f64::total_cmp) {
                Some(t) => TimeoutAction::ToDuration(Duration::from_secs_f64(t + 0.01)),
                None if state.docks.asking.is_empty() => TimeoutAction::Drop,
                None => TimeoutAction::ToDuration(Duration::from_secs(4)),
            }
        });
    }

    pub fn watch_look(&mut self) {
        for d in &mut self.docks.all {
            let look = hypr::monitor(Some(&d.name)).look;
            if d.look != look {
                d.look = look;
                d.dirty = true;
                d.deepen();
            }
        }
    }

    pub fn watch_trash(&mut self) {
        let full = trash::full();
        if std::mem::replace(&mut self.docks.trash_full, full) != full {
            self.docks.dirty();
        }
    }

    pub fn draw_docks(&mut self) -> Result<(), Box<dyn Error>> {
        if !self.docks.all.iter().any(|d| d.ready()) {
            return Ok(());
        }
        // Tiles that have closed go, and gaps have their width of now.
        if !self.docks.gaps.is_empty() || self.docks.all.iter().any(|d| d.tiles.iter().any(|t| matches!(t, Tile::Passing(..) | Tile::Space(_)))) || self.docks.minimized.iter().any(|m| m.closing && !m.moving()) {
            self.arrange();
        }
        self.docks.launches.retain(|l| l.start.elapsed().as_secs_f64() * 1000. < l.end.unwrap_or(20. * layout::HOP_MS));
        for i in 0..self.docks.all.len() {
            if self.docks.all[i].ready() {
                self.draw_dock(i)?;
            }
        }
        Ok(())
    }

    fn draw_dock(&mut self, i: usize) -> Result<(), Box<dyn Error>> {
        let dock = self.docks.all[i].layout();
        let hops: Vec<f64> = (0..self.docks.all[i].tiles.len()).map(|t| self.docks.all[i].app(t).map(|a| a.id.clone()).map_or(0., |id| self.docks.hop(&id, dock.cell))).collect();
        let dots: Vec<f64> = self.docks.all[i].tiles.iter().map(|t| match t {
            _ if !settings::on("dock.dots") => 0.,
            Tile::App(a) => self.docks.dots.iter().find(|d| d.0 == a.id).map_or(0., |d| d.1.value()),
            Tile::Passing(a, _, alpha) if self.running(&a.id) => *alpha,
            _ => 0.,
        }).collect();
        let (drag, trash_full, plain) = (&self.docks.drag, self.docks.trash_full, self.docks.plain || self.docks.all[i].look.plain);
        let hand = drag.as_ref().filter(|d| !d.shown && d.dock == self.docks.all[i].name).map(|d| (d.app.icon.clone(), d.from));
        let busy = !self.docks.launches.is_empty() || self.docks.asking.iter().any(|a| a.rest().is_none()) || self.docks.gaps.iter().any(|g| g.move_.moving()) || self.docks.dots.iter().any(|d| d.1.moving())
            || self.docks.all[i].tiles.iter().any(|t| matches!(t, Tile::Passing(..) | Tile::Space(_)));
        let d = &mut self.docks.all[i];
        let gfx = &mut self.gfx;
        let look = Look { dark: d.look.dark || plain, plain, ..d.look }; // the solid bar is dark
        d.dirty = false;
        let surface = d.layer.wl_surface().clone();
        let bar = d.turned(dock.bar);
        if std::env::var_os("LIQUIDNIX_TEST_DOCK").is_some() { // for test/dock.sh icons
            static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
            let (size, alpha) = d.tiles.iter().find_map(|t| if let Tile::Passing(_, s, a) = t { Some((*s, *a)) } else { None }).unwrap_or((-1., -1.));
            eprintln!("dock {:.1} {size:.4} {alpha:.4} {} {:.4}", START.elapsed().as_secs_f64() * 1000., dock.bar.w, d.hidden.value());
        }
        let contents: Vec<Rect> = dock.contents.iter().map(|r| d.turned(*r)).collect();
        let picture = match d.picture.take() {
            Some(p) if (p.width(), p.height(), p.device_scale().0) == (d.pixels(d.width as f64), d.pixels(d.height as f64), look.scale) => p,
            _ => draw::canvas(d.width as f64, d.height as f64, look.scale)?,
        };
        {
            let c = Context::new(&picture)?;
            c.set_operator(cairo::Operator::Clear);
            c.paint()?;
            c.set_operator(cairo::Operator::Over);
            if plain {
                let radius = if dock.cell > 127. { 48. } else if dock.cell > 63. { 28. } else if dock.cell > 47. { 22. } else if dock.cell > 31. { 15. } else { 12. };
                draw::fill(&c, bar, radius, (0.1, 0.1, 0.1, 0.7));
            }
            for (t, (tile, r)) in d.tiles.iter().zip(&contents).enumerate() {
                let dark = d.menu == Some(t) || d.pressed == Some(t) && d.hovered == Some(t);
                let icon = |name: &str, r: Rect| if dark { draw::darkened(&c, self.icons.get(name), r) } else { draw::image(&c, self.icons.get(name), r, 1.) };
                match tile {
                    Tile::App(app) => {
                        let r = d.turned(dock.contents[t].moved(0., -hops[t]));
                        icon(&app.icon, r);
                        if let Some(label) = self.badges.get(&app.id) {
                            badges::draw(&c, r, label);
                        }
                    }
                    Tile::Passing(app, size, alpha) => {
                        // As large as the tile's room, about the middle of its full height
                        let full = &dock.tiles[t];
                        let side = dock.contents[t].h * size;
                        let r = d.turned(rect(full.x + full.w / 2. - side / 2., dock.contents[t].y + (dock.contents[t].h - side) / 2. - hops[t], side, side));
                        draw::image(&c, self.icons.get(&app.icon), r, *alpha);
                    }
                    Tile::Trash if d.takes == Some(true) => draw::darkened(&c, self.icons.get(TRASH[trash_full as usize]), *r),
                    Tile::Trash => icon(TRASH[trash_full as usize], *r),
                    Tile::Gap(place, _) => {
                        if let Some((name, _)) = hand.as_ref().filter(|h| h.1 == *place) {
                            draw::image(&c, self.icons.get(name), *r, 1.);
                        }
                    }
                    // The plugin draws the window itself, below this picture. The badge is in the lower right corner.
                    Tile::Window(m) if r.w > 1. && r.h > 1. => {
                        if plain {
                            // A hole in the solid bar, where the plugin's picture is (thumbnail() in plugin/Animations.cpp)
                            let (full, across) = if d.side == Side::Bottom { (r.h, r.w) } else { (r.w, r.h) };
                            let (scale, open) = (full * 120. / 128. / m.size.0.max(m.size.1).max(1.), across / full);
                            let (w, h) = if d.side == Side::Bottom { (m.size.0 * scale * open, m.size.1 * scale) } else { (m.size.0 * scale, m.size.1 * scale * open) };
                            c.set_operator(cairo::Operator::Clear);
                            c.rectangle(r.x + (r.w - w) / 2., r.y + (r.h - h) / 2., w, h);
                            c.fill()?;
                            c.set_operator(cairo::Operator::Over);
                        }
                        let part = |share: f64| (r.w * share / 128., r.h * share / 128.);
                        let ((x, _), (_, y), (w, h)) = (part(78.), part(78.), part(48.));
                        draw::image(&c, self.icons.get(&m.app.icon), rect(r.x + x, r.y + y, w, h), 1.);
                    }
                    _ => {}
                }
            }
            if d.label.as_ref().is_some_and(|l| l.alpha() <= 0.) {
                d.label = None;
            }
            if let Some(l) = d.label.as_ref().filter(|_| d.pressed.is_none() && d.menu.is_none() && drag.is_none() && d.hidden.value() == 0.)
                && let (Some(tile), Some(r)) = (d.tiles.get(l.tile), dock.tiles.get(l.tile))
            {
                let name = match tile {
                    Tile::App(a) | Tile::Passing(a, ..) => &a.name,
                    Tile::Window(m) if m.title.trim().is_empty() => &m.app.name,
                    Tile::Window(m) => &m.title,
                    _ => "Trash",
                };
                // Above the bar, or 5 above the tile when magnification can lift it over the bar (DOCKLabelLayer::update, 0x100032640).
                let label = if d.side == Side::Bottom {
                    let bottom = (r.y + 0.5).floor() - if d.magnified > 0. { 5. } else { dock.distance_top + 9. };
                    NameTag::new(&c, name, (((r.x + 0.5).floor() + (r.x + r.w + 0.5).floor()) / 2., bottom.round()), d.width as f64)
                } else {
                    // Beside the bar in any case, and 5 more without magnification (0x100032b1e; the same place in the VM)
                    let t = d.turned(*r);
                    let gap = dock.distance_top + if d.magnified > 0. { 4. } else { 9. };
                    let end = if d.side == Side::Left { (t.x + t.w + 0.5).floor() + gap } else { (t.x + 0.5).floor() - gap };
                    NameTag::beside(&c, name, d.side, (end, t.y + t.h / 2.))
                };
                label.draw(&c, look, l.alpha())?;
                d.label_glass.place(gfx, label.frame, label.mark(), Recipe::Label)?;
                d.label_glass.fade(l.alpha());
            } else {
                d.label_glass.hide();
            }
        }
        picture.flush();

        let (w, h) = (picture.width(), picture.height()); // pixels from here on, and rectangles in points
        let stride = w * 4;
        d.view.set_destination(d.width, d.height);
        let (buffer, canvas) = gfx.pool.create_buffer(w, h, stride, wl_shm::Format::Argb8888)?;
        picture.with_data(|p| canvas[..p.len()].copy_from_slice(p))?;
        d.picture = Some(picture);
        // On the dark Dock macOS adds the divider and the dots to what is behind them (CAPlusL). Colour without alpha does exactly that.
        // On the light one it subtracts them (CAPlusD), which only the plugin can do.
        let mut marks: Vec<(Rect, f64)> = vec![];
        let mut add = |x: i32, y: i32, level: u8| {
            if look.dark && (0..w).contains(&x) && (0..h).contains(&y) {
                let at = (y * stride + x * 4) as usize;
                canvas[at..at + 3].iter_mut().for_each(|v| *v = v.saturating_add(level));
            }
        };
        for (t, (tile, r)) in d.tiles.iter().zip(&dock.contents).enumerate() {
            match tile {
                Tile::Separator => {
                    let line = d.turned(rect((r.x + 0.5).floor(), r.y.round(), 1., r.h));
                    let (x, y, right, low) = (d.pixels(line.x), d.pixels(line.y), d.pixels(line.x + line.w), d.pixels(line.y + line.h));
                    for (x, y) in (y..low).flat_map(|y| (x..right).map(move |x| (x, y))) {
                        add(x, y, 65);
                    }
                    marks.push((line, 1.));
                }
                Tile::App(_) | Tile::Passing(..) if dots[t] > 0. => {
                    let x = (r.x + r.w / 2. - dock.dot as f64 / 2. + 0.5).floor();
                    let dot = d.turned(rect(x, (dock.bar.y + dock.bar.h).round() - 8., dock.dot as f64, dock.dot as f64));
                    marks.push((dot, dots[t]));
                    // With one pixel a point the corners are as captured, with more it is a circle, as in the plugin.
                    let (x, y, side) = (d.pixels(dot.x), d.pixels(dot.y), d.pixels(dot.x + dot.w) - d.pixels(dot.x));
                    for (dx, dy) in (0..side).flat_map(|dy| (0..side).map(move |dx| (dx, dy))) {
                        let edge = |v: i32| v == 0 || v == side - 1;
                        let half = side as f64 / 2.;
                        let level = match (edge(dx), edge(dy)) {
                            _ if look.scale != 1. => 124. * (0.5 + half - (dx as f64 + 0.5 - half).hypot(dy as f64 + 0.5 - half)).clamp(0., 1.),
                            (true, true) => 52.,
                            (false, false) => 124.,
                            _ => 116.,
                        };
                        add(x + dx, y + dy, (level * dots[t]).round() as u8);
                    }
                }
                _ => {}
            }
        }
        buffer.attach_to(&surface)?;

        // Only what changed: from the first to the last thing in this picture or the last one.
        let label_room = d.pixels(320.);
        let along = if d.side == Side::Bottom { (d.pixels(bar.x), d.pixels(bar.x + bar.w), w) } else { (d.pixels(bar.y), d.pixels(bar.y + bar.h), h) };
        let now = (along.0 - label_room, along.1 + label_room);
        let (from, to) = (now.0.min(d.drawn.0).max(0), now.1.max(d.drawn.1).min(along.2));
        if d.side == Side::Bottom { surface.damage_buffer(from, 0, to - from, h) } else { surface.damage_buffer(0, from, w, to - from) }
        d.drawn = now;

        let input = Region::new(&gfx.compositor)?;
        let takes = |r: Rect| {
            let r = d.turned(r);
            input.add(r.x as i32, r.y as i32, r.w.ceil() as i32, r.h.ceil() as i32);
        };
        if d.hidden.to > 0. {
            takes(rect(0., d.depth - 1., d.along().0, 1.)); // the edge of the screen brings it back
        } else if d.pressed.is_some() {
            input.add(0, 0, d.width, d.height);
        } else {
            takes(rect(dock.bar.x, dock.bar.y, dock.bar.w, d.depth - dock.bar.y));
            dock.tiles.iter().for_each(|t| takes(*t));
        }
        surface.set_input_region(Some(input.wl_region()));
        if d.hidden.value() < 1. {
            d.glass.place(gfx, bar, 0., Recipe::Dock)?; // in the same commit as the picture
        } else {
            d.glass.hide();
        }
        let windows: Vec<_> = d.tiles.iter().zip(&contents).filter_map(|(t, r)| if let Tile::Window(m) = t { Some((m.id, *r)) } else { None }).collect();
        while d.markers.len() < windows.len() {
            d.markers.push(Marker::new(gfx, &surface)?);
        }
        d.markers[windows.len()..].iter().for_each(Marker::hide);
        for (marker, (id, r)) in d.markers.iter().zip(windows) {
            marker.place(gfx, r, id as f64 / 4., Recipe::Tile)?;
        }

        if look.dark {
            marks.clear();
        }
        while d.dark_marks.len() < marks.len() {
            d.dark_marks.push(Marker::new(gfx, &surface)?);
        }
        d.dark_marks[marks.len()..].iter().for_each(Marker::hide);
        for (marker, (r, alpha)) in d.dark_marks.iter().zip(marks) {
            marker.place(gfx, r, 0., Recipe::Subtract)?;
            marker.fade(alpha);
        }

        let reserved = if settings::on("dock.hide") { 0 } else { dock.reserved };
        if d.reserved != reserved {
            d.reserved = reserved;
            match &d.room {
                None => d.layer.set_exclusive_zone(reserved),
                Some(r) => {
                    r.layer.set_exclusive_zone(reserved);
                    r.layer.commit();
                }
            }
        }
        if busy || d.fish.moving() || d.hidden.moving() || d.label.as_ref().is_some_and(|l| l.leaving.is_some()) || d.minimized_moves() {
            d.dirty = true;
            surface.frame(&gfx.qh, surface.clone());
            d.waiting = true;
        }
        surface.commit();
        Ok(())
    }

    /// A Dock's surface or its room got its size.
    pub fn dock_configured(&mut self, layer: &LayerSurface, (w, h): (i32, i32)) {
        for d in &mut self.docks.all {
            if d.layer.wl_surface() == layer.wl_surface() {
                (d.width, d.height) = (w, h);
                (d.waiting, d.dirty) = (false, true);
            }
            if let Some(r) = d.room.as_mut().filter(|r| r.layer.wl_surface() == layer.wl_surface()) {
                r.size = (w, h);
                if let Ok((buffer, pixel)) = self.gfx.pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888) {
                    pixel.fill(0);
                    let _ = buffer.attach_to(r.layer.wl_surface());
                    r.view.set_destination(w.max(1), h.max(1));
                    r.layer.commit();
                }
                d.dirty = true;
            }
        }
    }

    /// Its monitor is gone, or the compositor doesn't want it.
    pub fn dock_closed(&mut self, layer: &LayerSurface) {
        let surface = layer.wl_surface();
        self.docks.all.retain(|d| d.layer.wl_surface() != surface && d.room.as_ref().is_none_or(|r| r.layer.wl_surface() != surface));
    }

    // -- The mouse --

    pub fn dock_enters(&mut self, i: usize, at: (f64, f64)) {
        let free = !self.windows.iter().any(|w| w.active);
        let d = &mut self.docks.all[i];
        // Hyprland leaves the mouse with the Dock while a button is down, but only if something has the focus: on an empty desktop a drag would end as soon
        // as it leaves the Dock. So the Dock takes the focus if nothing else has it.
        if free {
            d.layer.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
            d.layer.commit();
        }
        if d.hidden.to > 0. {
            d.inside = true;
            // autohide-delay
            let name = d.name.clone();
            let _ = self.events.insert_source(Timer::from_duration(Duration::from_millis(150)), move |_, _, state| {
                if let Some(d) = state.docks.all.iter_mut().find(|d| d.name == name && d.inside && d.hidden.to > 0.) {
                    d.hide(false);
                }
                TimeoutAction::Drop
            });
            return;
        }
        d.point(Some(at));
    }

    pub fn dock_moves(&mut self, i: usize, at: (f64, f64)) {
        if self.docks.drag.as_ref().is_some_and(|d| d.end.is_none()) {
            return self.drag_to(i, at);
        }
        let d = &mut self.docks.all[i];
        if d.hidden.to > 0. {
            return;
        }
        let far = (at.0 - d.press.1.0).abs() > SLOP || (at.1 - d.press.1.1).abs() > SLOP;
        if let Some(tile) = d.pressed.filter(|_| far && self.docks.drag.is_none()) {
            if d.app(tile).is_some() {
                return self.start_drag(i, tile, at);
            }
        }
        d.point(Some(at));
    }

    pub fn dock_leaves(&mut self, i: usize) {
        if self.docks.drag.as_ref().is_some_and(|d| d.end.is_none()) {
            self.drop_icon();
        }
        let d = &mut self.docks.all[i];
        d.pressed = None;
        d.point(None);
        d.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        d.layer.commit();
    }

    pub fn dock_presses(&mut self, i: usize, at: (f64, f64)) {
        let d = &mut self.docks.all[i];
        d.pressed = d.tile_at(at);
        d.press = (Instant::now(), at);
        d.dirty = true;
        let (Some(tile), since, name) = (d.pressed, d.press.0, d.name.clone()) else { return };
        let _ = self.events.insert_source(Timer::from_duration(HOLD), move |_, _, state| {
            let still = |d: &&Dock| d.name == name && d.pressed == Some(tile) && d.press.0 == since;
            if state.docks.drag.is_none() && let Some(i) = state.docks.all.iter().position(|d| still(&d)) {
                let at = state.docks.all[i].press.1;
                state.open_tile_menu(i, tile, since, at);
            }
            TimeoutAction::Drop
        });
    }

    pub fn dock_releases(&mut self, i: usize, at: (f64, f64)) {
        if self.docks.drag.as_ref().is_some_and(|d| d.end.is_none()) {
            return self.drop_icon();
        }
        let d = &mut self.docks.all[i];
        d.dirty = true;
        if let Some(tile) = d.pressed.take() && d.tile_at(at) == Some(tile) {
            self.click_tile(i, tile);
        }
    }

    /// Size of the monitor a Dock is on.
    fn screen(&self, i: usize) -> (f64, f64) {
        self.outputs.info(&self.docks.all[i].output).and_then(|o| o.logical_size).map_or((0., 0.), |(w, h)| (w as f64, h as f64))
    }

    fn start_drag(&mut self, i: usize, tile: usize, at: (f64, f64)) {
        let screen = self.screen(i);
        let d = &mut self.docks.all[i];
        let (Some(app), corner) = (d.app(tile).cloned(), d.corner(screen)) else { return };
        let l = d.layout();
        let r = d.turned(l.contents[tile]);
        let before = d.tiles[..tile].iter().filter(|t| matches!(t, Tile::App(_))).count();
        let kept = self.docks.pins.iter().position(|p| apps::find(&self.apps, p).id == app.id);
        let from = kept.map_or(Place::Running(before - self.docks.pins.len().min(before)), Place::Kept);
        d.pressed = None;
        d.label = None;
        let grab = (d.press.1.0 - r.x, d.press.1.1 - r.y);
        let along = d.flat(at).0;
        let name = d.name.clone();
        let look = d.look;
        let layers = self.outputs.outputs().filter_map(|o| {
            let (x, y) = self.outputs.info(&o)?.logical_position?;
            Some((Overlay::new(&self.gfx, Some(&o), "drag", look, false).ok()?, (x as f64, y as f64)))
        }).collect();
        let place = Some(from);
        self.docks.gaps = vec![Gap { place: from, move_: Fish::at(1.) }]; // at once a place for it
        self.docks.drag = Some(Drag { dock: name, app, from, grab, size: r.w, at: (corner.0 + at.0, corner.1 + at.1), along, place, away: None, binned: false, remove: Fish::at(0.), end: None, layers, shown: false });
        self.arrange();
        self.drag_to(i, at);
    }

    fn drag_to(&mut self, i: usize, at: (f64, f64)) {
        let corner = self.docks.all[i].corner(self.screen(i));
        let d = &mut self.docks.all[i];
        let l = d.layout();
        let (x, y) = d.flat(at);
        let hit = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y;
        let inside = y >= l.bar.y && x >= l.bar.x && x < l.bar.x + l.bar.w || l.tiles.iter().any(hit);
        // Only among the apps that stay: those are the first ones.
        let first = d.tiles.iter().take_while(|t| matches!(t, Tile::App(_) | Tile::Gap(Place::Kept(_), _)));
        let count = first.count().min(self.docks.pins.len() + 1);
        let (kept, end) = (l.tiles.iter().zip(&d.tiles).take(count).filter(|(_, t)| matches!(t, Tile::App(_))).map(|(r, _)| *r).collect::<Vec<_>>(), l.tiles.get(count).map_or(f64::MAX, |r| r.x));
        let Some(drag) = &mut self.docks.drag else { return };
        let open = match drag.place { Some(Place::Kept(n)) => Some(n), _ => None };
        let place = if !inside {
            None
        } else if x < end || kept.is_empty() {
            match layout::insertion(&kept, x, drag.along, open).map(Place::Kept) {
                None => drag.place,
                p => p,
            }
        } else if matches!(drag.from, Place::Running(_)) {
            Some(drag.from)
        } else {
            drag.place.filter(|p| matches!(p, Place::Kept(_)))
        };
        drag.binned = matches!(drag.from, Place::Kept(_)) && d.tiles.iter().zip(&l.tiles).any(|(t, r)| matches!(t, Tile::Trash) && hit(r));
        drag.along = x;
        drag.at = (corner.0 + at.0, corner.1 + at.1);
        drag.place = place;
        // More than the bar's thickness beyond it. An app that only runs can't be removed.
        let away = l.bar.y - y > l.bar.h && matches!(drag.from, Place::Kept(_));
        if away && drag.away.is_none() {
            drag.away = Some(Instant::now());
            let _ = self.events.insert_source(Timer::from_duration(AWAY), |_, _, state| {
                if let Some(d) = &mut state.docks.drag && d.end.is_none() && d.removes() {
                    d.remove.go(1., LABEL);
                    d.layers.iter_mut().for_each(|l| l.0.dirty = true);
                }
                TimeoutAction::Drop
            });
        } else if !away {
            drag.away = None;
            drag.remove.go(0., LABEL);
        }
        drag.layers.iter_mut().for_each(|l| l.0.dirty = true);
        d.mouse = Some(x);
        d.inside = true;
        d.magnify(inside, Some(MOVE * 1000.));
        self.docks.room(place);
        self.docks.dirty();
    }

    fn drop_icon(&mut self) {
        let Some(drag) = &mut self.docks.drag else { return };
        let here = drag.picture();
        let id = drag.app.id.clone();
        let keep = |pins: &mut Vec<String>, apps: &[App]| pins.retain(|p| apps::find(apps, p).id != id);
        if drag.removes() || drag.binned {
            drag.end = Some((Instant::now(), End::Gone(here)));
            apps::play("poof item off dock.aif");
            keep(&mut self.docks.pins, &self.apps);
            apps::save_pins(&self.docks.pins);
            self.docks.room(None);
        } else {
            let place = drag.place.unwrap_or(drag.from);
            drag.place = Some(place);
            drag.end = Some((Instant::now(), End::Home(here)));
            if let Place::Kept(n) = place {
                keep(&mut self.docks.pins, &self.apps);
                self.docks.pins.insert(n.min(self.docks.pins.len()), id);
                apps::save_pins(&self.docks.pins);
            }
            self.docks.room(Some(place));
        }
        if let Some(d) = &mut self.docks.drag {
            d.remove.go(0., LABEL);
            d.layers.iter_mut().for_each(|l| l.0.leave(&self.gfx));
        }
        self.arrange();
        // The pointer may be anywhere now. If it is on the Dock, that hears of it at once.
        self.docks.all.iter_mut().for_each(|d| d.point(None));
    }

    /// The icon in the hand, over everything on every monitor.
    pub fn draw_drag(&mut self) -> Result<(), Box<dyn Error>> {
        let Some(drag) = &self.docks.drag else { return Ok(()) };
        if drag.ending() >= 1. {
            let home = matches!(drag.end, Some((_, End::Home(_))));
            self.docks.drag = None;
            if home {
                self.docks.gaps.clear();
            }
            self.arrange();
            return Ok(());
        }
        if !drag.layers.iter().any(|l| l.0.ready()) {
            return Ok(());
        }
        // Its place in the Dock, which may still move.
        let Some(i) = self.docks.all.iter().position(|d| d.name == drag.dock) else {
            self.docks.drag = None;
            return Ok(());
        };
        let screen = self.screen(i);
        let (d, corner) = (&self.docks.all[i], self.docks.all[i].corner(screen));
        let l = d.layout();
        // It may not be fully open yet, but it is as high as it will be.
        let goal = d.tiles.iter().zip(&l.contents).find(|(t, _)| matches!(t, Tile::Gap(p, _) if Some(*p) == drag.place)).map(|(_, r)| d.turned(rect(r.x + r.w / 2. - r.h / 2., r.y, r.h, r.h)).moved(corner.0, corner.1));
        let origin = self.outputs.info(&d.output).and_then(|o| o.logical_position).map_or((0., 0.), |(x, y)| (x as f64, y as f64));
        let Some(drag) = &mut self.docks.drag else { return Ok(()) };
        let t = drag.ending();
        let (mut picture, mut alpha) = (drag.picture(), 1.);
        match (&drag.end, goal) {
            (Some((_, End::Home(from))), Some(to)) => {
                let mix = |a: f64, b: f64| a + (b - a) * layout::ease(t);
                picture = rect(mix(from.x, to.x), mix(from.y, to.y), mix(from.w, to.w), mix(from.h, to.h));
            }
            (Some((_, End::Gone(_))), _) => alpha = 1. - layout::bezier((0.22363, 0.002, 0.5534, 0.9529), t),
            _ => {}
        }
        let label = drag.remove.by(layout::ease_in_out) * alpha;
        let more = drag.end.is_some() || drag.remove.moving();
        let mut shown = false;
        for (overlay, at) in &mut drag.layers {
            if !overlay.ready() {
                continue;
            }
            let here = picture.moved(origin.0 - at.0, origin.1 - at.1);
            let area = here.grown(60.);
            if area.x > overlay.size.0 || area.y > overlay.size.1 || area.x + area.w < 0. || area.y + area.h < 0. {
                overlay.show(&mut self.gfx, None, more)?;
                continue;
            }
            let (mut scene, c) = Scene::new(overlay.look, area)?;
            draw::image(&c, self.icons.get(&drag.app.icon), here, alpha);
            if label > 0. {
                let tag = NameTag::new(&c, "Remove", (here.x + here.w / 2., (here.y - 2.).round()), f64::MAX);
                tag.draw(&c, overlay.look, label)?;
                scene.glass_at(&c, tag.frame, tag.mark(), Recipe::Label, label);
            }
            overlay.show(&mut self.gfx, Some(scene), more)?;
            shown = true;
        }
        if shown && !std::mem::replace(&mut drag.shown, true) {
            self.docks.dirty();
        }
        Ok(())
    }

    fn click_tile(&mut self, i: usize, tile: usize) {
        match self.docks.all[i].tiles.get(tile) {
            Some(Tile::App(app)) => {
                let app = app.clone();
                self.open_app(&app);
            }
            Some(Tile::Window(m)) => hypr::restore_address(&m.address),
            Some(Tile::Trash) => apps::spawn(&trash::open(&self.apps, &self.folders)),
            _ => {}
        }
    }

    /// Focuses the app's last used window, shows it if it was hidden, or starts the app.
    pub fn open_app(&mut self, app: &App) {
        if app.id == apps::BROWSER {
            return apps::launch(app); // no window to wait for: it does not hop
        }
        if self.unhide(app) {
            return;
        }
        // Only when nothing else of the app is on the screen, as on macOS.
        let clients: Vec<_> = hypr::clients().into_iter().filter(|c| apps::find(&self.apps, &c.class).id == app.id).collect();
        if let Some(c) = clients.first().filter(|_| clients.iter().all(|c| c.minimized)) {
            return hypr::restore(c);
        }
        let window = self.windows.iter().filter(|w| w.app == app.id).max_by_key(|w| w.last_active);
        match (window, &self.seat) {
            (Some(w), Some(seat)) => {
                // All its windows come forward, and that one before them. Hyprland lists them from the back to the front
                clients.iter().filter(|c| !c.minimized && !c.hidden).for_each(|c| hypr::raise(Some(c)));
                if w.active {
                    hypr::raise(None);
                }
                w.handle.unset_minimized();
                w.handle.activate(seat);
            }
            _ => {
                apps::launch(app);
                apps::count_launch(&app.id);
                // One that runs already only opens a window, which doesn't hop.
                if settings::on("dock.bounce") && !self.running(&app.id) && !self.docks.launches.iter().any(|l| l.id == app.id) {
                    self.docks.launches.push(Launch { id: app.id.clone(), start: Instant::now(), end: None });
                    self.docks.dirty();
                }
            }
        }
    }

    pub fn app_menu(&self, app: &App) -> Vec<Item> {
        let id = &app.id;
        let windows: Vec<_> = self.windows.iter().filter(|w| w.app == *id).collect();
        let mut items: Vec<Item> = vec![];
        let part = |items: &mut Vec<Item>, new: Vec<Item>| {
            if !items.is_empty() && !new.is_empty() {
                items.push(Item::line());
            }
            items.extend(new);
        };
        let title = |t: &str| if t.trim().is_empty() { app.name.clone() } else { t.to_string() };
        part(&mut items, windows.iter().take(15).map(|w| Item::new(title(&w.title), Action::Window(w.handle.clone())).checked(w.active).icon(crate::menu::WINDOW)).collect());
        let exec = app.exec.clone().unwrap_or_default();
        let file = |p: &std::path::PathBuf| {
            let name = p.file_name().unwrap_or_default().to_string_lossy().to_string();
            Item::new(name, Action::Shell(format!("exec {exec} {}", apps::shell_quote(&p.to_string_lossy()))))
        };
        part(&mut items, apps::recent_files(app, 10).iter().map(file).collect());
        part(&mut items, app.actions.iter().take(10).map(|(name, exec)| Item::new(name, Action::Shell(format!("exec {exec}")))).collect());
        if app.exec.is_some() {
            let kept = self.docks.pins.iter().any(|a| apps::find(&self.apps, a).id == *id);
            let mut options = vec![Item::new("Keep in Dock", Action::Keep(id.clone())).checked(kept)];
            if app.file.is_file() {
                options.push(Item::new("Open at Login", Action::AtLogin(id.clone())).checked(apps::at_login(app)));
                options.push(Item::new(format!("Show in {}", self.file_manager), Action::Reveal(id.clone())));
            }
            part(&mut items, vec![Item::sub("Options", options)]);
        }
        part(&mut items, if windows.is_empty() && !self.running(id) {
            vec![Item::new("Open", Action::Open(id.clone()))]
        } else if windows.is_empty() {
            vec![Item::new("Open", Action::Open(id.clone())), Item::new("Quit", Action::Quit(id.clone()))]
        } else {
            vec![
                Item::new("Show All Windows", Action::ShowAll(id.clone())),
                Item::new("Hide", Action::Hide(id.clone())),
                Item::new("Quit", Action::Quit(id.clone())),
            ]
        });
        items
    }

    /// The button that opens it is down since `held`, there on the Dock's surface.
    pub fn open_tile_menu(&mut self, i: usize, tile: usize, held: Instant, at: (f64, f64)) {
        let screen = self.screen(i);
        let trash_full = self.docks.trash_full;
        let d = &mut self.docks.all[i];
        let app = d.app(tile).cloned();
        let dock = d.layout();
        let (Some(r), corner) = (dock.tiles.get(tile), d.corner(screen)) else { return };
        // Tile::showMenu (0x10005c38d) keeps distanceTop + 7 free above the tile, and the menu's window has 14 more for the arrow. At the sides it is 2 more
        // (measured in the VM).
        let away = d.depth - (r.y + 0.5).floor() + dock.distance_top + 7. + 14. + if d.side == Side::Bottom { 0. } else { 2. };
        let anchor = MenuAnchor::Dock(d.side, r.x + r.w / 2. + d.along().1, away);
        d.menu = Some(tile);
        d.pressed = None;
        d.label = None;
        d.dirty = true;
        let name = d.name.clone();
        let items = match (app, &d.tiles[tile]) {
            (Some(app), _) => self.app_menu(&app),
            (_, Tile::Window(m)) => vec![Item::new("Open", Action::Restore(m.address.clone())), Item::new("Close", Action::CloseWindow(m.address.clone()))],
            _ => {
                // The Finder's words
                let ask = Question::new(TRASH[1], "Are you sure you want to permanently erase the items in the Trash?", "You can’t undo this action.", "Empty Trash", Action::EmptyTrash);
                let empty = if trash_full { Item::new("Empty Trash", Action::Ask(Box::new(ask))) } else { Item::off("Empty Trash") };
                vec![Item::new("Open", Action::Shell(trash::open(&self.apps, &self.folders))), empty]
            }
        };
        let mut menu = Menu::new(items, anchor);
        menu.held = Some((held, (corner.0 + at.0, corner.1 + at.1 - screen.1)));
        self.open_popup(crate::Popup::Menu(menu), Some(name));
    }

    /// From a place on that Dock's surface to one on its monitor.
    pub fn on_screen(&self, i: usize, at: (f64, f64)) -> (f64, f64) {
        let c = self.docks.all[i].corner(self.screen(i));
        (c.0 + at.0, c.1 + at.1)
    }

    /// Brings an app's windows back from the workspace of hidden windows.
    pub fn unhide(&mut self, app: &App) -> bool {
        let hidden: Vec<_> = hypr::clients().into_iter().filter(|c| c.hidden && apps::find(&self.apps, &c.class).id == app.id).collect();
        hidden.iter().for_each(hypr::unhide);
        hidden.first().into_iter().for_each(hypr::focus);
        !hidden.is_empty()
    }
}

impl Dock {
    fn minimized_moves(&self) -> bool {
        self.tiles.iter().any(|t| matches!(t, Tile::Window(m) if m.closing || m.moving()))
    }
}

const TRASH: [&str; 2] = ["user-trash", "user-trash-full"];

/// A tile's name in its glass, with the numbers of `ECCartoucheGlassLayerController` (0x1002ac4ce): a body of 26 with corners of 13, space
/// of 13 beside the text, and 8 below for the point, a square of 16 turned by 45 degrees that starts 4 inside the body.
struct NameTag {
    text: Text,
    frame: Rect,
    point: f64,
}

impl NameTag {
    const RADIUS: f64 = 13.;
    const BODY: f64 = 26.;
    const ROOM: f64 = 8.;

    /// `at`: middle and bottom of the frame.
    fn new(c: &Context, name: &str, at: (f64, f64), width: f64) -> Self {
        let text = Text::new(c, name, 14., "", Some(600.), 1);
        let w = text.w.ceil() + 2. * Self::RADIUS;
        let x = (at.0 - w / 2.).floor().min(width - 2. - w).max(0.);
        // A field of 15 around the point stays off the round ends. The square starts at its left edge.
        let point = (at.0 - 7.5).round().clamp(x + Self::RADIUS, (x + w - Self::RADIUS - 15.).max(x + Self::RADIUS)) + 8.;
        Self { text, frame: rect(x, at.1 - Self::BODY - Self::ROOM, w, Self::BODY + Self::ROOM), point }
    }

    /// Beside a Dock at a side: a pill without a point. `at`: its end next to the Dock, and the middle of the tile.
    fn beside(c: &Context, name: &str, side: Side, at: (f64, f64)) -> Self {
        let text = Text::new(c, name, 14., "", Some(600.), 1);
        let w = text.w.ceil() + 2. * Self::RADIUS;
        Self { text, frame: rect(if side == Side::Left { at.0 } else { at.0 - w }, (at.1 - Self::BODY / 2.).floor(), w, Self::BODY), point: 0. }
    }

    /// The number for the plugin: where the point is, 0 without one.
    fn mark(&self) -> f64 {
        if self.point > 0. { self.point - self.frame.x } else { 0. }
    }

    fn draw(&self, c: &Context, look: Look, alpha: f64) -> Result<(), cairo::Error> {
        let f = self.frame;
        c.push_group();
        if look.plain {
            let v = if look.dark { 0.2 } else { 0.93 };
            draw::fill(c, rect(f.x, f.y, f.w, Self::BODY), Self::RADIUS, (v, v, v, 1.));
            if self.point > 0. {
                c.save()?;
                c.translate(self.point, f.y + Self::BODY - 4.);
                c.rotate(std::f64::consts::FRAC_PI_4);
                draw::fill(c, rect(-8., -8., 16., 16.), 2.5, (v, v, v, 1.));
                c.restore()?;
            }
        }
        // Capitals, 10 high, are in the middle of the body.
        self.text.show(c, f.x + Self::RADIUS, f.y + 18., if look.dark { (1., 1., 1., 0.95) } else { (0., 0., 0., 0.85) });
        c.pop_group_to_source()?;
        c.paint_with_alpha(alpha)
    }
}
