//! Spotlight search and the app switcher.
use crate::{Action, apps::{App, Icons, data_home, shell_quote, suggested}, draw::{self, Look, Rect, rect}, keys::Key, menu::Outcome, motion::Spring, settings, overlay::{Recipe, Scene}, symbols::{Symbol, symbol}};
use std::{fs, path::{Path, PathBuf}, sync::{Arc, Mutex}, time::Instant};

// Every number of Spotlight is from the code of Spotlight.app and SearchUI (macOS 26.7.4).
const WIDTH: f64 = 640.;
const FIELD: f64 = 62.;
/// The window's top is that of a box as high as the browser of apps, 520, and the empty window, 56, in the middle of the screen.
const HIGHEST: f64 = 576.;
const RESULTS: f64 = 410.;
const ROW: f64 = 57.;
const ABOVE: f64 = 10.;
const BELOW: f64 = 12.;
const BUTTON: f64 = 60.;
const BETWEEN: f64 = 10.;
/// The view of all apps, `ResultPlatterBehavior.gridBrowse`: its own width, and the height below the field with filters, line and grid.
const WIDE: f64 = 844.;
const GRID: f64 = 520.;
/// `QueryFilterBar`: 24 high, with 10 above and below, and a line of 1.
const FILTERS: f64 = 10. + 24. + 10. + 1.;
const COLUMNS: usize = 7;
const CELL: (f64, f64) = (108., 92.);
const CELLS: (f64, f64) = (116., 100.); // from one to the next
const HEADING: f64 = 12. + 16. + 6.;
const NARROW: f64 = WIDTH - 4. * (BUTTON + BETWEEN);

/// The four buttons beside the empty field.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Mode {
    Apps,
    Files,
    Actions,
    Clipboard,
}
const MODES: [(Mode, Symbol, &str); 4] = [
    (Mode::Apps, Symbol::BrowseApps, "Applications"),
    (Mode::Files, Symbol::BrowseFiles, "Files"),
    (Mode::Actions, Symbol::BrowseActions, "Actions"),
    (Mode::Clipboard, Symbol::BrowseClipboard, "Clipboard"),
];

#[derive(Clone)]
enum Picture {
    Icon(String),
    Symbol(Symbol),
}

#[derive(Clone)]
struct Found {
    name: String,
    detail: String,
    picture: Picture,
    action: Action,
}

struct Button {
    /// 0 inside the field, 1 in its place beside it.
    place: Spring,
    scale: Spring,
}

/// Apps under one heading, `from` to `to` in the list of what was found.
struct Section {
    title: &'static str,
    from: usize,
    to: usize,
    /// "Show More" or "Show Less".
    more: Option<&'static str>,
}

pub struct Spotlight {
    /// Only while all apps are shown.
    sections: Vec<Section>,
    filters: Vec<&'static str>,
    filter: Option<&'static str>,
    filters_scroll: f64,
    pressed: Option<&'static str>,
    all_suggestions: bool,
    wide: Spring,
    /// What the grid shows, and a picture of it for while the panel moves.
    still: Option<(String, cairo::ImageSurface)>,
    query: String,
    mode: Option<Mode>,
    found: Vec<Found>,
    chosen: usize,
    scroll: f64,
    files: Arc<Mutex<Vec<PathBuf>>>,
    mouse: Option<(f64, f64)>,
    open: bool,
    drawn: Option<Instant>,
    alpha: Spring,
    scale: (Spring, Spring),
    blur: Spring,
    width: Spring,
    results: Spring,
    melt: Spring,
    buttons: [Button; 4],
    symbols: Spring,
    /// The symbols come this much later than the buttons.
    wait: f64,
}

impl Spotlight {
    pub fn new() -> Self {
        let files = Arc::new(Mutex::new(vec![]));
        let to = files.clone();
        std::thread::spawn(move || {
            let all = walk(Path::new(&std::env::var("HOME").unwrap_or_default()));
            if let Ok(mut to) = to.lock() {
                *to = all;
            }
        });
        let mut s = Self {
            sections: vec![], filters: vec![], filter: None, filters_scroll: 0., pressed: None, all_suggestions: false, wide: Spring::new(WIDTH), still: None,
            query: String::new(), mode: None, found: vec![], chosen: 0, scroll: 0., files, mouse: None, open: false, drawn: None,
            alpha: Spring::new(0.), scale: (Spring::new(1.12), Spring::new(0.95)), blur: Spring::new(0.), width: Spring::new(WIDTH), results: Spring::new(0.),
            melt: Spring::new(0.), buttons: std::array::from_fn(|_| Button { place: Spring::new(0.), scale: Spring::new(0.1) }), symbols: Spring::new(0.), wait: 0.,
        };
        s.alpha.response(1., 0.28, 0.59);
        s.scale.0.response(1., 0.28, 0.68);
        s.scale.1.response(1., 0.28, 0.68);
        s
    }

    /// The Dock's Apps: the window is there with its results at once.
    pub fn apps(apps: &[App]) -> Self {
        let mut s = Self::new();
        s.choose_mode(0, apps);
        s.results = Spring::new(s.results.target);
        s.wide = Spring::new(s.wide.target);
        s.scale.1 = Spring::new(1.12);
        s.scale.1.response(1., 0.28, 0.68);
        s
    }
    pub fn browses_apps(&self) -> bool {
        self.mode == Some(Mode::Apps)
    }

    /// From now on it only disappears.
    pub fn leave(&mut self) {
        let high = if self.results.target > 0. { 1.12 } else { 0.95 };
        self.alpha.response(0., 0.28, 0.59);
        self.scale.0.response(1.12, 0.45, 0.95);
        self.scale.1.response(high, 0.45, 0.95);
        self.blur.response(25., 0.51, 0.95);
    }
    pub fn gone(&self) -> bool {
        self.alpha.target == 0. && self.alpha.settled()
    }

    fn browse(&mut self, open: bool) {
        if self.open == open {
            return;
        }
        self.open = open;
        if open {
            self.melt = Spring::new(100.);
            self.melt.response(0., 0.71, 0.99);
            self.width.response(NARROW, 0.39, 0.61);
            for (i, b) in self.buttons.iter_mut().enumerate() {
                let (place, scale) = ([(0.35, 0.43), (0.45, 0.39), (0.55, 0.35), (0.6, 0.31)][i], [(0.41, 0.394), (0.55, 0.35), (0.65, 0.32), (0.71, 0.274)][i]);
                b.place.response(1., place.0, 1. - place.1);
                b.scale.response(1., scale.0, 1. - scale.1);
            }
            self.symbols.response(1., 0.49, 0.85);
            self.wait = 0.17;
        } else {
            self.melt = Spring::new(0.);
            self.melt.response(100., 0.41, 0.88);
            self.width.response(WIDTH, 0.41, 0.88);
            for b in &mut self.buttons {
                b.place.response(0., 0.41, 0.88);
                b.scale.response(0.1, 0.41, 0.88);
            }
            self.symbols.response(0., 0.2, 0.95);
            self.wait = 0.;
        }
    }

    fn step(&mut self) -> bool {
        let now = Instant::now();
        let dt = self.drawn.replace(now).map_or(0., |t| (now - t).as_secs_f64());
        let waited = (dt - self.wait).max(0.);
        self.wait = (self.wait - dt).max(0.);
        self.symbols.step(waited);
        let Self { alpha, scale, blur, width, wide, results, melt, buttons, .. } = self;
        let mut all: Vec<&mut Spring> = vec![alpha, &mut scale.0, &mut scale.1, blur, width, wide, results, melt];
        all.extend(buttons.iter_mut().flat_map(|b| [&mut b.place, &mut b.scale]));
        all.iter_mut().for_each(|s| s.step(dt));
        all.push(&mut self.symbols);
        let moving = all.iter().any(|s| !s.settled());
        all.iter_mut().for_each(|s| s.rest());
        if !moving {
            self.drawn = None; // the next movement starts with its own frame
        }
        moving
    }

    fn search(&mut self, apps: &[App]) {
        self.found.clear();
        self.sections.clear();
        (self.chosen, self.scroll) = (0, 0.);
        let typed = self.query.trim().to_string();
        let q = typed.to_lowercase();
        let hit = |name: &str| if q.is_empty() { Some(0) } else { score(&name.to_lowercase(), &q) };
        match self.mode {
            None if q.is_empty() => {}
            None => {
                if let Some(v) = calculate(&q).filter(|_| q.contains(|c| "+-*/^%(".contains(c))) {
                    let v = format!("{}", (v * 1e9).round() / 1e9);
                    self.found.push(Found { name: v.clone(), detail: "Calculator".into(), picture: Picture::Symbol(Symbol::Search), action: Action::Shell(format!("printf %s {} | wl-copy", shell_quote(&v))) });
                }
                self.found.extend(ranked(apps.iter().filter(|a| !a.hidden && a.exec.is_some()), |a| &a.name, hit).into_iter().map(app));
                let actions = if settings::on("spotlight.actions") { actions() } else { vec![] };
                self.found.extend(ranked(actions.iter(), |a| &a.name, hit).into_iter().cloned());
                if settings::on("spotlight.files") && let Ok(files) = self.files.lock() {
                    self.found.extend(ranked(files.iter(), |f| name(f), hit).into_iter().take(20).map(|f| file(f)));
                }
                let web = format!("xdg-open {}", shell_quote(&format!("https://duckduckgo.com/?q={}", escape(&typed))));
                if settings::on("spotlight.web") {
                    self.found.push(Found { name: typed, detail: "Search the Web".into(), picture: Picture::Symbol(Symbol::Search), action: Action::Shell(web) });
                }
            }
            Some(Mode::Apps) => {
                // suggestionsAndAlphabeticSections: "Suggestions" with one row and "Show More", then every app without a heading.
                let shown = |a: &&App| !a.hidden && a.exec.is_some() && self.filter.is_none_or(|f| f == a.category);
                let mut all = ranked(apps.iter().filter(shown), |a| &a.name, hit);
                if q.is_empty() {
                    all.sort_by_key(|a| a.name.to_lowercase());
                    let likely = if self.filter.is_none() { suggested(apps, 2 * COLUMNS) } else { vec![] };
                    let some = if self.all_suggestions { likely.len() } else { likely.len().min(COLUMNS) };
                    if some > 0 {
                        self.found.extend(likely[..some].iter().map(|a| app(a)));
                        let more = (likely.len() > COLUMNS).then_some(if self.all_suggestions { "Show Less" } else { "Show More" });
                        self.sections.push(Section { title: "Suggestions", from: 0, to: some, more });
                    }
                }
                let from = self.found.len();
                self.found.extend(all.into_iter().map(app));
                if self.found.len() > from {
                    self.sections.push(Section { title: "", from, to: self.found.len(), more: None });
                }
            }
            Some(Mode::Files) if q.is_empty() => self.found.extend(recent().iter().map(|f| file(f))),
            Some(Mode::Files) => {
                if let Ok(files) = self.files.lock() {
                    self.found.extend(ranked(files.iter(), |f| name(f), hit).into_iter().take(100).map(|f| file(f)));
                }
            }
            Some(Mode::Actions) => self.found.extend(actions().into_iter().filter(|a| hit(&a.name).is_some())),
            Some(Mode::Clipboard) if !settings::on("spotlight.clipboard") => {}
            Some(Mode::Clipboard) => self.found.extend(clipboard().into_iter().filter(|f| q.is_empty() || f.name.to_lowercase().contains(&q))),
        }
    }

    fn update(&mut self, apps: &[App]) -> Outcome {
        self.search(apps);
        let list = self.mode.is_some() || !self.query.is_empty();
        if list {
            self.browse(false);
        }
        let grid = self.browses_apps();
        self.results.response(if grid { 1. + GRID } else if list { 1. + RESULTS } else { 0. }, 0.3, 0.8);
        self.wide.response(if grid { WIDE } else { WIDTH }, 0.3, 0.8);
        Outcome::Redraw
    }

    /// Command-1 to Command-4 on the Mac, Meta here.
    pub fn choose_mode(&mut self, i: usize, apps: &[App]) -> Outcome {
        let Some((mode, ..)) = MODES.get(i) else { return Outcome::Nothing };
        self.mode = Some(*mode);
        self.query.clear();
        (self.filter, self.filters_scroll, self.all_suggestions) = (None, 0., false);
        let mut names: Vec<&'static str> = apps.iter().filter(|a| !a.hidden && a.exec.is_some()).map(|a| a.category).filter(|c| !c.is_empty()).collect();
        names.sort_by_key(|n| (*n == "Other", *n));
        names.dedup();
        self.filters = names;
        self.update(apps)
    }

    /// The panel as it is once nothing moves any more, without the buttons.
    fn place(&self, size: (f64, f64)) -> Rect {
        let (wide, h) = (self.wide.target, FIELD + self.results.target);
        let w = (self.width.target + wide - WIDTH).min(size.0);
        rect(((size.0 - wide) / 2.).round().max(0.), ((size.1 - HIGHEST) / 2.).round().max(0.), w, h)
    }
    /// What scrolls.
    fn list(&self, r: Rect) -> Rect {
        let above = FIELD + 1. + if self.browses_apps() { FILTERS } else { 0. };
        rect(r.x, r.y + above, r.w, (r.h - above).max(0.))
    }
    /// Every heading and every app of the grid, from its upper left corner, and its height.
    fn grid(&self) -> (Vec<(f64, &Section)>, Vec<Rect>, f64) {
        let (mut headings, mut cells, mut y) = (vec![], vec![], 0.);
        for (i, s) in self.sections.iter().enumerate() {
            // Between two sections there are 2; without a heading above it, the first row has 10.
            y += if i > 0 { 2. } else if s.title.is_empty() { 10. } else { 0. };
            if !s.title.is_empty() {
                headings.push((y, s));
                y += HEADING;
            }
            cells.extend((0..s.to - s.from).map(|n| rect(20. + (n % COLUMNS) as f64 * CELLS.0, y + (n / COLUMNS) as f64 * CELLS.1, CELL.0, CELL.1)));
            y += (s.to - s.from).div_ceil(COLUMNS) as f64 * CELLS.1 - (CELLS.1 - CELL.1);
        }
        (headings, cells, y + 10.)
    }
    /// Where an item is without scrolling.
    fn item(&self, i: usize) -> Rect {
        if self.browses_apps() {
            return self.grid().1.get(i).copied().unwrap_or(rect(0., 0., 0., 0.));
        }
        rect(10., ABOVE + i as f64 * ROW, WIDTH - 20., ROW)
    }
    fn item_at(&self, r: Rect, at: (f64, f64)) -> Option<usize> {
        let list = self.list(r);
        let q = (at.0 - list.x, at.1 - list.y + self.scroll);
        if !list.has(at) {
            return None;
        }
        if self.browses_apps() { self.grid().1.iter().position(|c| c.has(q)) } else { (0..self.found.len()).find(|&i| self.item(i).has(q)) }
    }
    /// "Show More" in the heading, 72 × 16 at its end.
    fn more_at(&self, r: Rect, at: (f64, f64)) -> bool {
        let list = self.list(r);
        self.browses_apps() && list.has(at) && self.grid().0.iter().any(|(y, s)| s.more.is_some() && rect(list.x + WIDE - 20. - 72., list.y - self.scroll + y + 12., 72., 16.).has(at))
    }
    /// The filters' places: names in title 3 with 8 beside them, 8 apart.
    fn pills(&self, r: Rect) -> Vec<(&'static str, Rect)> {
        let mut x = r.x + 20. - self.filters_scroll;
        self.filters.iter().map(|&f| {
            let pill = rect(x, r.y + FIELD + 1. + 10., draw::width(f, 15., "") + 16., 24.);
            x += pill.w + 8.;
            (f, pill)
        }).collect()
    }
    fn filter_at(&self, r: Rect, at: (f64, f64)) -> Option<&'static str> {
        let bar = rect(r.x + 20., r.y + FIELD + 1., r.w - 40., FILTERS);
        (self.browses_apps() && bar.has(at)).then(|| self.pills(r).into_iter().find(|p| p.1.has(at)).map(|p| p.0)).flatten()
    }
    fn choose_filter(&mut self, f: Option<&'static str>, apps: &[App]) -> Outcome {
        self.filter = f;
        self.update(apps)
    }
    fn button_at(&self, r: Rect, at: (f64, f64)) -> Option<usize> {
        (0..4).find(|&i| self.open && {
            let x = r.x + NARROW + BETWEEN + BUTTON / 2. + i as f64 * (BUTTON + BETWEEN);
            (at.0 - x).hypot(at.1 - r.y - FIELD / 2.) <= BUTTON / 2.
        })
    }
    fn most(&self) -> f64 {
        if self.browses_apps() {
            return (self.grid().2 - (GRID - FILTERS)).max(0.);
        }
        (ABOVE + self.found.len() as f64 * ROW + BELOW - RESULTS).max(0.)
    }
    pub fn scroll_by(&mut self, size: (f64, f64), by: f64) -> Outcome {
        let r = self.place(size);
        if self.browses_apps() && self.mouse.is_some_and(|m| rect(r.x, r.y + FIELD, r.w, FILTERS).has(m)) {
            let end = self.pills(r).last().map_or(0., |p| p.1.x + p.1.w + self.filters_scroll - r.x);
            self.filters_scroll = (self.filters_scroll + by).clamp(0., (end + 20. - r.w).max(0.));
            return Outcome::Redraw;
        }
        self.scroll = (self.scroll + by).clamp(0., self.most());
        Outcome::Redraw
    }

    pub fn icons(&self) -> impl Iterator<Item = &str> {
        // Only what can be seen: a list of all apps would take long.
        let (grid, cells) = (self.browses_apps(), self.grid().1);
        let high = if grid { GRID } else { RESULTS };
        let seen = move |i: usize| {
            let y = if grid { cells.get(i).map_or(0., |c| c.y) } else { ABOVE + i as f64 * ROW };
            y + CELLS.1 > self.scroll && y < self.scroll + high
        };
        let shown = self.found.iter().enumerate().filter(move |(i, _)| seen(*i)).map(|(_, f)| f).chain(self.found.get(self.chosen));
        shown.filter_map(|f| match &f.picture { Picture::Icon(i) => Some(i.as_str()), _ => None })
    }

    /// The icons of every app that is or can come into view.
    pub fn all_icons(&self) -> impl Iterator<Item = &str> {
        self.icons().chain(self.found.iter().filter_map(|f| match &f.picture { Picture::Icon(i) => Some(i.as_str()), _ => None }))
    }

    /// And whether it moves.
    pub fn scene(&mut self, look: Look, icons: &Icons, size: (f64, f64)) -> Result<(Scene, bool), cairo::Error> {
        const ROOM: f64 = 40.; // windowPadding: the springs go past their ends
        let moving = self.step();
        let wide = self.wide.x;
        let r = rect((size.0 / 2. - wide / 2.).max(0.), self.place(size).y, self.width.x + wide - WIDTH, FIELD + self.results.x.max(0.));
        let (sx, sy) = (self.scale.0.x, self.scale.1.x);
        let (mx, my) = (r.x + wide / 2., r.y + r.h / 2.);
        let map = |q: Rect| rect(mx + (q.x - mx) * sx, my + (q.y - my) * sy, q.w * sx, q.h * sy);
        let (mut scene, c) = Scene::new(look, map(rect(r.x, r.y, wide, r.h).grown(ROOM)))?;
        scene.alpha = self.alpha.x.clamp(0., 1.);
        scene.glass(&c, map(r), FIELD / 2. * sy.min(1.), Recipe::Field);
        let apart = self.open || self.buttons.iter().any(|b| !b.place.settled());
        let circles: Vec<Rect> = self.buttons.iter().enumerate().map(|(i, b)| {
            let x = r.x + NARROW + b.place.x * (BETWEEN + BUTTON / 2. + i as f64 * (BUTTON + BETWEEN));
            rect(x, r.y + FIELD / 2., 0., 0.).grown(BUTTON / 2. * b.scale.x.max(0.02))
        }).collect();
        if apart {
            for circle in circles.iter().map(|&b| map(b)) {
                scene.glass(&c, circle, circle.w.min(circle.h) / 2., Recipe::Field);
            }
            scene.glass(&c, map(r), self.melt.x.max(0.), Recipe::Melt);
        }
        c.translate(mx, my);
        c.scale(sx, sy);
        c.translate(-mx, -my);

        let mode = MODES.iter().find(|m| Some(m.0) == self.mode);
        symbol(&c, mode.map_or(Symbol::Search, |m| m.1), r.x + 32., r.y + FIELD / 2., 24., look.secondary());
        let hint = mode.map_or("Spotlight Search".into(), |m| format!("Search {}", m.2));
        let (text, ink) = if self.query.is_empty() { (hint.as_str(), look.tertiary()) } else { (self.query.as_str(), look.label()) };
        let _ = c.save();
        c.rectangle(r.x, r.y, (r.w - 20.).max(0.), FIELD);
        c.clip();
        // The end of a long query stays in sight.
        let room = r.w - 60. - 20. - if self.found.is_empty() { 0. } else { 25. + 12. };
        let t = draw::Text::new(&c, text, 26., "", None, 1);
        let w = if self.query.is_empty() { 0. } else { t.w };
        c.rectangle(r.x + 58., r.y, (room + 4.).max(0.), FIELD);
        c.clip();
        let back = (w - room).max(0.);
        t.show(&c, r.x + 60. - back, r.y + 41., ink);
        let x = draw::snap(&c, (r.x + 60. - back + w).round() - if w > 0. { 0. } else { 1. });
        draw::fill(&c, rect(x, r.y + 18., draw::snap(&c, 2.), 27.), 1., look.accent());
        let _ = c.restore();

        for (i, b) in circles.iter().enumerate().filter(|_| apart && self.symbols.x > 0.) {
            let scale = self.buttons[i].scale.x;
            faded(&c, (b.x + b.w / 2., b.y + b.h / 2.), 10. * (1. - self.symbols.x), self.symbols.x.min(1.), |c| symbol(c, MODES[i].1, 0., 0., 22. * scale * scale, look.secondary()))?;
        }
        if r.h > FIELD + 1. {
            draw::rounded(&c, r, FIELD / 2.);
            c.clip();
            draw::line(&c, r.x + 20., r.y + FIELD, r.w - 40., look.separator());
            if let Some(Found { picture: Picture::Icon(icon), .. }) = self.found.get(self.chosen).filter(|_| !self.browses_apps() || !self.query.is_empty()) {
                draw::image(&c, icons.get(icon), rect(r.x + r.w - 45., r.y + (FIELD - 25.) / 2., 25., 25.), 1.);
            }
            let grid = self.browses_apps();
            if grid && moving {
                // One picture for the whole movement: 45 texts and 35 icons in every frame would take too long.
                let at = rect(0., -FIELD - 1., WIDE, FIELD + 1. + GRID);
                let key = format!("{:?}", (&self.query, self.chosen, self.filter, self.pressed, self.scroll, self.filters_scroll, self.all_suggestions, (look.dark, look.scale), self.icons().filter(|i| !icons.get(i).is_empty()).count()));
                if self.still.as_ref().is_none_or(|s| s.0 != key) {
                    let image = draw::canvas(WIDE, GRID, draw::dense(&c))?;
                    let to = cairo::Context::new(&image)?;
                    self.draw_filters(&to, look, at);
                    self.draw_grid(&to, look, icons, self.list(at));
                    self.still = Some((key, image));
                }
                if let Some((_, image)) = &self.still {
                    c.set_source_surface(image, r.x, r.y + FIELD + 1.)?;
                    c.paint()?;
                }
            } else if grid {
                self.still = None;
                self.draw_filters(&c, look, r);
            }
            let list = self.list(r);
            c.rectangle(list.x, list.y, list.w, list.h);
            c.clip();
            if self.found.is_empty() {
                draw::centred(&c, "No Results", 17., "", r.x + r.w / 2., list.y + (if self.browses_apps() { GRID - FILTERS } else { RESULTS }) / 2., r.w, look.tertiary());
            }
            if grid && !moving {
                self.draw_grid(&c, look, icons, list);
            }
            for (i, f) in self.found.iter().enumerate().filter(|_| !self.browses_apps()) {
                let row = self.item(i).moved(list.x, list.y - self.scroll);
                if row.y > r.y + r.h || row.y + row.h < r.y + FIELD {
                    continue;
                }
                if i == self.chosen {
                    draw::fill(&c, row, 18., look.quaternary());
                }
                match &f.picture {
                    Picture::Icon(icon) => draw::image(&c, icons.get(icon), rect(r.x + 18., row.y + 11., 36., 36.), 1.),
                    Picture::Symbol(s) => symbol(&c, *s, r.x + 36., row.y + 29., 22., look.secondary()),
                }
                let two = !f.detail.is_empty();
                draw::text(&c, &f.name, 17., "", (r.x + 69., row.y + if two { 24. } else { 34. }), Some(553.), look.label());
                draw::text(&c, &f.detail, 15., "", (r.x + 69., row.y + 45.), Some(553.), look.tertiary());
            }
        }
        if self.blur.x > 0.3 {
            scene.soften(c, self.blur.x)?;
        }
        Ok((scene, moving))
    }

    fn draw_filters(&self, c: &cairo::Context, look: Look, r: Rect) {
        let _ = c.save();
        c.rectangle(r.x + 20., r.y + FIELD + 1., r.w - 40., FILTERS);
        c.clip();
        for (name, pill) in self.pills(r) {
            // QueryFilterButtonStyle (0x100073440): the selection's material when chosen or pressed, otherwise the fifth label ink; dark in both.
            let dark = Look { dark: true, ..look };
            let lit = self.filter == Some(name) || self.pressed == Some(name);
            draw::fill(c, pill, 9., if lit { look.accent() } else { dark.quinary() });
            draw::text(c, name, 15., "", (pill.x + 8., pill.y + 17.), None, if lit { dark.secondary() } else { look.secondary() });
        }
        let _ = c.restore();
        if !self.found.is_empty() {
            draw::line(c, r.x + 20., r.y + FIELD + FILTERS, r.w - 40., look.separator());
        }
    }

    fn draw_grid(&self, c: &cairo::Context, look: Look, icons: &Icons, list: Rect) {
        let _ = c.save();
        c.rectangle(list.x, list.y, list.w, list.h);
        c.clip();
        let (headings, cells, _) = self.grid();
        let top = list.y - self.scroll;
        for (y, s) in headings {
            draw::text(c, s.title, 13., "Bold", (list.x + 20., top + y + 25.), None, look.label());
            if let Some(more) = s.more {
                draw::text(c, more, 13., "", (list.x + WIDE - 20. - draw::width(more, 13., ""), top + y + 25.), None, look.secondary());
            }
        }
        for (i, (f, cell)) in self.found.iter().zip(cells).enumerate() {
            let cell = cell.moved(list.x, top);
            if cell.y > list.y + list.h || cell.y + cell.h < list.y {
                continue;
            }
            if i == self.chosen {
                draw::fill(c, rect(cell.x + 19., cell.y + 3., 69., 69.), 19., look.tertiary());
            }
            if let Picture::Icon(icon) = &f.picture {
                let less = 75. * (1. - icons.scale(icon)) / 2.;
                draw::image(c, icons.get(icon), rect(cell.x + 16., cell.y, 75., 75.).grown(-less), 1.);
            }
            draw::centred(c, &f.name, 13., "", cell.x + cell.w / 2., cell.y + 89., cell.w, look.label());
        }
        let _ = c.restore();
    }

    pub fn key(&mut self, key: &Key, apps: &[App]) -> Outcome {
        let grid = self.browses_apps();
        match key {
            Key::Escape if grid && self.query.is_empty() && self.filter.is_some() => self.filter = None,
            Key::Escape if grid && self.query.is_empty() => return Outcome::Close,
            Key::Tab | Key::BackTab if grid && !self.filters.is_empty() => {
                // Through the filters, and past the last one to none.
                let n = self.filters.len() + 1;
                let now = self.filter.and_then(|f| self.filters.iter().position(|g| *g == f)).map_or(0, |i| i + 1);
                let next = (now + if *key == Key::Tab { 1 } else { n - 1 }) % n;
                self.filter = next.checked_sub(1).map(|i| self.filters[i]);
                self.filters_scroll = 0.;
                if let Some((_, p)) = self.pills(rect(0., 0., WIDE, 0.)).into_iter().find(|p| Some(p.0) == self.filter) {
                    self.filters_scroll = (p.x + p.w + 20. - WIDE).max(0.);
                }
            }
            Key::Right if grid => return self.choose((self.chosen + 1).min(self.found.len().saturating_sub(1))),
            Key::Left if grid => return self.choose(self.chosen.saturating_sub(1)),
            Key::Down | Key::Up if grid => return self.choose(self.beside(*key == Key::Down)),
            Key::Escape if self.query.is_empty() && self.mode.is_none() => return Outcome::Close,
            Key::Escape | Key::Backspace if self.query.is_empty() => self.mode = None,
            Key::Escape => self.query.clear(),
            Key::Return => return self.found.get(self.chosen).map_or(Outcome::Nothing, |f| Outcome::Run(f.action.clone())),
            Key::Backspace => {
                self.query.pop();
            }
            Key::Text(t) => self.query += t,
            Key::Down | Key::Tab => return self.choose((self.chosen + 1).min(self.found.len().saturating_sub(1))),
            Key::Up | Key::BackTab => return self.choose(self.chosen.saturating_sub(1)),
            _ => return Outcome::Nothing,
        }
        self.update(apps)
    }
    /// The app in the same column of the next row, also across a heading, or the last one of a shorter row.
    fn beside(&self, down: bool) -> usize {
        let cells = self.grid().1;
        let Some(now) = cells.get(self.chosen) else { return 0 };
        let mut rows: Vec<f64> = cells.iter().map(|c| c.y).filter(|&y| if down { y > now.y } else { y < now.y }).collect();
        rows.sort_by(f64::total_cmp);
        let Some(y) = (if down { rows.first() } else { rows.last() }) else { return self.chosen };
        cells.iter().rposition(|c| c.y == *y && c.x <= now.x).unwrap_or(self.chosen)
    }
    fn choose(&mut self, i: usize) -> Outcome {
        self.chosen = i;
        let item = self.item(i);
        let (above, below, high) = if self.browses_apps() { (HEADING, 10., GRID - FILTERS) } else { (0., BELOW, RESULTS) };
        self.scroll = self.scroll.clamp((item.y + item.h + below - high).max(0.), (item.y - above).max(0.)).min(self.most());
        Outcome::Redraw
    }

    pub fn point(&mut self, size: (f64, f64), at: (f64, f64)) -> Outcome {
        // Any movement of the mouse opens the buttons, but not that the panel came up below it.
        let moved = self.mouse.replace(at).is_some_and(|m| m != at);
        if moved && !self.open && self.query.is_empty() && self.mode.is_none() {
            self.browse(true);
            return Outcome::Redraw;
        }
        match self.item_at(self.place(size), at) {
            Some(i) if moved && i != self.chosen => {
                self.chosen = i;
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }

    /// A button acts when the mouse is let go over it. Choosing the same filter again takes it away.
    pub fn release(&mut self, size: (f64, f64), at: (f64, f64), apps: &[App]) -> Outcome {
        match self.pressed.take() {
            Some(f) if self.filter_at(self.place(size), at) == Some(f) => self.choose_filter(Some(f).filter(|_| self.filter != Some(f)), apps),
            Some(_) => Outcome::Redraw,
            None => Outcome::Nothing,
        }
    }

    pub fn click(&mut self, size: (f64, f64), at: (f64, f64), apps: &[App]) -> Outcome {
        let r = self.place(size);
        if let Some(i) = self.button_at(r, at) {
            return self.choose_mode(i, apps);
        }
        if let Some(f) = self.filter_at(r, at) {
            self.pressed = Some(f);
            return Outcome::Redraw;
        }
        if self.more_at(r, at) {
            self.all_suggestions = !self.all_suggestions;
            return self.update(apps);
        }
        match self.item_at(r, at) {
            Some(i) => Outcome::Run(self.found[i].action.clone()),
            None if r.has(at) => Outcome::Nothing,
            None => Outcome::Close,
        }
    }
}

/// Draws around 0, 0, blurred, at that place.
fn faded(c: &cairo::Context, at: (f64, f64), sigma: f64, alpha: f64, paint: impl Fn(&cairo::Context)) -> Result<(), cairo::Error> {
    const HALF: f64 = 60.;
    let mut image = draw::canvas(2. * HALF, 2. * HALF, draw::dense(c))?;
    let to = cairo::Context::new(&image)?;
    to.translate(HALF, HALF);
    paint(&to);
    drop(to);
    draw::soften(&mut image, sigma)?;
    let _ = c.save();
    c.set_source_surface(&image, at.0 - HALF, at.1 - HALF)?;
    c.paint_with_alpha(alpha)?;
    let _ = c.restore();
    Ok(())
}

/// The best first, then the shortest.
fn ranked<'a, T>(all: impl Iterator<Item = &'a T>, name: impl Fn(&T) -> &str, hit: impl Fn(&str) -> Option<u32>) -> Vec<&'a T> {
    let mut hits: Vec<(u32, &T)> = all.filter_map(|a| hit(name(a)).map(|s| (s, a))).collect();
    hits.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| name(a.1).len().cmp(&name(b.1).len())).then_with(|| name(a.1).cmp(name(b.1))));
    hits.into_iter().map(|h| h.1).collect()
}

fn app(a: &App) -> Found {
    Found { name: a.name.clone(), detail: String::new(), picture: Picture::Icon(a.icon.clone()), action: Action::Open(a.id.clone()) }
}

fn name(f: &Path) -> &str {
    f.file_name().and_then(|n| n.to_str()).unwrap_or_default()
}

fn file(f: &Path) -> Found {
    let info = fs::metadata(f).ok();
    let folder = info.as_ref().is_some_and(|i| i.is_dir());
    let mut detail = vec![];
    if let Some(i) = &info {
        if !folder {
            detail.push(bytes(i.len()));
        }
        detail.extend(i.modified().ok().map(crate::notify::date));
    }
    detail.extend(f.parent().map(|p| name(p).to_string()));
    let end = f.extension().and_then(|e| e.to_str()).unwrap_or_default().to_lowercase();
    let icon = match end.as_str() {
        _ if folder => "folder",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "tif" | "tiff" | "heic" | "avif" => "image-x-generic",
        "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" => "audio-x-generic",
        "mp4" | "mkv" | "webm" | "mov" | "avi" => "video-x-generic",
        "zip" | "gz" | "xz" | "zst" | "bz2" | "tar" | "7z" | "rar" | "deb" | "rpm" => "package-x-generic",
        "doc" | "docx" | "odt" | "pdf" | "rtf" => "x-office-document",
        "xls" | "xlsx" | "ods" | "csv" => "x-office-spreadsheet",
        "ppt" | "pptx" | "odp" => "x-office-presentation",
        _ => "text-x-generic",
    };
    Found { name: name(f).into(), detail: detail.join(" · "), picture: Picture::Icon(icon.into()), action: Action::Shell(format!("xdg-open {}", shell_quote(&f.to_string_lossy()))) }
}

/// As ByteCountFormatter writes it.
fn bytes(n: u64) -> String {
    match n {
        0..1000 => format!("{n} bytes"),
        1000..1_000_000 => format!("{:.0} KB", n as f64 / 1e3),
        1_000_000..1_000_000_000 => format!("{:.1} MB", n as f64 / 1e6),
        _ => format!("{:.2} GB", n as f64 / 1e9),
    }
}

/// The files below a folder, nearest first, without hidden ones and what programs build.
fn walk(home: &Path) -> Vec<PathBuf> {
    const MOST: usize = 60_000;
    let (mut all, mut next): (Vec<PathBuf>, usize) = (vec![], 0);
    let mut folders = vec![home.to_path_buf()];
    while next < folders.len() && all.len() < MOST {
        for e in fs::read_dir(&folders[next]).into_iter().flatten().flatten() {
            let (path, kind) = (e.path(), e.file_type());
            if e.file_name().to_string_lossy().starts_with('.') || matches!(name(&path), "node_modules" | "target" | "build" | "__pycache__") {
                continue;
            }
            if kind.is_ok_and(|k| k.is_dir()) {
                folders.push(path.clone());
            }
            all.push(path);
        }
        next += 1;
    }
    all
}

/// The files that apps say were used, newest first.
fn recent() -> Vec<PathBuf> {
    let text = fs::read_to_string(data_home().join("recently-used.xbel")).unwrap_or_default();
    let value = |s: &str, key: &str| s.split_once(&format!("{key}=\"")).and_then(|(_, r)| r.split_once('"')).map(|(v, _)| v.to_string());
    let mut all: Vec<(String, PathBuf)> = text.split("<bookmark ").skip(1).filter_map(|b| {
        let href = value(b, "href")?.replace("&apos;", "'").replace("&amp;", "&");
        Some((value(b, "modified")?, PathBuf::from(unescape(href.strip_prefix("file://")?)?)))
    }).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|a| a.1).filter(|f| f.exists()).take(50).collect()
}

fn unescape(s: &str) -> Option<String> {
    let (b, mut out, mut i) = (s.as_bytes(), vec![], 0);
    while i < b.len() {
        if b[i] == b'%' {
            out.push(u8::from_str_radix(s.get(i + 1..i + 3)?, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Things to do that lose nothing.
fn actions() -> Vec<Found> {
    let own = |name: &str, s: Symbol, message: &str| Found { name: name.into(), detail: String::new(), picture: Picture::Symbol(s), action: Action::Message(message.into()) };
    let run = |name: &str, s: Symbol, command: &str| Found { name: name.into(), detail: String::new(), picture: Picture::Symbol(s), action: Action::Shell(command.into()) };
    vec![
        own("Open Control Center", Symbol::BrowseActions, "control-center"),
        own("Open Notification Center", Symbol::BrowseActions, "notifications"),
        run("Open Mission Control", Symbol::BrowseActions, "sleep .4; hyprctl liquidnix mission-control"),
        own("Turn Dark Mode On or Off", Symbol::Contrast, "dark"),
        own("Turn Do Not Disturb On or Off", Symbol::Moon, "do-not-disturb"),
        run("Capture Selected Portion", Symbol::Capture, &format!("sleep .6; {} capture part copy", crate::apps::own_program())),
        run("Lock Screen", Symbol::Moon, &crate::bar::lock_command()),
    ]
}

fn clipboard() -> Vec<Found> {
    let out = std::process::Command::new("cliphist").arg("list").output().map(|o| o.stdout).unwrap_or_default();
    String::from_utf8_lossy(&out).lines().take(200).filter_map(|l| {
        let (id, text) = l.split_once('\t')?;
        let id: u64 = id.parse().ok()?;
        Some(Found { name: text.trim().into(), detail: String::new(), picture: Picture::Symbol(Symbol::BrowseClipboard), action: Action::Shell(format!("cliphist decode {id} | wl-copy")) })
    }).collect()
}

/// Lower is better.
fn score(name: &str, q: &str) -> Option<u32> {
    if name.starts_with(q) {
        return Some(0);
    }
    if name.split(|c: char| !c.is_alphanumeric()).any(|w| w.starts_with(q)) {
        return Some(1);
    }
    let initials: String = name.split_whitespace().filter_map(|w| w.chars().next()).collect();
    if initials.starts_with(q) {
        return Some(2);
    }
    name.contains(q).then_some(3)
}

fn escape(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// + - * / ^ %, parentheses and unary minus.
pub fn calculate(s: &str) -> Option<f64> {
    let s: Vec<char> = s.chars().filter(|c| !c.is_whitespace()).map(|c| match c { '×' => '*', '÷' => '/', ',' => '.', c => c }).collect();
    let mut at = 0;
    let v = sum(&s, &mut at, 0)?;
    (at == s.len() && v.is_finite()).then_some(v)
}
fn sum(s: &[char], at: &mut usize, depth: u32) -> Option<f64> {
    let mut v = product(s, at, depth)?;
    while let Some(op @ ('+' | '-')) = s.get(*at) {
        *at += 1;
        let w = product(s, at, depth)?;
        v = if *op == '+' { v + w } else { v - w };
    }
    Some(v)
}
fn product(s: &[char], at: &mut usize, depth: u32) -> Option<f64> {
    let mut v = power(s, at, depth)?;
    while let Some(op @ ('*' | '/' | '%')) = s.get(*at) {
        *at += 1;
        let w = power(s, at, depth)?;
        v = match op { '*' => v * w, '/' => v / w, _ => v % w };
    }
    Some(v)
}
fn power(s: &[char], at: &mut usize, depth: u32) -> Option<f64> {
    if depth > 100 {
        return None;
    }
    if s.get(*at) == Some(&'-') {
        *at += 1;
        return power(s, at, depth + 1).map(|v| -v);
    }
    let v = if s.get(*at) == Some(&'(') {
        *at += 1;
        let v = sum(s, at, depth + 1)?;
        (s.get(*at) == Some(&')')).then_some(())?;
        *at += 1;
        v
    } else {
        let start = *at;
        while s.get(*at).is_some_and(|c| c.is_ascii_digit() || *c == '.') {
            *at += 1;
        }
        s[start..*at].iter().collect::<String>().parse().ok()?
    };
    if s.get(*at) == Some(&'^') {
        *at += 1;
        return power(s, at, depth + 1).map(|w| v.powf(w));
    }
    Some(v)
}

/// Meta-Tab (the Mac's Command-Tab), or all windows of one app. The Dock's BezelIconList: every number is from its code.
pub struct Switcher {
    pub items: Vec<(String, String, Action)>,
    pub chosen: usize,
    /// Letting go of the modifier key chooses.
    pub held: bool,
    /// Only `DELAY` after the first key: a quick Meta-Tab changes the app without the panel.
    pub shown: bool,
    /// H was pressed on this one: letting go must not bring it back.
    pub hidden: Option<usize>,
}

pub const DELAY: u64 = 150;
/// Core Animation's default, which the Dock doesn't change here. The curve is easeInEaseOut.
pub const FADE: f64 = 0.25;
const MARGIN: f64 = 24.;
const GAP: f64 = 6.;

/// -[BezelIconListLayer layout], 0x1000c3ba9, for `n` items: the glass, and the side of an item. Whole points, as in its integers.
fn bezel(n: usize, size: (f64, f64)) -> (Rect, f64) {
    let n = n.max(1) as f64;
    let (gaps, room) = (GAP * (n - 1.), size.0 - 48. - 60.);
    let side = if room < n * 128. + gaps { ((room - gaps) / n).floor().max(1.) } else { 128. };
    let (w, h) = (n * side + gaps + 2. * MARGIN, side + 2. * MARGIN);
    (rect(((size.0 - w) / 2.).trunc(), ((size.1 - h) / 2.).trunc(), w, h), side)
}

impl Switcher {
    pub fn new(items: Vec<(String, String, Action)>, held: bool) -> Self {
        Self { items, chosen: 0, held, shown: !held, hidden: None }
    }
    fn tile(&self, r: Rect, side: f64, i: usize) -> Rect {
        rect(r.x + MARGIN + i as f64 * (side + GAP), r.y + MARGIN, side, side)
    }
    pub fn scene(&self, look: Look, icons: &Icons, badges: &std::collections::HashMap<String, String>, size: (f64, f64)) -> Result<Scene, cairo::Error> {
        let (r, side) = bezel(self.items.len(), size);
        let (mut scene, c) = Scene::new(look, r)?;
        scene.glass(&c, r, side / 128. * 58., Recipe::Bezel);
        for (i, (_, icon, action)) in self.items.iter().enumerate() {
            let t = self.tile(r, side, i);
            if i == self.chosen {
                scene.glass(&c, t.grown(-(side / 32.).ceil()), side / 128. * 33.28, Recipe::Chosen);
            }
            draw::image(&c, icons.get(icon), t, 1.);
            if let Action::Open(id) = action && let Some(label) = badges.get(id) {
                crate::badges::draw(&c, t, label); // setStatusLabel:atIndex:, the same layer over the whole item
            }
        }
        // CTFontCreateUIFontForLanguage(55, 13): bold, 14.04 above the baseline, 19 high with the leading. 8 from the lower edge.
        if let Some((name, ..)) = self.items.get(self.chosen) {
            let t = self.tile(r, side, self.chosen);
            let text = draw::Text::new(&c, name, 13., "Bold", Some((r.w - 92.).max(1.)), 1);
            let x = (t.x + t.w / 2. - text.w / 2.).trunc().min(r.x + r.w - 46. - text.w).max(r.x + 46.);
            text.show(&c, x, r.y + r.h - 8. - 19. + 14.04, if look.dark { (1., 1., 1., 0.95) } else { (0., 0., 0., 0.85) });
        }
        Ok(scene)
    }
    /// `wrap`: a key that is held down stops at the ends.
    pub fn step(&mut self, by: isize, wrap: bool) {
        let n = self.items.len().max(1) as isize;
        let next = self.chosen as isize + by;
        self.chosen = if wrap { next.rem_euclid(n) } else { next.clamp(0, n - 1) } as usize;
        self.hidden = None;
    }
    pub fn choose(&self) -> Outcome {
        match self.items.get(self.chosen) {
            Some(i) if self.hidden != Some(self.chosen) => Outcome::Run(i.2.clone()),
            _ => Outcome::Close,
        }
    }
    /// After an app has quit.
    pub fn keep(&mut self, running: impl Fn(&str) -> bool) {
        let before = self.items.iter().take(self.chosen).filter(|i| matches!(&i.2, Action::Open(id) if !running(id))).count();
        self.items.retain(|i| !matches!(&i.2, Action::Open(id) if !running(id)));
        self.chosen = (self.chosen - before).min(self.items.len().saturating_sub(1));
    }
    /// `again`: from a key that is held down.
    pub fn key(&mut self, key: &Key, again: bool) -> Outcome {
        match key {
            Key::Escape => return Outcome::Close,
            Key::Return => return self.choose(),
            Key::Text(t) if t == " " => return self.choose(),
            Key::Text(t) if t == "." => return Outcome::Close,
            Key::Tab | Key::Right => self.step(1, !again),
            Key::BackTab | Key::Left => self.step(-1, !again),
            Key::Text(t) if t == "`" => self.step(-1, !again),
            Key::Home => self.chosen = 0,
            Key::End => self.chosen = self.items.len().saturating_sub(1),
            _ => return Outcome::Nothing,
        }
        Outcome::Redraw
    }
    pub fn point(&mut self, size: (f64, f64), at: (f64, f64)) -> Outcome {
        let (r, side) = bezel(self.items.len(), size);
        match (0..self.items.len()).find(|&i| self.tile(r, side, i).has(at)) {
            Some(i) if self.shown && i != self.chosen => {
                (self.chosen, self.hidden) = (i, None);
                Outcome::Redraw
            }
            _ => Outcome::Nothing,
        }
    }
    pub fn click(&mut self, size: (f64, f64), at: (f64, f64)) -> Outcome {
        let (r, side) = bezel(self.items.len(), size);
        match (0..self.items.len()).find(|&i| self.tile(r, side, i).has(at)) {
            Some(i) => Outcome::Run(self.items[i].2.clone()),
            None if r.has(at) => Outcome::Nothing,
            None => Outcome::Close,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calculator() {
        for (s, v) in [("1+2*3", Some(7.)), ("-(2+3)*2", Some(-10.)), ("2^3^2", Some(512.)), ("7 % 4", Some(3.)), ("1/0", None), ("2+", None), ("abc", None), ("(1", None)] {
            assert_eq!(calculate(s), v, "{s}");
        }
        assert_eq!(calculate(&"(".repeat(100_000)), None);
        assert_eq!(calculate(&"-".repeat(100_000)), None);
    }

    #[test]
    fn apps_grid() {
        let app = |i: usize| App { id: format!("a{i}"), name: format!("App {i:02}"), exec: Some("x".into()), category: if i < 3 { "Games" } else { "Utilities" }, ..Default::default() };
        let all: Vec<App> = (0..23).map(app).collect();
        let mut s = Spotlight::apps(&all);
        let found = std::mem::take(&mut s.found);
        // As on the Mac: five suggestions and 18 apps without a heading.
        s.sections = vec![Section { title: "Suggestions", from: 0, to: 5, more: None }, Section { title: "", from: 5, to: 23, more: None }];
        s.found = found;
        let (headings, cells, high) = s.grid();
        assert_eq!((headings.len(), headings[0].0, high), (1, 0., 430.));
        assert_eq!([cells[0], cells[4], cells[5], cells[12], cells[22]].map(|c| (c.x, c.y)), [(20., 34.), (484., 34.), (20., 128.), (20., 228.), (368., 328.)]);
        let r = s.place((1920., 1080.));
        assert_eq!((r.x, r.y, r.w, r.h), (538., 252., 844., 583.));
        s.chosen = 4;
        s.choose(s.beside(true));
        assert_eq!(s.chosen, 9);
        s.choose(s.beside(false));
        assert_eq!(s.chosen, 4);
        s.chosen = 18;
        assert_eq!(s.beside(true), 22); // the last row is shorter
        s.key(&Key::Tab, &all);
        assert_eq!((s.filter, s.found.len()), (Some("Games"), 3));
        assert_eq!(s.grid().1[0].y, 10.);
        s.key(&Key::Escape, &all);
        assert_eq!((s.filter, s.browses_apps()), (None, true));
    }

    #[test]
    fn switcher() {
        let r = |n, w| { let (r, side) = bezel(n, (w, 1080.)); (r.x, r.y, r.w, r.h, side) };
        assert_eq!(r(1, 1920.), (872., 452., 176., 176., 128.));
        assert_eq!(r(5, 1920.), (604., 452., 712., 176., 128.));
        assert_eq!(r(20, 1920.), (39., 474., 1842., 132., 84.));    // 1920 - 108 = 1812 for 20 items and 19 gaps
        let mut s = Switcher::new(["a", "b", "c"].map(|a| (a.into(), a.into(), Action::Open(a.into()))).into(), true);
        s.step(-1, true);
        assert_eq!(s.chosen, 2);
        s.step(1, false);
        assert_eq!(s.chosen, 2);
        s.keep(|id| id != "a");
        assert_eq!((s.items.len(), s.chosen), (2, 1));
    }

    #[test]
    fn ranking() {
        assert!(score("firefox", "fire") < score("the firewall", "fire"));
        assert_eq!(score("visual studio code", "vsc"), Some(2));
        assert_eq!(score("kitty", "x"), None);
    }
}
