//! Transparent layer surfaces over a whole monitor. A picture and its glass are subsurfaces, so that they move together and only
//! the part with something in it costs memory. ../plugin draws the glass.
use crate::{State, draw::{Look, Rect, fill, rect}};
use cairo::{Context, ImageSurface};
use smithay_client_toolkit::{
    compositor::{CompositorState, Region},
    shell::{WaylandSurface, wlr_layer::{Anchor, KeyboardInteractivity, Layer, LayerShell, LayerSurface}},
    shm::{Shm, slot::SlotPool},
    subcompositor::SubcompositorState,
};
use std::error::Error;
use wayland_client::{QueueHandle, protocol::{wl_output::WlOutput, wl_shm, wl_subsurface::WlSubsurface, wl_surface::WlSurface}};
use wayland_protocols::wp::idle_inhibit::zv1::client::zwp_idle_inhibit_manager_v1::ZwpIdleInhibitManagerV1;
use wayland_protocols::wp::viewporter::client::{wp_viewport::WpViewport, wp_viewporter::WpViewporter};

/// The numbers are the plugin's (plugin/main.cpp).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Recipe {
    Dock,
    Regular,
    ControlCenter,
    /// The dark area behind all modules of Control Center.
    Shade,
    /// Below the menu before it, part of the same glass.
    Arrow,
    /// No glass: a minimised window's place in the Dock. The plugin draws its picture there. The radius is its number / 4.
    Tile,
    /// A label of the Dock with room for its point below. The radius is the point's middle.
    Label,
    /// The Dock's dots and divider in the light appearance: macOS takes light away there, which a client's picture can't.
    Subtract,
    /// Regular glass in a window of its own, whose shadow the window server draws.
    Menu,
    /// The same for Spotlight, whose window has no corner radius: its light edge line is stronger.
    Field,
    /// The Dock's glass with this radius: the app switcher.
    Bezel,
    /// The selection in it, a light that is added to the glass or taken away.
    Chosen,
    /// A notification and its buttons.
    Notice,
    /// No glass: the fields before it are one, and melt into each other. The radius is the distance from which they do.
    Melt,
    /// The chosen row of the menu before it.
    Row,
    /// The same while the pointer is in its submenu.
    RowOpen,
    /// No glass: the pill behind an open title of the menu bar, below the bar's text.
    Title,
    /// The knob of a slider or switch while it is held. The only glass above the client's picture.
    Knob,
}

pub struct Gfx {
    pub qh: QueueHandle<State>,
    pub compositor: CompositorState,
    pub subcompositor: SubcompositorState,
    pub viewporter: WpViewporter,
    /// Keeps the displays on.
    pub idle: Option<ZwpIdleInhibitManagerV1>,
    pub shell: LayerShell,
    pub shm: Shm,
    pub pool: SlotPool,
}

/// The invisible surface the plugin looks for. See addLayerGlass in plugin/main.cpp.
pub struct Marker {
    subsurface: WlSubsurface,
    pub surface: WlSurface,
    viewport: WpViewport,
}

impl Marker {
    pub fn new(gfx: &Gfx, parent: &WlSurface) -> Result<Self, Box<dyn Error>> {
        let (subsurface, surface) = gfx.subcompositor.create_subsurface(parent.clone(), &gfx.qh);
        subsurface.place_below(parent);
        surface.set_input_region(Some(Region::new(&gfx.compositor)?.wl_region()));
        let viewport = gfx.viewporter.get_viewport(&surface, &gfx.qh, ());
        Ok(Self { subsurface, surface, viewport })
    }
    pub fn place(&self, gfx: &mut Gfx, r: Rect, radius: f64, recipe: Recipe) -> Result<(), Box<dyn Error>> {
        let (w, h) = (if recipe == Recipe::Knob { radius as i32 } else { 1 + (radius * 4.).round() as i32 }, 1 + recipe as i32);
        let r = if recipe == Recipe::Knob { rect(r.x.floor(), r.y.floor(), r.w.floor(), r.h.floor()) } else { r };
        let (buffer, pixels) = gfx.pool.create_buffer(w, h, w * 4, wl_shm::Format::Argb8888)?;
        pixels.fill(0);
        buffer.attach_to(&self.surface)?;
        self.viewport.set_destination((r.w.round() as i32).max(1), (r.h.round() as i32).max(1));
        self.subsurface.set_position(r.x.round() as i32, r.y.round() as i32);
        self.surface.damage_buffer(0, 0, w, h);
        self.surface.commit();
        Ok(())
    }
    /// How much of its glass shows, 0 to 1: the plugin reads it from the width of the part of the buffer that is shown.
    pub fn fade(&self, alpha: f64) {
        self.viewport.set_source(0., 0., alpha.clamp(1. / 256., 1.), 1.);
        self.surface.commit();
    }
    pub fn hide(&self) {
        self.surface.attach(None, 0, 0);
        self.surface.commit();
    }
}

impl Drop for Marker {
    fn drop(&mut self) {
        self.viewport.destroy();
        self.subsurface.destroy();
        self.surface.destroy();
    }
}

/// What an overlay shows. Coordinates count from the top left of the monitor.
pub struct Scene {
    look: Look,
    glass: Vec<(Rect, f64, Recipe, f64)>,
    area: Rect,
    picture: ImageSurface,
    /// Where the mouse works, for overlays that let clicks through elsewhere.
    pub input: Vec<Rect>,
    /// Of everything, while it fades out.
    pub alpha: f64,
}

impl Scene {
    pub fn new(look: Look, area: Rect) -> Result<(Self, Context), cairo::Error> {
        // Lower buffers than 32 are markers. Larger than asked for, so that its edges are on pixels.
        let grid = crate::draw::grid(look.scale);
        let (x, y) = ((area.x.floor() / grid).floor() * grid, (area.y.floor() / grid).floor() * grid);
        let end = |from: f64, to: f64, least: f64| ((to - from).max(least) / grid).ceil() * grid;
        let area = rect(x, y, end(x, area.x.floor() + area.w.ceil(), 1.), end(y, area.y.floor() + area.h.ceil(), 32.));
        let picture = crate::draw::canvas(area.w, area.h, look.scale)?;
        let c = Context::new(&picture)?;
        c.translate(-area.x, -area.y);
        Ok((Self { look, glass: vec![], area, picture, input: vec![], alpha: 1. }, c))
    }
    pub fn glass(&mut self, c: &Context, r: Rect, radius: f64, recipe: Recipe) {
        self.glass_at(c, r, radius, recipe, 1.);
    }
    pub fn glass_at(&mut self, c: &Context, r: Rect, radius: f64, recipe: Recipe, alpha: f64) {
        if self.look.plain && recipe == Recipe::Chosen {
            fill(c, r, radius, self.look.ink_track());
        } else if self.look.plain && recipe == Recipe::Title {
            fill(c, r, radius, (1., 1., 1., 0.149));
        } else if self.look.plain && recipe == Recipe::Row {
            crate::draw::selection(c, self.look, r, radius);
        } else if self.look.plain && recipe == Recipe::RowOpen {
            fill(c, r, radius, self.look.quaternary());
        } else if self.look.plain && !matches!(recipe, Recipe::Shade | Recipe::Arrow | Recipe::Melt) {
            let v = if self.look.dark || recipe == Recipe::ControlCenter { 0.2 } else { 0.93 };
            fill(c, r, radius, (v, v, v, 0.96 * alpha));
        }
        self.glass.push((r, radius, recipe, alpha));
    }
    /// A held knob, above everything that is drawn.
    pub fn knob(&mut self, r: Rect, alpha: f64) {
        if !self.look.plain && alpha > 0. {
            let (r, more) = crate::draw::on_pixels(r, self.look.scale);
            self.glass.push((r, more as f64, Recipe::Knob, alpha));
        }
    }
    /// Blurs what was drawn. Takes the context, because its surface is changed.
    pub fn soften(&mut self, c: Context, sigma: f64) -> Result<(), cairo::Error> {
        drop(c);
        crate::draw::soften(&mut self.picture, sigma)
    }
}

pub struct Overlay {
    pub layer: LayerSurface,
    pub look: Look,
    pub size: (f64, f64),
    root: WpViewport,
    picture: (WlSubsurface, WlSurface),
    view: WpViewport,
    markers: Vec<Marker>,
    catches: bool,
    pub waiting: bool,
    pub dirty: bool,
    /// How dark all of it is, 0 to 1 (idle.rs).
    pub veil: f64,
}

impl Overlay {
    /// `catches`: takes every click, and all keys once `take_keys` is called. Otherwise only the scene's input rectangles.
    pub fn new(gfx: &Gfx, output: Option<&WlOutput>, name: &str, look: Look, catches: bool) -> Result<Self, Box<dyn Error>> {
        let surface = gfx.compositor.create_surface(&gfx.qh);
        let layer = gfx.shell.create_layer_surface(&gfx.qh, surface, Layer::Overlay, Some(format!("liquidnix-{name}")), output);
        layer.set_anchor(Anchor::all());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        let nothing = Region::new(&gfx.compositor)?;
        if !catches {
            layer.set_input_region(Some(nothing.wl_region()));
        }
        let root = gfx.viewporter.get_viewport(layer.wl_surface(), &gfx.qh, ());
        let picture = gfx.subcompositor.create_subsurface(layer.wl_surface().clone(), &gfx.qh);
        picture.1.set_input_region(Some(nothing.wl_region()));
        let view = gfx.viewporter.get_viewport(&picture.1, &gfx.qh, ());
        layer.commit();
        Ok(Self { layer, look, size: (0., 0.), root, picture, view, markers: vec![], catches, waiting: false, dirty: true, veil: 0. })
    }

    /// Hyprland lets go of every mouse button when a layer with the keyboard appears, so this waits while a button is held.
    pub fn take_keys(&self) {
        self.layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
        self.layer.commit();
    }

    pub fn ready(&self) -> bool {
        self.dirty && !self.waiting && self.size.0 > 0.
    }

    /// Lets mouse and keyboard through from now on, for something that is fading out.
    pub fn leave(&mut self, gfx: &Gfx) {
        self.catches = false;
        self.dirty = true;
        self.layer.set_keyboard_interactivity(KeyboardInteractivity::None);
        if let Ok(nothing) = Region::new(&gfx.compositor) {
            self.layer.set_input_region(Some(nothing.wl_region()));
        }
        self.layer.commit();
    }

    pub fn owns(&self, surface: &WlSurface) -> bool {
        self.layer.wl_surface() == surface
    }

    /// `more`: draw again at the next frame.
    pub fn show(&mut self, gfx: &mut Gfx, scene: Option<Scene>, more: bool) -> Result<(), Box<dyn Error>> {
        let surface = self.layer.wl_surface().clone();
        let (buffer, pixel) = gfx.pool.create_buffer(1, 1, 4, wl_shm::Format::Argb8888)?;
        pixel[..4].copy_from_slice(&[0, 0, 0, (self.veil * 255.).round() as u8]);
        buffer.attach_to(&surface)?;
        surface.damage_buffer(0, 0, 1, 1);
        self.root.set_destination(self.size.0 as i32, self.size.1 as i32);
        let used = scene.as_ref().map_or(0, |s| s.glass.len());
        while self.markers.len() < used {
            self.markers.push(Marker::new(gfx, &surface)?);
        }
        self.markers[used..].iter().for_each(Marker::hide);
        let (subsurface, picture) = &self.picture;
        if let Some(scene) = scene {
            for (m, (r, radius, recipe, alpha)) in self.markers.iter().zip(&scene.glass) {
                m.place(gfx, *r, *radius, *recipe)?;
                m.fade(scene.alpha * alpha);
            }
            scene.picture.flush();
            let (w, h) = (scene.picture.width(), scene.picture.height());
            let (buffer, canvas) = gfx.pool.create_buffer(w, h, scene.picture.stride(), wl_shm::Format::Argb8888)?;
            scene.picture.with_data(|d| canvas[..d.len()].copy_from_slice(d))?;
            if scene.alpha < 1. {
                // In whole numbers, which the compiler does many at a time: a large panel at 2 pixels a point has 10 million of them.
                let part = (scene.alpha * 65536.).round() as u32;
                canvas.iter_mut().for_each(|v| *v = ((*v as u32 * part + 32768) >> 16) as u8);
            }
            buffer.attach_to(picture)?;
            // Hyprland squeezes what goes beyond the edge of the layer into it, so nothing may
            let (sx, sy) = (w as f64 / scene.area.w, h as f64 / scene.area.h);
            let inside = |from: f64, long: f64, end: f64| if end > from && from + long > end { (end - from).floor() } else { long };
            let (seen_w, seen_h) = (inside(scene.area.x, scene.area.w, self.size.0), inside(scene.area.y, scene.area.h, self.size.1));
            self.view.set_source(0., 0., (seen_w * sx).min(w as f64), (seen_h * sy).min(h as f64));
            self.view.set_destination(seen_w as i32, seen_h as i32);
            picture.damage_buffer(0, 0, w, h);
            subsurface.set_position(scene.area.x as i32, scene.area.y as i32);
            if !self.catches {
                let region = Region::new(&gfx.compositor)?;
                scene.input.iter().for_each(|r| region.add(r.x as i32, r.y as i32, r.w as i32, r.h as i32));
                surface.set_input_region(Some(region.wl_region()));
            }
        } else {
            picture.attach(None, 0, 0);
            if !self.catches {
                surface.set_input_region(Some(Region::new(&gfx.compositor)?.wl_region()));
            }
        }
        picture.commit();
        self.dirty = more;
        if more {
            surface.frame(&gfx.qh, surface.clone());
            self.waiting = true;
        }
        surface.commit();
        Ok(())
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        self.markers.clear();
        self.root.destroy();
        self.view.destroy();
        self.picture.0.destroy();
        self.picture.1.destroy();
    }
}
