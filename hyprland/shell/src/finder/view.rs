//! The Finder's window: what is in it, what is where, and how it is drawn. It does nothing to files; what people want comes out as `Effect`.
//! Every number is from the Finder itself.
use super::folder::{self, Entry, Sort};
use crate::{apps::Icons, controls::{self, glass}, draw::{self, Look, Rect, Rgba, rect}, ease::Ease, field::Field, keys::Key, symbols, window::{Pressed, Wish}};
use cairo::Context;
use std::{collections::BTreeSet, ffi::OsString, path::{Path, PathBuf}, time::{Duration, Instant}};

pub const SPLIT: f64 = 200.;
pub const TOP: f64 = 52.;
const BAR: f64 = 28.;
const ROW: f64 = 20.;
/// Of the list: the header, and what is above the first row.
const HEADER: f64 = 28.;
const LEAD: f64 = 5.;
const COLUMN: f64 = 245.;
const COLUMN_ROW: f64 = 22.;
const COLUMN_LEAD: f64 = 6.;
/// Icons of 64: the cell is 48 more, 4 between the lines, 12 at the sides and 20 above.
const ICON: f64 = 64.;
const CELL: f64 = ICON + 48.;
const LINE: f64 = CELL + 4.;
const SIDE: f64 = 12.;
const ABOVE: f64 = 20.;
pub const SHIFT: u32 = 1;
pub const COMMAND: u32 = 4 | 64;
pub const OPTION: u32 = 8;
/// So far the pointer has to go with a file in the hand before the file comes along. Not read yet.
const GRIP: f64 = 4.;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Icons,
    List,
    Columns,
}

/// Everything that a key, a menu or a button can ask for.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Open,
    NewWindow,
    NewFolder,
    FolderWithSelection,
    Rename,
    Trash,
    EmptyTrash,
    PutBack,
    OpenWith(PathBuf),
    Info,
    Duplicate,
    Copy,
    CopyPath,
    Paste,
    MoveHere,
    SelectAll,
    DeselectAll,
    Undo,
    Redo,
    Style(Style),
    Sort(Sort),
    Back,
    Forward,
    Up,
    Go(PathBuf),
    Hidden,
    PathBar,
    StatusBar,
    Close,
    Minimize,
    Zoom,
}

/// A row of a menu; `None` is a line between them.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    pub label: String,
    /// After it, in grey.
    pub note: &'static str,
    /// An app's, before it.
    pub icon: String,
    /// As menus on the bus write it: Super+Shift+n.
    pub key: &'static str,
    pub on: bool,
    pub sub: Vec<Option<Item>>,
    /// Without one it is grey, unless it has a submenu.
    pub command: Option<Command>,
}

pub enum Effect {
    Command(Command),
    /// A menu whose corner is here.
    Popup(Vec<Option<Item>>, (f64, f64)),
    /// Another name for this one.
    Name(PathBuf, OsString),
    /// Folders to read and to watch.
    Read,
    /// The button of a question, by its number.
    Answer(usize),
    /// The chosen files of this pane come along with the pointer.
    Carry(usize),
    Stop,
    Minimize,
    Zoom,
}

/// A folder on screen. Icons and list have one, columns one for each step.
#[derive(Default)]
pub struct Pane {
    pub path: PathBuf,
    pub entries: Vec<Entry>,
    pub ready: bool,
    pub failed: Option<String>,
    pub chosen: BTreeSet<usize>,
    /// The last one chosen, which the arrows go on from, and the other end of a range.
    lead: Option<usize>,
    anchor: Option<usize>,
    pub scroll: f64,
    /// Names to choose once they are there.
    pub wanted: Vec<OsString>,
    change: Option<Change>,
}

/// A row that has just come or gone, while it slides and those below it move. Finder does this only for a single one:
/// TListViewController and TColumnViewController dataSourceChanged: (0x10054e40a, 0x10052f04e), 0.25 s, NSTableViewAnimationSlideDown.
struct Change {
    at: usize,
    /// What was there, if it has gone.
    gone: Option<Entry>,
    way: Ease,
}
impl Change {
    fn between(old: &[Entry], new: &[Entry]) -> Option<Self> {
        let (longer, shorter, gone) = if old.len() > new.len() { (old, new, true) } else { (new, old, false) };
        if longer.len() != shorter.len() + 1 {
            return None;
        }
        let at = shorter.iter().zip(longer).take_while(|(a, b)| a.name == b.name).count();
        shorter[at..].iter().zip(&longer[at + 1..]).all(|(a, b)| a.name == b.name)
            .then(|| Self { at, gone: gone.then(|| longer[at].clone()), way: Ease::begin(0.25, crate::ease::OUT) })
    }
    /// How far from its place this row still is.
    fn off(&self, i: usize, height: f64) -> f64 {
        if i < self.at { 0. } else if self.gone.is_some() { height * (1. - self.way.now()) } else { height * (self.way.now() - 1.) }
    }
}

impl Pane {
    fn new(path: &Path) -> Self {
        Self { path: path.into(), ..Self::default() }
    }
    pub fn names(&self) -> Vec<OsString> {
        self.chosen.iter().filter_map(|i| Some(self.entries.get(*i)?.name.clone())).collect()
    }
    fn choose(&mut self, i: usize) {
        (self.chosen, self.lead, self.anchor) = (BTreeSet::from([i]), Some(i), Some(i));
    }
    fn choose_names(&mut self, names: &[OsString]) {
        self.chosen = self.entries.iter().enumerate().filter(|(_, e)| names.contains(&e.name)).map(|(i, _)| i).collect();
        self.lead = self.chosen.iter().next().copied();
        self.anchor = self.lead;
    }
    fn clear(&mut self) {
        (self.chosen, self.lead, self.anchor) = (BTreeSet::new(), None, None);
    }
}

pub struct Side {
    pub title: String,
    pub icon: &'static str,
    /// None: the name of a group.
    pub path: Option<PathBuf>,
}

/// Where we were, for Back and Forward.
struct Visit {
    path: PathBuf,
    chosen: Vec<OsString>,
    scroll: f64,
}

pub struct Question {
    pub title: String,
    pub text: String,
    /// The first one is meant by Return, the last one by Escape.
    pub buttons: Vec<String>,
    /// "Apply to All", if there could be more of them.
    pub all: Option<bool>,
    /// The first button loses something.
    pub lossy: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Close,
    Minimize,
    Zoom,
    Back,
    Forward,
    Style(usize),
    Action,
    Toolbar,
    Side(usize),
    Sidebar,
    Header(usize),
    /// The line at the right end of a column of the list.
    Divider(usize),
    /// A file in a pane, and whether that is its name.
    Item(usize, usize, bool),
    Nothing(usize),
    Path(usize),
    Bars,
    Knob,
    Answer(usize),
    All,
    /// Stops what is at work.
    Stop,
    Sheet,
}

/// The columns of the list: name, width, the smallest and the largest.
const COLUMNS: [(&str, Sort, f64, f64, f64); 4] =
    [("Name", Sort::Name, 0., 157., f64::MAX), ("Date Modified", Sort::Modified, 181., 79., 218.), ("Size", Sort::Size, 97., 75., 220.), ("Kind", Sort::Kind, 115., 60., 500.)];

pub struct Finder {
    pub look: Look,
    pub active: bool,
    pub size: (f64, f64),
    pub style: Style,
    pub sort: (Sort, bool),
    pub hidden: bool,
    pub path_bar: bool,
    pub status_bar: bool,
    /// How much of the two bars there is, the path first.
    bars: [Ease; 2],
    /// The files as they were before the view was switched, on their way out.
    before: Option<(cairo::ImageSurface, Ease)>,
    pub day24: bool,
    pub panes: Vec<Pane>,
    /// The pane that has the keys.
    pub focus: usize,
    /// How far the columns are moved to the left.
    across: f64,
    past: Vec<Visit>,
    future: Vec<Visit>,
    pub sides: Vec<Side>,
    pub free: String,
    /// A line of text at the left of the status bar while something works, and how much of it is done.
    pub work: Option<(String, f64)>,
    pub icons: Option<Icons>,
    /// Icons to load. Each is asked for once.
    pub wanted: Vec<String>,
    asked: std::collections::HashSet<String>,
    widths: [f64; 4],
    pub question: Option<Question>,
    editing: Option<(usize, usize, Field)>,
    /// The name that will be edited if no second click comes.
    pub editing_soon: Option<(usize, usize, Instant)>,
    hover: Option<Hit>,
    pressed: Option<Hit>,
    grip: Option<(f64, f64)>,
    /// What is in the hand comes from here.
    pub carried: Vec<PathBuf>,
    /// The place that gets what is dragged.
    target: Option<Hit>,
    at: (f64, f64),
    pub held: u32,
    /// A rectangle around files: where it began, counted in the folder, and what was chosen before.
    band: Option<((f64, f64), BTreeSet<usize>)>,
    pulling: Option<(usize, f64, f64)>,
    /// The knob in the hand: where the pointer has it.
    knob: Option<f64>,
    typed: (String, Option<Instant>),
    scrolled: Option<Instant>,
}

/// How long letters count as one name.
const TYPING: Duration = Duration::from_secs(1);
/// The scroll bar stays this long.
const SHOWN: Duration = Duration::from_millis(500);

impl Finder {
    pub fn new(look: Look, path: &Path) -> Self {
        Self {
            look, active: true, size: (920., 436.), style: Style::Icons, sort: (Sort::Name, true), hidden: false, path_bar: false, status_bar: false, bars: [Ease::new(0.); 2], before: None, day24: false,
            panes: vec![Pane::new(path)], focus: 0, across: 0., past: vec![], future: vec![], sides: vec![], free: String::new(), work: None, icons: None, wanted: vec![], asked: Default::default(),
            widths: COLUMNS.map(|c| c.2), question: None, editing: None, editing_soon: None, hover: None, pressed: None, grip: None, carried: vec![], target: None, at: (-1., -1.), held: 0, band: None, pulling: None,
            knob: None, typed: (String::new(), None), scrolled: None,
        }
    }

    // ---- where we are ----

    pub fn pane(&self) -> &Pane {
        &self.panes[self.focus]
    }
    /// The folder that new things go into, and whose name is the title.
    pub fn path(&self) -> &Path {
        &self.pane().path
    }
    pub fn chosen(&self) -> Vec<PathBuf> {
        let p = self.pane();
        p.names().into_iter().map(|n| p.path.join(n)).collect()
    }
    pub fn entry(&self) -> Option<&Entry> {
        let p = self.pane();
        if p.chosen.len() == 1 { p.entries.get(*p.chosen.first()?) } else { None }
    }
    fn visit(&self) -> Visit {
        Visit { path: self.path().into(), chosen: self.pane().names(), scroll: self.pane().scroll }
    }
    fn show(&mut self, v: Visit) {
        self.stop_editing();
        self.panes = match self.style {
            Style::Columns => v.path.ancestors().collect::<Vec<_>>().into_iter().rev().map(Pane::new).collect(),
            _ => vec![Pane::new(&v.path)],
        };
        // Each folder on the way is chosen in the one before it
        for i in 1..self.panes.len() {
            self.panes[i - 1].wanted = self.panes[i].path.file_name().map(Into::into).into_iter().collect();
        }
        self.focus = self.panes.len() - 1;
        let last = &mut self.panes[self.focus];
        (last.wanted, last.scroll) = (v.chosen, v.scroll);
        self.across = f64::MAX;
        self.end_columns();
    }
    pub fn go(&mut self, to: &Path) -> Vec<Effect> {
        if to == self.path() {
            return vec![];
        }
        self.past.push(self.visit());
        self.future.clear();
        // Going up chooses the folder that we come from
        let from = self.path().strip_prefix(to).ok().and_then(|p| p.components().next()).map(|c| c.as_os_str().into());
        self.show(Visit { path: to.into(), chosen: from.into_iter().collect(), scroll: 0. });
        vec![Effect::Read]
    }
    pub fn back(&mut self, forward: bool) -> Vec<Effect> {
        let Some(v) = (if forward { &mut self.future } else { &mut self.past }).pop() else { return vec![] };
        let now = self.visit();
        if forward { &mut self.past } else { &mut self.future }.push(now);
        self.show(v);
        vec![Effect::Read]
    }
    pub fn can(&self, forward: bool) -> bool {
        !if forward { &self.future } else { &self.past }.is_empty()
    }
    pub fn set_style(&mut self, style: Style) -> Vec<Effect> {
        if style == self.style {
            return vec![];
        }
        // TBrowserViewSwitchAnimator: a picture of the view that was there fades away over the new one, in the 500 ms of default 0x13e (0x10008a51c)
        self.before = (|| {
            let picture = draw::canvas(self.size.0, self.size.1, self.look.scale.ceil()).ok()?;
            self.paint_files(&Context::new(&picture).ok()?);
            let mut there = Ease::new(1.);
            there.go(0., 0.5);
            Some((picture, there))
        })();
        self.style = style;
        let mut now = self.visit();
        now.scroll = 0.;
        self.show(now);
        vec![Effect::Read]
    }
    /// The files of a folder have been read, for the first time or again.
    pub fn read(&mut self, path: &Path, new: Result<Vec<Entry>, String>) {
        let sort = if self.style == Style::Columns { (Sort::Name, true) } else { self.sort };
        for (i, p) in self.panes.iter_mut().enumerate().filter(|(_, p)| p.path == path) {
            let mut names = p.names();
            let lead = p.lead.and_then(|l| p.entries.get(l)).map(|e| e.name.clone());
            let first = !std::mem::replace(&mut p.ready, true);
            if let Some((_, e, _)) = self.editing.as_ref().filter(|e| e.0 == i) {
                // What is being named may be somewhere else now
                let name = p.entries.get(*e).map(|e| e.name.clone());
                match new.as_ref().ok().filter(|_| !first).and(name) {
                    Some(n) if new.as_ref().is_ok_and(|all| all.iter().any(|e| e.name == n)) => names = vec![n],
                    _ => self.editing = None,
                }
            }
            match &new {
                Ok(all) => {
                    let old = std::mem::replace(&mut p.entries, all.clone());
                    p.failed = None;
                    folder::sort(&mut p.entries, sort.0, sort.1);
                    let new = if first || self.style == Style::Icons { None } else { Change::between(&old, &p.entries) };
                    if new.is_some() || old.len() != p.entries.len() {
                        p.change = new;
                    }
                }
                Err(e) => (p.entries, p.failed, p.change) = (vec![], Some(e.clone()), None),
            }
            let wanted: Vec<_> = p.wanted.iter().filter(|n| p.entries.iter().any(|e| e.name == **n)).cloned().collect();
            if !wanted.is_empty() {
                (names, p.wanted) = (wanted, vec![]);
            }
            p.choose_names(&names);
            if let Some(l) = lead.and_then(|l| p.entries.iter().position(|e| e.name == l)).filter(|l| p.chosen.contains(l)) {
                (p.lead, p.anchor) = (Some(l), Some(l));
            }
            if let Some(e) = self.editing.as_mut().filter(|e| e.0 == i) && let Some(l) = p.lead {
                e.1 = l;
            }
        }
        self.settle();
    }
    /// The order of the list, or its opposite.
    pub fn sort_by(&mut self, by: Sort) {
        let up = if self.sort.0 == by { !self.sort.1 } else { matches!(by, Sort::Name | Sort::Kind) };
        self.sort = (by, up);
        self.stop_editing();
        if self.style != Style::Columns {
            for p in &mut self.panes {
                let names = p.names();
                folder::sort(&mut p.entries, by, up);
                p.choose_names(&names);
            }
        }
    }
    pub fn wants(&mut self, names: Vec<OsString>) {
        let f = self.focus;
        self.panes[f].wanted = names;
    }

    // ---- what is where ----

    pub fn bottom(&self) -> f64 {
        (self.size.1 - BAR * (self.bars[0].now() + self.bars[1].now())).round()
    }
    /// Where the status bar begins.
    fn status(&self) -> f64 {
        (self.size.1 - BAR * self.bars[1].now()).round()
    }
    /// As they were when the last window closed.
    pub fn begin_bars(&mut self, path: bool, status: bool) {
        (self.path_bar, self.status_bar, self.bars) = (path, status, [path, status].map(|on| Ease::new(on as u8 as f64)));
    }
    /// They come and go in a quarter of a second (cmdToggleStatusBar:, 0x100121490).
    pub fn show_bars(&mut self, path: bool, status: bool) {
        (self.path_bar, self.status_bar) = (path, status);
        for (bar, on) in self.bars.iter_mut().zip([path, status]) {
            bar.go(on as u8 as f64, 0.25);
        }
    }
    fn width(&self) -> f64 {
        self.size.0 - SPLIT
    }
    /// Where a pane shows its files.
    fn room(&self, pane: usize) -> Rect {
        match self.style {
            Style::Icons => rect(SPLIT, TOP, self.width(), self.bottom() - TOP),
            Style::List => rect(SPLIT, TOP + HEADER, self.width(), self.bottom() - TOP - HEADER),
            Style::Columns => rect(SPLIT + pane as f64 * COLUMN - self.across, TOP, COLUMN - 1., self.bottom() - TOP),
        }
    }
    /// How many icons are beside each other, and how far apart they begin.
    fn grid(&self) -> (usize, f64) {
        let room = self.width() - 2. * SIDE;
        let n = ((room / CELL) as usize).max(1);
        (n, if n > 1 { CELL + (room - n as f64 * CELL) / (n - 1) as f64 } else { CELL })
    }
    /// The whole place of a file: its cell or its row. Counted in the folder when it isn't moved.
    fn cell(&self, pane: usize, i: usize) -> Rect {
        let r = self.room(pane);
        match self.style {
            Style::Icons => {
                let (n, step) = self.grid();
                rect(r.x + SIDE + (i % n) as f64 * step, r.y + ABOVE + (i / n) as f64 * LINE, CELL, CELL)
            }
            Style::List => rect(r.x, r.y + LEAD + i as f64 * ROW, r.w, ROW),
            Style::Columns => rect(r.x, r.y + COLUMN_LEAD + i as f64 * COLUMN_ROW, r.w, COLUMN_ROW),
        }
    }
    fn placed(&self, pane: usize, i: usize) -> Rect {
        let (p, r) = (&self.panes[pane], self.cell(pane, i));
        r.moved(0., p.change.as_ref().map_or(0., |m| m.off(i, r.h)) - p.scroll)
    }
    fn full(&self, pane: usize) -> f64 {
        let n = self.panes[pane].entries.len();
        match self.style {
            Style::Icons => ABOVE + n.div_ceil(self.grid().0) as f64 * LINE + SIDE,
            Style::List => 2. * LEAD + n as f64 * ROW,
            Style::Columns => 2. * COLUMN_LEAD + n as f64 * COLUMN_ROW,
        }
    }
    /// The files that can be seen.
    fn seen(&self, pane: usize) -> std::ops::Range<usize> {
        let (p, r) = (&self.panes[pane], self.room(pane));
        let (lead, step, each) = match self.style {
            Style::Icons => (ABOVE, LINE, self.grid().0),
            Style::List => (LEAD, ROW, 1),
            Style::Columns => (COLUMN_LEAD, COLUMN_ROW, 1),
        };
        // Icons are also seen below the toolbar's fading end
        let first = ((p.scroll - lead - if self.style == Style::Icons { TOP } else { 0. }) / step).floor().max(0.) as usize * each;
        let last = (((p.scroll + r.h - lead) / step).ceil().max(0.) as usize + 1) * each;
        first.min(p.entries.len())..last.min(p.entries.len())
    }
    /// Scrolls no further than there is something.
    pub fn settle(&mut self) {
        for i in 0..self.panes.len() {
            if self.panes[i].ready {
                let most = (self.full(i) - self.room(i).h).max(0.);
                self.panes[i].scroll = self.panes[i].scroll.clamp(0., most);
            }
        }
        if self.style != Style::Columns {
            self.across = 0.;
        }
    }
    /// The columns end at the window's right side. Not after a click: what is under the pointer stays there when columns go.
    pub fn end_columns(&mut self) {
        let most = (self.panes.len() as f64 * COLUMN - self.width()).max(0.);
        self.across = self.across.clamp(0., most);
    }
    fn reveal(&mut self, pane: usize, i: usize) {
        let (cell, room) = (self.cell(pane, i), self.room(pane));
        let (top, end) = (cell.y - room.y, cell.y + cell.h - room.y);
        let p = &mut self.panes[pane];
        p.scroll = p.scroll.min(top - if i == 0 { top } else { 0. }).max(end - room.h);
        if self.style == Style::Columns {
            let x = pane as f64 * COLUMN;
            self.across = self.across.min(x).max(x + COLUMN - self.width());
        }
        self.settle();
    }
    /// After Back, a new folder or a paste: the first chosen file is in sight.
    pub fn reveal_chosen(&mut self) {
        if let Some(i) = self.pane().lead {
            self.reveal(self.focus, i);
        }
    }

    fn sides_at(&self) -> Vec<Rect> {
        let mut y = TOP;
        self.sides.iter().enumerate().map(|(i, s)| {
            let h = if s.path.is_some() { 32. } else { 19. };
            if s.path.is_none() && i > 0 {
                y += 13.;
            }
            y += h;
            rect(18., y - h, SPLIT - 28., h)
        }).collect()
    }
    fn styles(&self) -> Rect {
        rect(self.size.0 - 174., 8., 111., 36.)
    }
    fn action(&self) -> Rect {
        rect(self.size.0 - 45., 8., 37., 36.)
    }
    fn steps(&self) -> Vec<(PathBuf, String)> {
        let mut all: Vec<_> = self.path().ancestors().map(|p| (p.to_path_buf(), title(p))).collect();
        all.reverse();
        if let Some(e) = self.entry() {
            all.push((self.path().join(&e.name), e.shown.clone()));
        }
        all
    }
    /// The steps of the path bar: an icon of 16, the name, and the arrow to the next.
    fn steps_at(&self) -> Vec<(Rect, PathBuf, String)> {
        let y = self.bottom();
        let mut x = SPLIT + 6. + 5.;
        self.steps().into_iter().map(|(p, t)| {
            let w = 16. + 3. + draw::width(&t, 11., "");
            x += w + 18.;
            (rect(x - w - 18., y, w, BAR), p, t)
        }).collect()
    }
    /// Left and right end of a column of the list.
    fn column(&self, i: usize) -> (f64, f64) {
        let rest: f64 = self.widths[1..].iter().sum();
        let name = (self.width() - 10. - rest - 16.).max(COLUMNS[0].3);
        let mut x = SPLIT + 10.;
        for w in std::iter::once(name).chain(self.widths[1..].iter().copied()).take(i) {
            x += w;
        }
        (x, x + if i == 0 { name } else { self.widths[i] })
    }
    /// Where the name of a file is written, for drawing and for editing.
    fn name_at(&self, pane: usize, i: usize) -> Rect {
        let r = self.placed(pane, i);
        match self.style {
            Style::Icons => rect(r.x, r.y + 74., r.w, 17.),
            Style::List => rect(SPLIT + 45., r.y, self.column(0).1 - SPLIT - 45. - 5., ROW),
            Style::Columns => rect(r.x + 35., r.y, r.w - 35. - 24., COLUMN_ROW),
        }
    }
    fn knob_at(&self, pane: usize) -> Option<Rect> {
        let (r, full) = (self.room(pane), self.full(pane));
        (full > r.h).then(|| {
            // NSScroller: 3 from the ends, never shorter than 20
            let track = r.h - 6.;
            let h = (track * r.h / full).max(20.);
            rect(r.x + r.w - 17., r.y + 3. + (track - h) * self.panes[pane].scroll / (full - r.h), 17., h)
        })
    }
    fn sheet(&self, q: &Question) -> (Rect, Vec<Rect>, f64) {
        let title = controls::label_height(&q.title, 13., "Bold", 220.);
        let text = controls::label_height(&q.text, 13., "", 220.);
        let top = 30. + title + text + 20. + if q.all.is_some() { 24. } else { 0. };
        let n = q.buttons.len();
        // Two buttons are beside each other, more below each other
        let rows = if n <= 2 { 1 } else { n };
        let h = top + rows as f64 * 36. + 8.;
        let r = rect(((self.size.0 - 260.) / 2.).round(), ((self.size.1 - h) / 2.).round().max(TOP), 260., h);
        let buttons = (0..n).map(|i| match n {
            1 => rect(r.x + 20., r.y + top, 220., 28.),
            2 => rect(r.x + 20. + (1 - i) as f64 * 114., r.y + top, 106., 28.),
            _ => rect(r.x + 20., r.y + top + i as f64 * 36., 220., 28.),
        }).collect();
        (r, buttons, title)
    }

    pub fn at(&self, p: (f64, f64)) -> Option<Hit> {
        if let Some(q) = &self.question {
            let (r, buttons, _) = self.sheet(q);
            if q.all.is_some() && buttons.first().is_some_and(|b| rect(r.x + 20., b.y - 28., 220., 20.).has(p)) {
                return Some(Hit::All);
            }
            return Some(buttons.iter().position(|b| b.has(p)).map_or(Hit::Sheet, Hit::Answer));
        }
        let (w, h) = self.size;
        if !rect(0., 0., w, h).has(p) {
            return None;
        }
        if p.0 < SPLIT {
            for (i, hit) in [Hit::Close, Hit::Minimize, Hit::Zoom].into_iter().enumerate() {
                if rect(19. + 23. * i as f64, 19., 14., 14.).has(p) {
                    return Some(hit);
                }
            }
            if p.1 < TOP {
                return Some(Hit::Toolbar);
            }
            let sides = self.sides_at();
            return Some(sides.iter().position(|r| r.has(p)).filter(|i| self.sides[*i].path.is_some()).map_or(Hit::Sidebar, Hit::Side));
        }
        if p.1 < TOP {
            let back = rect(SPLIT + 8., 8., 73., 36.);
            return Some(if back.has(p) {
                if p.0 < back.x + 36.5 { Hit::Back } else { Hit::Forward }
            } else if self.styles().has(p) {
                Hit::Style(((p.0 - self.styles().x) / 37.) as usize)
            } else if self.action().has(p) {
                Hit::Action
            } else {
                Hit::Toolbar
            });
        }
        if self.work.is_some() && rect(w - 32., h - BAR, 28., BAR).has(p) {
            return Some(Hit::Stop);
        }
        if p.1 >= self.bottom() {
            if self.path_bar && p.1 < self.bottom() + BAR {
                return Some(self.steps_at().iter().position(|s| s.0.has(p)).map_or(Hit::Bars, Hit::Path));
            }
            return Some(Hit::Bars);
        }
        let pane = if self.style == Style::Columns { ((p.0 - SPLIT + self.across) / COLUMN) as usize } else { 0 };
        if pane >= self.panes.len() {
            return Some(Hit::Nothing(self.panes.len() - 1));
        }
        if self.style == Style::List && p.1 < TOP + HEADER {
            for i in 0..4 {
                let (a, b) = self.column(i);
                if i < 3 && (p.0 - b).abs() <= 4. {
                    return Some(Hit::Divider(i));
                }
                if p.0 >= a && p.0 < b {
                    return Some(Hit::Header(i));
                }
            }
            return Some(Hit::Header(3));
        }
        if self.scrolled.is_some() && self.knob_at(pane).is_some_and(|k| k.has(p)) {
            return Some(Hit::Knob);
        }
        self.seen(pane).find_map(|i| {
            let r = self.placed(pane, i);
            if !r.has(p) {
                return None;
            }
            let name = self.name_at(pane, i);
            let e = &self.panes[pane].entries[i];
            match self.style {
                Style::Icons => {
                    let icon = rect(r.x + 20., r.y, 72., 72.).has(p);
                    let half = lines(&e.shown, CELL).iter().map(|l| draw::width(l, 12., "")).fold(0., f64::max) / 2. + 4.;
                    let on = (p.0 - name.x - name.w / 2.).abs() <= half && p.1 >= name.y && p.1 < name.y + 16. * lines(&e.shown, CELL).len() as f64;
                    (icon || on).then_some(Hit::Item(pane, i, on))
                }
                _ => Some(Hit::Item(pane, i, p.0 >= name.x && p.0 < name.x + draw::width(&e.shown, 13., "").min(name.w))),
            }
        }).or(Some(Hit::Nothing(pane)))
    }

    // ---- dragging files ----

    /// Whether the pointer takes files with it now.
    pub fn takes(&mut self, p: (f64, f64)) -> Option<Effect> {
        let (Some(from), Some(Hit::Item(pane, i, _))) = (self.grip, self.pressed) else { return None };
        if self.editing.is_some() || self.in_trash() || (p.0 - from.0).hypot(p.1 - from.1) < GRIP || !self.panes.get(pane)?.chosen.contains(&i) {
            return None;
        }
        (self.grip, self.pressed, self.editing_soon) = (None, None, None);
        self.carried = self.chosen();
        (!self.carried.is_empty()).then_some(Effect::Carry(pane))
    }
    /// How large the picture in the hand is, where the pointer has it, and which files are in it: those that can be seen, as they lie.
    pub fn in_hand(&self, pane: usize) -> ((f64, f64), (f64, f64), Vec<usize>) {
        let room = self.room(pane);
        let all: Vec<usize> = self.seen(pane).filter(|i| self.panes[pane].chosen.contains(i)).collect();
        let places = all.iter().map(|i| self.placed(pane, *i));
        let (x, y, r, b) = places.fold((f64::MAX, f64::MAX, 0_f64, 0_f64), |a, p| (a.0.min(p.x), a.1.min(p.y), a.2.max(p.x + p.w), a.3.max(p.y + p.h)));
        let r = r.min(room.x + room.w);
        ((r - x, b - y), (self.at.0 - x, self.at.1 - y), all)
    }
    pub fn paint_hand(&mut self, c: &Context, pane: usize, all: &[usize]) {
        let places: Vec<Rect> = all.iter().map(|i| self.placed(pane, *i)).collect();
        let (x, y) = places.iter().fold((f64::MAX, f64::MAX), |a, p| (a.0.min(p.x), a.1.min(p.y)));
        c.translate(-x, -y);
        for (i, r) in all.iter().zip(places) {
            let (e, name) = (self.panes[pane].entries[*i].clone(), self.name_at(pane, *i));
            let pill = |c: &Context, text: &str, size: f64, left: f64, line: f64| {
                draw::fill(c, rect(left - 4., line - size - 1., draw::width(text, size, "") + 8., size + 5.), 5., self.look.accent());
                draw::text(c, text, size, "", (left, line), None, (1., 1., 1., 1.));
            };
            if self.style == Style::Icons {
                for (n, line) in lines(&e.shown, CELL).iter().enumerate() {
                    pill(c, line, 12., name.x + name.w / 2. - draw::width(line, 12., "") / 2., name.y + 16. * n as f64 + 13.);
                }
                self.icon(c, &e, rect(r.x + 24., r.y + 4., ICON, ICON));
            } else {
                pill(c, &middle(&e.shown, name.w, 13.), 13., name.x, r.y + r.h / 2. + 4.5);
                self.icon(c, &e, rect(r.x + if self.style == Style::List { 26. } else { 16. }, r.y + 2., 16., 16.));
            }
        }
    }
    /// The folder under the pointer, for things that are let go there.
    fn folder_at(&self, hit: Hit) -> Option<PathBuf> {
        Some(match hit {
            Hit::Item(pane, i, _) => {
                let p = &self.panes[pane];
                let e = p.entries.get(i)?;
                if e.folder { p.path.join(&e.name) } else { p.path.clone() }
            }
            Hit::Nothing(pane) => self.panes[pane].path.clone(),
            Hit::Side(i) => self.sides[i].path.clone()?,
            Hit::Path(i) => self.steps_at().into_iter().nth(i).map(|s| s.1).filter(|p| p.is_dir())?,
            _ => return None,
        })
    }
    /// The folder for what is dragged over this place. None: it can't go there.
    pub fn over(&mut self, p: Option<(f64, f64)>) -> Option<PathBuf> {
        let hit = p.and_then(|p| self.at(p)).filter(|_| self.question.is_none());
        let to = hit.and_then(|h| Some((h, self.folder_at(h)?)));
        // Not into itself, nor where it is already, unless that makes a copy
        let to = to.filter(|(_, d)| {
            !self.carried.iter().any(|c| d.starts_with(c)) && (self.held & OPTION != 0 || self.carried.is_empty() || !self.carried.iter().all(|c| c.parent() == Some(d)))
        });
        self.target = to.as_ref().map(|t| match t.0 {
            Hit::Item(pane, i, _) if !self.panes[pane].entries[i].folder => Hit::Nothing(pane),
            h => h,
        });
        to.map(|t| t.1)
    }

    // ---- the pointer ----

    /// True if it has to be drawn again.
    pub fn point(&mut self, p: Option<(f64, f64)>) -> bool {
        let Some(p) = p else { return self.hover.take().is_some() };
        self.at = p;
        if let Some((column, x, was)) = self.pulling {
            // The line is at the right of its column. The name takes what is left, so its line changes the next one.
            let (c, by) = if column == 0 { (1, x - p.0) } else { (column, p.0 - x) };
            self.widths[c] = (was + by).clamp(COLUMNS[c].3, COLUMNS[c].4);
            return true;
        }
        if let Some(grip) = self.knob {
            let (pane, r) = (self.under(), self.room(self.under()));
            if let Some(k) = self.knob_at(pane) {
                let room = (r.h - 6. - k.h).max(1.);
                self.panes[pane].scroll = (p.1 - grip - r.y - 3.) / room * (self.full(pane) - r.h);
                self.scrolled = Some(Instant::now());
                self.settle();
            }
            return true;
        }
        if self.band.is_some() {
            self.stretch();
            return true;
        }
        if let (Some((pane, i)), Some(Hit::Item(..))) = (self.editing.as_ref().map(|e| (e.0, e.1)), self.pressed) {
            let r = Self::field_at(self.style, self.name_at(pane, i));
            return self.editing.as_mut().is_some_and(|e| e.2.drag(r, p.0));
        }
        let new = self.at(p);
        std::mem::replace(&mut self.hover, new) != new
    }
    fn under(&self) -> usize {
        if self.style == Style::Columns { self.focus } else { 0 }
    }
    /// The rectangle around files as far as the pointer is now, also while it scrolls.
    fn stretch(&mut self) {
        let Some((from, before)) = self.band.clone() else { return };
        let pane = self.under();
        let to = (self.at.0, self.at.1 + self.panes[pane].scroll);
        let r = rect(from.0.min(to.0), from.1.min(to.1), (from.0 - to.0).abs(), (from.1 - to.1).abs());
        let inside: BTreeSet<usize> = (0..self.panes[pane].entries.len()).filter(|i| {
            let c = self.cell(pane, *i);
            let c = if self.style == Style::Icons { rect(c.x + 20., c.y, 72., 91.) } else { c };
            r.x < c.x + c.w && c.x < r.x + r.w && r.y < c.y + c.h && c.y < r.y + r.h
        }).collect();
        // With Command or Shift, those that were chosen change to the opposite
        self.panes[pane].chosen = before.symmetric_difference(&inside).copied().collect();
        self.panes[pane].lead = inside.first().copied();
        self.panes[pane].anchor = self.panes[pane].lead;
    }

    pub fn press(&mut self, p: (f64, f64), clicks: u32) -> Vec<Effect> {
        self.at = p;
        self.editing_soon = None;
        self.grip = Some(p);
        let hit = self.at(p);
        (self.pressed, self.hover) = (hit, hit);
        let Some(hit) = hit else { return vec![] };
        if let Some((pane, i, _)) = &self.editing {
            let r = Self::field_at(self.style, self.name_at(*pane, *i));
            if r.has(p) {
                let extend = self.held & SHIFT != 0;
                self.pressed = Some(Hit::Item(*pane, *i, true));
                if let Some(e) = &mut self.editing {
                    e.2.press(r, p.0, clicks, extend);
                }
                return vec![];
            }
            if !matches!(hit, Hit::Answer(_) | Hit::Sheet | Hit::All) {
                let done = self.finish_editing();
                if !done.is_empty() {
                    return done;
                }
            }
        }
        match hit {
            Hit::Item(pane, i, on_name) => {
                self.focus = pane;
                let p = &mut self.panes[pane];
                if self.held & SHIFT != 0 && p.anchor.is_some() && self.style != Style::Icons {
                    let a = p.anchor.unwrap_or(i);
                    (p.chosen, p.lead) = ((a.min(i)..=a.max(i)).collect(), Some(i));
                } else if self.held & (SHIFT | COMMAND) != 0 {
                    if !p.chosen.remove(&i) {
                        p.chosen.insert(i);
                    }
                    (p.lead, p.anchor) = (Some(i), Some(i));
                } else if clicks >= 2 {
                    p.choose(i);
                    return if clicks == 2 { vec![Effect::Command(Command::Open)] } else { vec![] };
                } else if !p.chosen.contains(&i) {
                    p.choose(i);
                } else if on_name && p.chosen.len() == 1 && self.active {
                    self.editing_soon = Some((pane, i, Instant::now()));
                }
                return self.follow(pane);
            }
            Hit::Nothing(pane) => {
                self.focus = pane;
                let add = self.held & (SHIFT | COMMAND) != 0;
                if !add {
                    self.panes[pane].clear();
                }
                if self.style != Style::Columns {
                    self.band = Some(((p.0, p.1 + self.panes[pane].scroll), self.panes[pane].chosen.clone()));
                }
                return self.follow(pane);
            }
            Hit::Divider(i) => self.pulling = Some((i, p.0, self.widths[i.max(1)])),
            Hit::Knob => self.knob = self.knob_at(self.under()).map(|k| p.1 - k.y),
            Hit::Path(i) if clicks == 2 => {
                if let Some(s) = self.steps_at().into_iter().nth(i).filter(|s| s.1.is_dir()) {
                    return vec![Effect::Command(Command::Go(s.1))];
                }
            }
            Hit::Action => {
                self.pressed = None;
                let r = self.action();
                return vec![Effect::Popup(self.file_menu(), (r.x, r.y + r.h + 4.))];
            }
            _ => {}
        }
        vec![]
    }
    /// In columns a chosen folder opens at the right.
    fn follow(&mut self, pane: usize) -> Vec<Effect> {
        if self.style != Style::Columns {
            return vec![];
        }
        let p = &self.panes[pane];
        let next = if p.chosen.len() == 1 { p.lead.and_then(|l| p.entries.get(l)).filter(|e| e.folder).map(|e| p.path.join(&e.name)) } else { None };
        if self.panes.get(pane + 1).map(|n| &n.path) == next.as_ref() && self.panes.len() <= pane + 2 {
            return vec![];
        }
        self.panes.truncate(pane + 1);
        self.panes.extend(next.as_deref().map(Pane::new));
        let end = self.panes.len() as f64 * COLUMN;
        self.across = self.across.max(end - self.width());
        self.settle();
        vec![Effect::Read]
    }

    pub fn release(&mut self, p: (f64, f64)) -> Vec<Effect> {
        let pressed = self.pressed.take();
        self.grip = None;
        (self.pulling, self.knob, self.band) = (None, None, None);
        if let Some(e) = &mut self.editing {
            e.2.release();
        }
        let hit = self.at(p);
        self.hover = hit;
        if hit != pressed {
            self.editing_soon = None;
            return vec![];
        }
        match hit {
            Some(Hit::Close) => vec![Effect::Command(Command::Close)],
            Some(Hit::Minimize) => vec![Effect::Minimize],
            Some(Hit::Zoom) => vec![Effect::Zoom],
            Some(Hit::Back) => self.back(false),
            Some(Hit::Forward) => self.back(true),
            Some(Hit::Style(n)) => self.set_style([Style::Icons, Style::List, Style::Columns][n.min(2)]),
            Some(Hit::Side(i)) => self.sides[i].path.clone().map_or(vec![], |p| vec![Effect::Command(Command::Go(p))]),
            Some(Hit::Header(i)) => {
                self.sort_by(COLUMNS[i].1);
                vec![]
            }
            Some(Hit::Answer(n)) => vec![Effect::Answer(n)],
            Some(Hit::Stop) => vec![Effect::Stop],
            Some(Hit::All) => {
                if let Some(all) = self.question.as_mut().and_then(|q| q.all.as_mut()) {
                    *all = !*all;
                }
                vec![]
            }
            Some(Hit::Item(pane, i, _)) if self.held & (SHIFT | COMMAND) == 0 && self.panes[pane].chosen.len() > 1 => {
                self.panes[pane].choose(i);
                self.follow(pane)
            }
            _ => vec![],
        }
    }
    /// The right button.
    pub fn menu(&mut self, p: (f64, f64)) -> Vec<Effect> {
        let mut all = self.finish_editing();
        self.at = p;
        let items = match self.at(p) {
            Some(Hit::Item(pane, i, _)) => {
                self.focus = pane;
                if !self.panes[pane].chosen.contains(&i) {
                    self.panes[pane].choose(i);
                    all.extend(self.follow(pane));
                }
                self.file_menu()
            }
            Some(Hit::Nothing(pane)) => {
                self.focus = pane;
                self.panes[pane].clear();
                all.extend(self.follow(pane));
                self.folder_menu()
            }
            _ => return all,
        };
        all.push(Effect::Popup(items, p));
        all
    }
    pub fn wheel(&mut self, p: (f64, f64), by: f64) -> bool {
        if p.0 < SPLIT || self.question.is_some() {
            return false;
        }
        let pane = if self.style == Style::Columns { ((p.0 - SPLIT + self.across) / COLUMN) as usize } else { 0 };
        let Some(was) = self.panes.get(pane).map(|p| p.scroll) else { return false };
        self.panes[pane].scroll += by;
        self.settle();
        if self.panes[pane].scroll == was {
            return false;
        }
        self.scrolled = Some(Instant::now());
        self.stretch();
        true
    }
    pub fn sideways(&mut self, by: f64) -> bool {
        let was = self.across;
        self.across += by;
        self.end_columns();
        was != self.across
    }

    // ---- names ----

    fn field_at(style: Style, name: Rect) -> Rect {
        match style {
            Style::Icons => rect(name.x - 4., name.y - 3., name.w + 8., 22.),
            _ => rect(name.x - 6., name.y + (name.h - 20.) / 2., name.w + 8., 20.),
        }
    }
    pub fn edit(&mut self) {
        let pane = self.focus;
        let p = &self.panes[pane];
        let Some(i) = p.lead.filter(|_| p.chosen.len() == 1) else { return };
        let Some(e) = p.entries.get(i) else { return };
        // A name that isn't text can't be typed again without losing it
        if e.name.to_str() != Some(e.shown.as_str()) {
            return;
        }
        let mut field = Field::new(&e.shown, false);
        let stem = if e.folder { e.shown.len() } else { e.shown.rfind('.').filter(|d| *d > 0).unwrap_or(e.shown.len()) };
        field.select_first(stem);
        self.reveal(pane, i);
        self.editing = Some((pane, i, field));
    }
    pub fn stop_editing(&mut self) {
        (self.editing, self.editing_soon) = (None, None);
    }
    pub fn finish_editing(&mut self) -> Vec<Effect> {
        let Some((pane, i, field)) = self.editing.take() else { return vec![] };
        let Some(e) = self.panes.get(pane).and_then(|p| p.entries.get(i)) else { return vec![] };
        if field.text().is_empty() || field.text() == e.shown {
            return vec![];
        }
        vec![Effect::Name(self.panes[pane].path.join(&e.name), field.text().into())]
    }
    pub fn paste(&mut self, text: &str) {
        if let Some(e) = &mut self.editing {
            e.2.paste(text);
        }
    }

    // ---- keys ----

    pub fn key(&mut self, k: &Pressed, wish: &mut Wish) -> Vec<Effect> {
        self.editing_soon = None;
        if let Some(q) = &self.question {
            let last = q.buttons.len() - 1;
            return match k.key {
                Key::Return => vec![Effect::Answer(0)],
                Key::Escape => vec![Effect::Answer(last)],
                _ => vec![],
            };
        }
        if let Some(e) = &mut self.editing {
            match k.key {
                Key::Return | Key::Tab => return self.finish_editing(),
                Key::Escape => self.stop_editing(),
                _ => _ = e.2.key(k, wish),
            }
            return vec![];
        }
        if let Some(c) = self.shortcut(k) {
            return vec![Effect::Command(c)];
        }
        if k.down & COMMAND != 0 {
            return vec![];
        }
        let (pane, extend) = (self.focus, k.down & SHIFT != 0);
        let n = self.pane().entries.len();
        let each = if self.style == Style::Icons { self.grid().0 } else { 1 };
        let lead = self.pane().lead;
        let to = match (&k.key, lead) {
            (Key::Return, _) => return vec![Effect::Command(Command::Rename)],
            (Key::Left, _) if self.style == Style::Columns => {
                if pane == 0 {
                    return vec![];
                }
                self.focus = pane - 1;
                self.panes.truncate(pane + 1);
                self.panes[pane].clear();
                self.reveal_chosen();
                return vec![Effect::Read];
            }
            (Key::Right, _) if self.style == Style::Columns => {
                if pane + 1 >= self.panes.len() || self.panes[pane + 1].entries.is_empty() {
                    return vec![];
                }
                self.focus = pane + 1;
                self.panes[pane + 1].choose(0);
                0
            }
            (Key::Down | Key::Up | Key::Left | Key::Right, None) if n > 0 => if matches!(k.key, Key::Up) { n - 1 } else { 0 },
            (Key::Down, Some(l)) if l + each < n => l + each,
            (Key::Up, Some(l)) if l >= each => l - each,
            (Key::Right, Some(l)) if self.style == Style::Icons && l + 1 < n => l + 1,
            (Key::Left, Some(l)) if self.style == Style::Icons && l > 0 => l - 1,
            (Key::Home, _) => {
                self.panes[pane].scroll = 0.;
                return vec![];
            }
            (Key::End, _) => {
                self.panes[pane].scroll = f64::MAX;
                self.settle();
                return vec![];
            }
            (Key::Text(t), _) if !t.trim().is_empty() || !self.typed.0.is_empty() => return self.type_name(t),
            _ => return vec![],
        };
        let pane = self.focus;
        let p = &mut self.panes[pane];
        if extend && let Some(a) = p.anchor {
            (p.chosen, p.lead) = ((a.min(to)..=a.max(to)).collect(), Some(to));
        } else {
            p.choose(to);
        }
        self.reveal(pane, to);
        self.follow(pane)
    }
    /// Letters choose the first file that begins with them, or the one after where it would be.
    fn type_name(&mut self, t: &str) -> Vec<Effect> {
        if self.typed.1.is_none_or(|w| w.elapsed() > TYPING) {
            self.typed.0.clear();
        }
        self.typed.0 += &t.to_lowercase();
        self.typed.1 = Some(Instant::now());
        let (pane, want) = (self.focus, self.typed.0.clone());
        let names: Vec<String> = self.pane().entries.iter().map(|e| e.shown.to_lowercase()).collect();
        let next = names.iter().position(|n| n.starts_with(&want))
            .or_else(|| names.iter().enumerate().filter(|(_, n)| **n > want).min_by(|a, b| a.1.cmp(b.1)).map(|(i, _)| i))
            .or(names.len().checked_sub(1));
        let Some(i) = next else { return vec![] };
        self.panes[pane].choose(i);
        self.reveal(pane, i);
        self.follow(pane)
    }
    pub fn select_all(&mut self, all: bool) {
        let p = &mut self.panes[self.focus];
        if all && !p.entries.is_empty() {
            (p.chosen, p.lead, p.anchor) = ((0..p.entries.len()).collect(), Some(0), Some(0));
        } else {
            p.clear();
        }
    }

    // ---- menus ----

    pub fn in_trash(&self) -> bool {
        let p = self.path();
        p.starts_with(crate::apps::data_home().join("Trash")) || p.ancestors().any(|a| crate::trash::disk_of(a).is_some())
    }
    /// For what is chosen, in the order of the Finder's own table.
    pub fn file_menu(&self) -> Vec<Option<Item>> {
        let n = self.pane().chosen.len();
        if n == 0 {
            return self.folder_menu();
        }
        let item = |label: &str, key, c| Some(Item { label: label.into(), key, command: Some(c), ..Item::default() });
        let mut all = vec![];
        if self.in_trash() {
            return vec![item("Put Back", "", Command::PutBack), None, item("Copy", "", Command::Copy), None, item("Empty Trash", "", Command::EmptyTrash)];
        }
        if n > 1 {
            all.push(item(&format!("New Folder with Selection ({n} Items)"), "", Command::FolderWithSelection));
        }
        all.push(item("Open", "", Command::Open));
        let chosen: Vec<&Entry> = self.pane().chosen.iter().filter_map(|i| self.pane().entries.get(*i)).collect();
        // For files of one kind. The default app is first, with a line under it
        if let Some(e) = chosen.first().filter(|e| !e.folder && chosen.iter().all(|o| o.mime == e.mime)) {
            let mut with = vec![];
            for o in super::openers::of(&e.mime).iter() {
                let note = if o.first { " (default)" } else { "" };
                with.push(Some(Item { label: o.name.clone(), note, icon: o.icon.clone(), command: Some(Command::OpenWith(o.file.clone())), ..Item::default() }));
                if o.first {
                    with.push(None);
                }
            }
            if with.last() == Some(&None) {
                with.pop();
            }
            if !with.is_empty() {
                all.push(Some(Item { label: "Open With".into(), sub: with, ..Item::default() }));
            }
        }
        all.extend([None, item("Move to Trash", "", Command::Trash), None, item("Get Info", "", Command::Info)]);
        if n == 1 {
            all.push(item("Rename", "", Command::Rename));
        }
        all.extend([item("Duplicate", "", Command::Duplicate), None, item("Copy", "", Command::Copy)]);
        all.push(item(&if n == 1 { format!("Copy “{}” as Pathname", self.entry().map_or("", |e| &e.shown)) } else { format!("Copy {n} Items as Pathnames") }, "", Command::CopyPath));
        all
    }
    pub fn folder_menu(&self) -> Vec<Option<Item>> {
        let item = |label: &str, c| Some(Item { label: label.into(), command: Some(c), ..Item::default() });
        let mark = |label: &str, on, c| Some(Item { label: label.into(), on, command: Some(c), ..Item::default() });
        let mut all = if self.in_trash() { vec![item("Empty Trash", Command::EmptyTrash), None] } else { vec![item("New Folder", Command::NewFolder), item("Paste", Command::Paste), None, item("Get Info", Command::Info), None] };
        all.push(Some(Item { label: "View".into(), sub: [("as Icons", Style::Icons), ("as List", Style::List), ("as Columns", Style::Columns)].map(|(l, s)| mark(l, self.style == s, Command::Style(s))).into(), ..Item::default() }));
        if self.style != Style::Columns {
            let by = [("Name", Sort::Name), ("Kind", Sort::Kind), ("Date Modified", Sort::Modified), ("Size", Sort::Size)];
            all.push(Some(Item { label: "Sort By".into(), sub: by.map(|(l, s)| mark(l, self.sort.0 == s, Command::Sort(s))).into(), ..Item::default() }));
        }
        all
    }

    /// The place of the sidebar with this symbol.
    fn side(&self, icon: &str) -> Option<Command> {
        self.sides.iter().find(|s| s.icon == icon).and_then(|s| Some(Command::Go(s.path.clone()?)))
    }
    /// For the menu bar. What we don't have yet is left out.
    pub fn menu_bar(&self, (undo, redo): (bool, bool)) -> Vec<Option<Item>> {
        let (n, trash, busy) = (self.pane().chosen.len(), self.in_trash(), self.question.is_some() || self.editing.is_some());
        let when = |on: bool, label: &str, key, c| Some(Item { label: label.into(), key, command: (on && !busy).then_some(c), ..Item::default() });
        let mark = |on, label: &str, key, c| Some(Item { label: label.into(), key, on, command: (!busy).then_some(c), ..Item::default() });
        let title = |label: &str, sub| Some(Item { label: label.into(), sub, ..Item::default() });
        let some = n > 0;
        let goes = |label: &str, key, c: Option<Command>| Some(Item { label: label.into(), key, command: c.filter(|_| !busy), ..Item::default() });
        let sort = [("Name", "Control+Alt+Super+1", Sort::Name), ("Kind", "Control+Alt+Super+2", Sort::Kind), ("Date Modified", "Control+Alt+Super+5", Sort::Modified), ("Size", "Control+Alt+Super+6", Sort::Size)];
        vec![
            title("File", vec![
                when(true, "New Finder Window", "Super+n", Command::NewWindow),
                when(!trash, "New Folder", "Shift+Super+n", Command::NewFolder),
                when(some && !trash, "New Folder with Selection", "Control+Super+n", Command::FolderWithSelection),
                when(some && !trash, "Open", "Super+o", Command::Open),
                when(true, "Close Window", "Super+w", Command::Close), None,
                when(true, "Get Info", "Super+i", Command::Info),
                when(n == 1 && !trash, "Rename", "", Command::Rename),
                when(some && !trash, "Duplicate", "Super+d", Command::Duplicate), None,
                if trash { when(some, "Put Back", "Super+BackSpace", Command::PutBack) } else { when(some, "Move to Trash", "Super+BackSpace", Command::Trash) },
                when(true, "Empty Trash…", "Shift+Super+BackSpace", Command::EmptyTrash),
            ]),
            title("Edit", vec![
                when(undo, "Undo", "Super+z", Command::Undo),
                when(redo, "Redo", "Shift+Super+z", Command::Redo), None,
                when(some, "Copy", "Super+c", Command::Copy),
                when(some, "Copy as Pathname", "Alt+Super+c", Command::CopyPath),
                when(!trash, "Paste", "Super+v", Command::Paste),
                when(!trash, "Move Items Here", "Alt+Super+v", Command::MoveHere),
                when(true, "Select All", "Super+a", Command::SelectAll),
                when(some, "Deselect All", "Alt+Super+a", Command::DeselectAll),
            ]),
            title("View", vec![
                mark(self.style == Style::Icons, "as Icons", "Super+1", Command::Style(Style::Icons)),
                mark(self.style == Style::List, "as List", "Super+2", Command::Style(Style::List)),
                mark(self.style == Style::Columns, "as Columns", "Super+3", Command::Style(Style::Columns)), None,
                title("Sort By", if self.style == Style::Columns { vec![] } else { sort.map(|(l, k, s)| mark(self.sort.0 == s, l, k, Command::Sort(s))).into() }), None,
                when(true, if self.path_bar { "Hide Path Bar" } else { "Show Path Bar" }, "Alt+Super+p", Command::PathBar),
                when(true, if self.status_bar { "Hide Status Bar" } else { "Show Status Bar" }, "Super+/", Command::StatusBar), None,
                // The Finder has no row for this, only the key: Shift, Command and the period
                when(true, if self.hidden { "Hide Hidden Files" } else { "Show Hidden Files" }, "Shift+Super+.", Command::Hidden),
            ]),
            title("Go", vec![
                when(self.can(false), "Back", "Super+[", Command::Back),
                when(self.can(true), "Forward", "Super+]", Command::Forward),
                when(self.path().parent().is_some(), "Enclosing Folder", "Super+Up", Command::Up), None,
                goes("Documents", "Shift+Super+o", self.side("fi-document")),
                goes("Desktop", "Shift+Super+d", self.side("fi-menubar-dock-rectangle")),
                goes("Downloads", "Alt+Super+l", self.side("fi-arrow-down-circle")),
                goes("Home", "Shift+Super+h", self.side("fi-house")),
                goes("Computer", "Shift+Super+c", self.side("fi-internaldrive")),
            ]),
            title("Window", vec![when(true, "Minimize", "Super+m", Command::Minimize), when(true, "Zoom", "", Command::Zoom)]),
        ]
    }

    // ---- drawing ----

    pub fn paint(&mut self, c: &Context) -> Option<Duration> {
        let look = self.look;
        self.settle();
        if let Some((pane, i, _)) = self.editing_soon.filter(|e| e.2.elapsed() >= DOUBLE) {
            self.editing_soon = None;
            if pane == self.focus && self.pane().chosen.len() == 1 && self.pane().chosen.contains(&i) {
                self.edit();
            }
        }
        let back = if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) };
        draw::colour(c, back);
        let _ = c.paint();
        let mut next = self.paint_files(c);
        if let Some((picture, there)) = self.before.take_if(|b| b.1.moves()) {
            let _ = c.set_source_surface(&picture, 0., 0.);
            let _ = c.paint_with_alpha(there.now());
            next = Some(Duration::ZERO);
            self.before = Some((picture, there));
        } else {
            self.before = None;
        }
        next = self.bars.iter().fold(next, |n, b| shorter(n, b.next()));
        let shade = cairo::LinearGradient::new(0., 0., 0., TOP);
        let moved = self.style == Style::Icons && self.panes[0].scroll > 0.;
        for (at, alpha) in [(0., 1.), (0.75, 0.9), (1., 0.)] {
            shade.add_color_stop_rgba(at, back.0, back.1, back.2, if moved { alpha } else { 1. });
        }
        c.rectangle(0., 0., self.size.0, TOP);
        if c.set_source(&shade).is_ok() {
            let _ = c.fill();
        }
        draw::fill(c, rect(0., 0., SPLIT, self.size.1), 0., back);
        if self.style == Style::List {
            self.paint_header(c);
        }
        self.paint_toolbar(c);
        self.paint_bars(c, back);
        self.paint_sidebar(c);
        if let Some(q) = &self.question {
            let (r, buttons, title) = self.sheet(q);
            glass(c, look, r, 26., true);
            controls::label(c, &q.title, 13., "Bold", (r.x + 20., r.y + 20.), 220., look.label());
            controls::label(c, &q.text, 13., "", (r.x + 20., r.y + 30. + title), 220., look.label());
            if let (Some(on), Some(b)) = (q.all, buttons.first()) {
                controls::checkbox(c, look, (r.x + 20., b.y - 26.), "Apply to All", on, controls::State::default(), true);
            }
            for (i, (b, name)) in buttons.into_iter().zip(&q.buttons).enumerate() {
                let down = self.pressed == Some(Hit::Answer(i)) && self.hover == self.pressed;
                if i == 0 && q.lossy {
                    let red = if look.dark { (1., 0.259, 0.271, 1.) } else { (1., 0.22, 0.235, 1.) };
                    draw::fill(c, b, 14., (red.0, red.1, red.2, if down { 0.4 } else { 0.25 }));
                    draw::centred(c, name, 13., "", b.x + b.w / 2., b.y + 19., b.w - 16., if look.dark { (0.941, 0.118, 0.078, 1.) } else { red });
                } else {
                    controls::capsule(c, look, b, name, i == 0, down);
                }
            }
        }
        if let Some((_, _, since)) = self.editing_soon {
            next = shorter(next, Some(DOUBLE.saturating_sub(since.elapsed())));
        }
        next
    }

    fn icon(&mut self, c: &Context, e: &Entry, at: Rect) {
        let name = icon_name(e, self.icons.as_ref());
        let Some(icons) = &self.icons else { return };
        let sizes = icons.get(&name);
        if sizes.is_empty() {
            if self.asked.insert(name.clone()) {
                self.wanted.push(name);
            }
            return;
        }
        let small = at.w * (1. - icons.scale(&name)) / 2.;
        draw::image(c, sizes, at.grown(-small), 1.);
        if e.link {
            // The Finder's badge is Apple's picture, which the import doesn't have; the same place, with the arrow of its symbol
            let s = (at.w * 0.34).max(7.);
            draw::fill(c, rect(at.x, at.y + at.h - s, s, s), s * 0.25, (1., 1., 1., 0.95));
            draw::centred(c, "↗", s * 0.8, "Bold", at.x + s / 2., at.y + at.h - s * 0.2, s * 2., (0., 0., 0., 0.75));
        }
    }

    fn paint_items(&mut self, c: &Context, pane: usize, which: std::ops::Range<usize>) {
        let look = self.look;
        let front = self.active && pane == self.focus;
        let now = super::clock::seconds(std::time::SystemTime::now());
        let on = |alpha: f64| (1., 1., 1., alpha);
        for i in which {
            let target = matches!(self.target, Some(Hit::Item(p, n, _)) if (p, n) == (pane, i));
            let (r, chosen) = (self.placed(pane, i), self.panes[pane].chosen.contains(&i) || target);
            let front = front || target;
            let e = self.panes[pane].entries[i].clone();
            let edited = self.editing.as_ref().is_some_and(|x| (x.0, x.1) == (pane, i));
            let ink = if chosen && front { on(1.) } else { look.label() };
            let name = self.name_at(pane, i);
            if self.style == Style::Icons {
                if chosen {
                    draw::fill(c, rect(r.x + 20., r.y, 72., 72.), 7., look.quaternary());
                }
                self.icon(c, &e, rect(r.x + 24., r.y + 4., ICON, ICON));
                if !edited {
                    let middle = name.x + name.w / 2.;
                    for (n, line) in lines(&e.shown, CELL).iter().enumerate() {
                        let (w, y) = (draw::width(line, 12., ""), name.y + 16. * n as f64);
                        if chosen {
                            draw::fill(c, rect((middle - w / 2. - 4.).round(), y, (w + 8.).round(), 17.), 5., grey_or(look, front));
                        }
                        draw::text(c, line, 12., "", (middle - w / 2., y + 13.), None, ink);
                    }
                }
                continue;
            }
            let row = rect(r.x + 10., r.y, r.w - 20., r.h);
            if chosen {
                draw::fill(c, row, 8., grey_or(look, front));
                if self.panes[pane].chosen.contains(&(i + 1)) {
                    draw::fill(c, rect(r.x + 16., r.y + r.h - 1., r.w - 32., 1.), 0., on(if front { 0.1 } else { 0.06 }));
                }
            }
            let line = r.y + r.h / 2. + 4.5;
            if self.style == Style::Columns {
                self.icon(c, &e, rect(r.x + 16., r.y + 2., 16., 16.));
                if !edited {
                    draw::text(c, &middle(&e.shown, name.w, 13.), 13., "", (name.x, line), None, ink);
                }
                if e.folder {
                    symbols::menu(c, "fi-chevron-forward", r.x + r.w - 19., r.y + r.h / 2., if chosen && front { on(1.) } else { look.secondary() });
                }
                continue;
            }
            let second = if chosen && front { on(0.8) } else { look.secondary() };
            self.icon(c, &e, rect(r.x + 26., r.y + 2., 16., 16.));
            if !edited {
                draw::text(c, &middle(&e.shown, name.w, 13.), 13., "", (name.x, line), None, ink);
            }
            let width = |t: &str| draw::width(t, 13., "");
            let (a, b) = self.column(1);
            draw::text(c, folder::fitting(&folder::dates(e.modified, now, self.day24), b - a - 10., width), 13., "", (a + 5., line), Some(b - a - 8.), second);
            let (a, b) = self.column(2);
            let size = if e.folder { "--".into() } else { folder::size(e.size) };
            draw::text(c, &size, 13., "", ((b - 5. - width(&size)).max(a + 5.), line), Some(b - a - 8.), second);
            let (a, b) = self.column(3);
            draw::text(c, folder::fitting(&e.kinds, b - a - 10., width), 13., "", (a + 5., line), Some(b - a - 8.), second);
        }
    }
    fn paint_pane(&mut self, c: &Context, pane: usize) -> Option<Duration> {
        let (look, room) = (self.look, self.room(pane));
        let seen = self.seen(pane);
        if self.style == Style::List {
            // Stripes go on where there are no files
            let first = ((self.panes[pane].scroll - LEAD) / ROW).floor().max(0.) as usize;
            for i in (first..first + (room.h / ROW) as usize + 2).filter(|i| i % 2 == 1) {
                let r = self.cell(pane, i).moved(0., -self.panes[pane].scroll);
                draw::fill(c, rect(r.x + 10., r.y, r.w - 20., r.h), 8., if look.dark { (1., 1., 1., 12. / 255.) } else { (246. / 255., 247. / 255., 247. / 255., 1.) });
            }
        }
        if self.panes[pane].change.as_ref().is_some_and(|m| !m.way.moves()) {
            self.panes[pane].change = None;
        }
        let slides = self.panes[pane].change.as_ref().map(|m| (m.at, m.way.now(), m.gone.clone()));
        // The room between the rows that move apart or together
        let gap = |s: &Self, at: usize, part: f64| {
            let r = s.cell(pane, at).moved(0., -s.panes[pane].scroll);
            let _ = c.save();
            c.rectangle(r.x, r.y, r.w, r.h * part);
            c.clip();
            r.h
        };
        if let Some((at, way, Some(entry))) = &slides {
            let height = gap(self, *at, 1. - way);
            c.translate(0., height * way);
            let (change, chosen) = (self.panes[pane].change.take(), std::mem::take(&mut self.panes[pane].chosen));
            self.panes[pane].entries.insert(*at, entry.clone());
            self.paint_items(c, pane, *at..at + 1);
            self.panes[pane].entries.remove(*at);
            (self.panes[pane].change, self.panes[pane].chosen) = (change, chosen);
            let _ = c.restore();
        }
        match slides {
            Some((at, way, None)) if seen.contains(&at) => {
                self.paint_items(c, pane, seen.start..at);
                gap(self, at, way);
                self.paint_items(c, pane, at..at + 1);
                let _ = c.restore();
                self.paint_items(c, pane, at + 1..seen.end);
            }
            _ => self.paint_items(c, pane, seen),
        }
        if let Some(why) = self.panes[pane].failed.clone() {
            draw::centred(c, &why, 13., "", room.x + room.w / 2., room.y + room.h / 2., room.w - 40., look.secondary());
        }
        let mut next = self.panes[pane].change.as_ref().and_then(|m| m.way.next());
        if let Some((p, i)) = self.editing.as_ref().map(|e| (e.0, e.1)).filter(|e| e.0 == pane) && i < self.panes[pane].entries.len() {
            let at = Self::field_at(self.style, self.name_at(p, i));
            draw::fill(c, at, 0., if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) });
            let active = self.active;
            next = shorter(next, self.editing.as_mut().and_then(|e| e.2.paint(c, look, at, active, false)));
        }
        if let Some((from, _)) = self.band.as_ref().filter(|_| pane == self.under()) {
            let to = (self.at.0, self.at.1);
            let from = (from.0, from.1 - self.panes[pane].scroll);
            let r = rect(from.0.min(to.0), from.1.min(to.1), (from.0 - to.0).abs(), (from.1 - to.1).abs());
            if r.w > 1. || r.h > 1. {
                draw::fill(c, r, 0., look.tertiary());
                c.save().ok();
                c.set_operator(cairo::Operator::Source);
                draw::fill(c, r.grown(-1.), 0., mixed(look));
                c.restore().ok();
                draw::fill(c, r.grown(-1.), 0., look.quaternary());
            }
        }
        if let Some(s) = self.scrolled.filter(|_| pane == self.under() || self.style == Style::Columns) {
            let left = SHOWN.saturating_sub(s.elapsed());
            if left.is_zero() && self.knob.is_none() {
                self.scrolled = None;
            } else if let Some(k) = self.knob_at(pane) {
                let (rim, ink) = if look.dark { ((0., 0., 0., 0.17), (1., 1., 1., 0.5)) } else { ((1., 1., 1., 0.1), (0.094, 0.094, 0.094, 0.576)) };
                draw::fill(c, rect(k.x + 4., k.y - 1., 8., k.h + 2.), 4., rim);
                draw::fill(c, rect(k.x + 5., k.y, 6., k.h), 3., ink);
                next = shorter(next, Some(left.max(Duration::from_millis(50))));
            }
        }
        next
    }

    fn paint_header(&self, c: &Context) {
        let look = self.look;
        draw::fill(c, rect(SPLIT, TOP, self.width(), HEADER), 0., if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) });
        for (i, col) in COLUMNS.iter().enumerate() {
            let (a, b) = self.column(i);
            let sorted = self.sort.0 == col.1;
            let x = if i == 0 { SPLIT + 45. } else { a + 5. };
            draw::text(c, col.0, 11., if sorted { "Semi-Bold" } else { "" }, (x, TOP + 17.5), Some(b - x - 20.), if sorted { look.label() } else { look.secondary() });
            if sorted {
                symbols::menu(c, if self.sort.1 { "chevron-up" } else { "chevron-down" }, b - 13., TOP + 13.5, look.secondary());
            }
            if i < 3 {
                draw::fill(c, rect(b - 1., TOP + 4., 1., 19.), 0., look.separator());
            }
        }
    }

    fn paint_toolbar(&self, c: &Context) {
        let look = self.look;
        let down = |h: Hit| self.pressed == Some(h) && self.hover == Some(h);
        let ink = |on: bool| if !on { look.tertiary() } else if look.dark { (1., 1., 1., 0.898) } else { (0., 0., 0., 0.698) };
        glass(c, look, rect(SPLIT + 8., 8., 73., 36.), 18., false);
        for (i, (hit, name)) in [(Hit::Back, "fi-chevron-backward"), (Hit::Forward, "fi-chevron-forward")].into_iter().enumerate() {
            let r = rect(SPLIT + 8. + 36.5 * i as f64, 8., 36.5, 36.);
            if down(hit) {
                draw::fill(c, r.grown(-3.), 15., look.quaternary());
            }
            symbols::menu(c, name, r.x + r.w / 2., 26., ink(self.can(i == 1)));
        }
        let styles = self.styles();
        glass(c, look, styles, 18., false);
        for (i, name) in ["fi-square-grid-2x2", "fi-list-bullet", "fi-rectangle-split-3x1"].into_iter().enumerate() {
            let r = rect(styles.x + 37. * i as f64, styles.y, 37., 36.);
            if self.style as usize == i || down(Hit::Style(i)) {
                draw::fill(c, r.grown(-3.), 15., look.quaternary());
            }
            symbols::menu(c, name, r.x + r.w / 2., 26., ink(true));
        }
        let r = self.action();
        glass(c, look, r, 18., false);
        symbols::menu(c, "fi-ellipsis", r.x + r.w / 2., 26., ink(true));
        let x = SPLIT + 8. + 83.;
        let title = if self.in_trash() { "Trash".into() } else { title(self.path()) };
        draw::text(c, &title, 15., "Semi-Bold", (x, 31.), Some(styles.x - x - 12.), if self.active { look.label() } else { look.secondary() });
    }

    /// What is in the panes, on the window's colour.
    fn paint_files(&mut self, c: &Context) -> Option<Duration> {
        let look = self.look;
        draw::colour(c, if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) });
        let _ = c.paint();
        let mut next = None;
        for pane in 0..self.panes.len() {
            let r = self.room(pane);
            if r.x + r.w < SPLIT || r.x > self.size.0 {
                continue;
            }
            let _ = c.save();
            // Icons go on under the toolbar and fade there
            c.rectangle(r.x.max(SPLIT), if self.style == Style::Icons { 0. } else { r.y }, r.w - (SPLIT - r.x).max(0.), r.y + r.h - if self.style == Style::Icons { 0. } else { r.y });
            c.clip();
            next = shorter(next, self.paint_pane(c, pane));
            let _ = c.restore();
            if self.style == Style::Columns {
                draw::fill(c, rect(r.x + r.w, TOP, 1., r.h), 0., look.separator());
            }
        }
        next
    }

    fn paint_bars(&mut self, c: &Context, back: Rgba) {
        let look = self.look;
        let bottom = self.bottom();
        if self.bars[0].now() > 0. {
            draw::fill(c, rect(SPLIT, bottom, self.width(), BAR), 0., back);
            draw::fill(c, rect(SPLIT, bottom, self.width(), 1.), 0., look.separator());
            let steps = self.steps_at();
            let last = steps.len().saturating_sub(1);
            for (i, (r, path, name)) in steps.into_iter().enumerate() {
                if let Some(e) = folder::entry(&path).or_else(|| root(&path)) {
                    self.icon(c, &e, rect(r.x, r.y + 6., 16., 16.));
                }
                draw::text(c, &name, 11., "", (r.x + 19., r.y + 18.), None, look.secondary());
                if i < last {
                    symbols::menu(c, "chevron", r.x + r.w + 9., r.y + 14., look.tertiary());
                }
            }
        }
        if self.bars[1].now() > 0. {
            let y = self.status();
            draw::fill(c, rect(SPLIT, y, self.width(), BAR), 0., back);
            draw::fill(c, rect(SPLIT, y, self.width(), 1.), 0., look.separator());
            let (all, n) = (self.pane().entries.len(), self.pane().chosen.len());
            let count = if n > 0 { format!("{n} of {all} selected") } else if all == 1 { "1 item".into() } else { format!("{all} items") };
            let text = if self.free.is_empty() { count } else { format!("{count}, {} available", self.free) };
            draw::centred(c, &text, 11., "", SPLIT + (self.width() - 10.) / 2., y + 18., self.width() - 20., look.secondary());
        }
        if let Some((text, part)) = &self.work {
            let y = self.size.1 - BAR;
            draw::fill(c, rect(SPLIT, y, self.width(), BAR), 0., back);
            draw::fill(c, rect(SPLIT, y, self.width(), 1.), 0., look.separator());
            draw::text(c, text, 11., "", (SPLIT + 14., y + 18.), Some(self.width() - 214.), look.secondary());
            symbols::menu(c, "fi-xmark-circle-fill", self.size.0 - 18., y + 14., look.secondary());
            let r = rect(self.size.0 - 188., y + 11., 150., 6.);
            draw::fill(c, r, 3., look.track());
            draw::fill(c, rect(r.x, r.y, (r.w * part.clamp(0., 1.)).max(6.), 6.), 3., look.accent());
        }
    }

    fn paint_sidebar(&self, c: &Context) {
        let look = self.look;
        glass(c, look, rect(8., 8., SPLIT - 8., self.size.1 - 16.), 18., true);
        let over = matches!(self.hover, Some(Hit::Close | Hit::Minimize | Hit::Zoom));
        for (i, (name, hit)) in [("close", Hit::Close), ("minimize", Hit::Minimize), ("zoom", Hit::Zoom)].into_iter().enumerate() {
            let state = if over && self.pressed == Some(hit) { "pressed" } else if over { "hovered" } else if self.active { "idle" } else { "inactive" };
            controls::window_button(c, look, name, state, (19. + 23. * i as f64, 19.));
        }
        let trash = self.in_trash();
        let end = self.size.1 - 8.;
        // The longest place that holds this folder
        let here = self.sides.iter().enumerate().filter(|(_, s)| s.path.as_deref() == Some(self.path()) || (trash && s.icon == "fi-trash")).map(|(i, _)| i).next();
        for (i, (s, r)) in self.sides.iter().zip(self.sides_at()).enumerate() {
            if r.y + r.h > end {
                break;
            }
            let y = r.y + r.h / 2.;
            if s.path.is_none() {
                draw::text(c, &s.title, 13., "", (22., y + 4.5), Some(SPLIT - 44.), look.secondary());
                continue;
            }
            if here == Some(i) || self.pressed == Some(Hit::Side(i)) || self.target == Some(Hit::Side(i)) {
                draw::fill(c, r, 8., look.quaternary());
            }
            symbols::menu(c, s.icon, 38., y, if here == Some(i) && self.active { look.accent() } else { look.label() });
            draw::text(c, &s.title, 13., "", (52., y + 4.5), Some(SPLIT - 72.), look.label());
        }
    }
}

/// The time in which a second click makes a double one, as in window.rs.
pub const DOUBLE: Duration = Duration::from_millis(500);

fn shorter(a: Option<Duration>, b: Option<Duration>) -> Option<Duration> {
    match (a, b) {
        (Some(a), Some(b)) => Some(a.min(b)),
        (a, b) => a.or(b),
    }
}
/// Behind a chosen row: the accent, or grey when the keys go elsewhere.
fn grey_or(look: Look, front: bool) -> Rgba {
    let v = if look.dark { 88. } else { 227. } / 255.;
    if front { look.chosen() } else { (v, v, v, 1.) }
}
fn mixed(look: Look) -> Rgba {
    if look.dark { (0.1176, 0.1176, 0.1176, 0.) } else { (1., 1., 1., 0.) }
}

/// A folder's name for people.
pub fn title(p: &Path) -> String {
    p.file_name().map_or_else(disk_name, super::files::shown)
}
/// What the disk of the system is called: the computer has no better name for it.
fn disk_name() -> String {
    "Computer".into()
}
fn root(p: &Path) -> Option<Entry> {
    folder::entry(&p.join("home")).filter(|_| p.parent().is_none())
}

pub fn icon_name(e: &Entry, icons: Option<&Icons>) -> String {
    let own = e.mime.replace('/', "-");
    match icons {
        _ if e.folder => "folder".into(),
        Some(i) if i.mac(&own) => own,
        _ if &*e.mime == "application/x-executable" => own.replace("application-x-executable", "application-x-executable"),
        _ => "text-x-generic".into(),
    }
}

/// One line, shortened in its middle.
fn middle(text: &str, room: f64, size: f64) -> String {
    if draw::width(text, size, "") <= room {
        return text.into();
    }
    let all: Vec<char> = text.chars().collect();
    let cut = |n: usize| -> String { all[..n.div_ceil(2)].iter().chain(['…'].iter()).chain(all[all.len() - n / 2..].iter()).collect() };
    let (mut low, mut high) = (0, all.len().saturating_sub(1));
    while low < high {
        let n = (low + high).div_ceil(2);
        if draw::width(&cut(n), size, "") <= room { low = n } else { high = n - 1 }
    }
    cut(low)
}
/// A name under an icon: up to two lines, the second one shortened.
pub fn lines(text: &str, room: f64) -> Vec<String> {
    if draw::width(text, 12., "") <= room {
        return vec![text.into()];
    }
    let ends: Vec<usize> = text.char_indices().map(|(i, _)| i).skip(1).collect();
    let fits = ends.partition_point(|e| draw::width(&text[..*e], 12., "") <= room).max(1);
    let most = ends.get(fits - 1).copied().unwrap_or(text.len());
    // At a space if there is one, otherwise in the word
    let at = text[..most].rfind([' ', '-']).map(|i| i + 1).filter(|i| *i > most / 3).unwrap_or(most);
    vec![text[..at].trim_end().into(), middle(text[at..].trim_start(), room, 12.)]
}

impl Finder {
    /// The Finder's own keys, with Control as well as Meta for Command.
    fn shortcut(&self, k: &Pressed) -> Option<Command> {
        if k.down & COMMAND == 0 {
            return None;
        }
        // Control and Command together have their own
        if k.down & COMMAND == COMMAND {
            let Key::Text(t) = &k.plain else { return None };
            return Some(match (t.to_lowercase().as_str(), k.down & 8 != 0) {
                ("n", false) => Command::FolderWithSelection,
                ("1", true) => Command::Sort(Sort::Name),
                ("2", true) => Command::Sort(Sort::Kind),
                ("5", true) => Command::Sort(Sort::Modified),
                ("6", true) => Command::Sort(Sort::Size),
                _ => return None,
            });
        }
        let (shift, option) = (k.down & SHIFT != 0, k.down & 8 != 0);
        Some(match (&k.plain, shift, option) {
            (Key::Up, false, _) => Command::Up,
            (Key::Down, false, _) => Command::Open,
            (Key::Backspace, false, false) => if self.in_trash() { Command::PutBack } else { Command::Trash },
            (Key::Backspace, true, false) => Command::EmptyTrash,
            (Key::Text(t), _, _) => match (t.to_lowercase().as_str(), shift, option) {
                ("o", false, false) => Command::Open,
                ("n", false, false) => Command::NewWindow,
                ("n", true, false) => Command::NewFolder,
                ("w", false, false) => Command::Close,
                ("i", false, false) => Command::Info,
                ("d", false, false) => Command::Duplicate,
                ("c", false, false) => Command::Copy,
                ("c", false, true) => Command::CopyPath,
                ("v", false, false) => Command::Paste,
                ("v", false, true) => Command::MoveHere,
                ("a", false, false) => Command::SelectAll,
                ("a", false, true) => Command::DeselectAll,
                ("z", false, false) => Command::Undo,
                ("z", true, false) => Command::Redo,
                ("1", false, false) => Command::Style(Style::Icons),
                ("2", false, false) => Command::Style(Style::List),
                ("3", false, false) => Command::Style(Style::Columns),
                ("[", false, false) => Command::Back,
                ("]", false, false) => Command::Forward,
                ("p", false, true) => Command::PathBar,
                ("/", false, false) => Command::StatusBar,
                ("." | ">" | ":", true, false) => Command::Hidden,
                ("m", false, false) => Command::Minimize,
                ("o", true, false) => self.side("fi-document")?,
                ("d", true, false) => self.side("fi-menubar-dock-rectangle")?,
                ("l", false, true) => self.side("fi-arrow-down-circle")?,
                ("h", true, false) => self.side("fi-house")?,
                ("c", true, false) => self.side("fi-internaldrive")?,
                _ => return None,
            },
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_row_slides() {
        let all: Vec<Entry> = folder::read(Path::new("src/finder"), false).unwrap();
        let mut less = all.clone();
        less.remove(2);
        let came = Change::between(&less, &all).unwrap();
        assert!(came.at == 2 && came.gone.is_none() && came.off(1, 20.) == 0. && came.off(3, 20.) < -15.);
        let went = Change::between(&all, &less).unwrap();
        assert!(went.at == 2 && went.gone.is_some() && went.off(2, 20.) > 15.);
        less.remove(0);
        assert!(Change::between(&all, &less).is_none() && Change::between(&all, &all).is_none());
    }
    #[test]
    fn a_folder_that_goes_while_a_row_slides() {
        let dir = Path::new("src/finder");
        let all = folder::read(dir, false).unwrap();
        let mut f = Finder::new(Look { dark: true, plain: false, scale: 1. }, dir);
        f.style = Style::List;
        f.read(dir, Ok(all.clone()));
        f.read(dir, Ok(all[..all.len() - 1].to_vec()));
        assert!(f.panes[0].change.is_some());
        let picture = draw::canvas(920., 436., 1.).unwrap();
        f.paint(&Context::new(&picture).unwrap());
        f.read(dir, Err("gone".into()));
        f.paint(&Context::new(&picture).unwrap());
        assert!(f.panes[0].change.is_none() && f.panes[0].entries.is_empty());
    }
}
