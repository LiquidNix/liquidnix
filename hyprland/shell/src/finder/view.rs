//! The Finder's window: what is in it, what is where, and how it is drawn. It does nothing to files; what people want comes out as `Effect`.
//! Every number is from the Finder itself.
use super::{find::{Source, TAGS}, folder::{self, Entry, Sort}};
use crate::{apps::Icons, controls::{self, glass}, draw::{self, Look, Rect, Rgba, rect}, ease::Ease, field::Field, keys::Key, symbols, window::{Pressed, Wish}};
use cairo::Context;
use std::{collections::{BTreeMap, BTreeSet}, ffi::OsString, path::{Path, PathBuf}, time::{Duration, Instant}};

pub const SPLIT: f64 = 200.;
pub const TOP: f64 = 52.;
/// The end of the window's buttons and a little more: where the toolbar begins without a sidebar. Inferred.
const BUTTONS: f64 = 84.;
const BAR: f64 = 28.;
/// The preview beside the files (observed), and what it leaves for them.
const PREVIEW: f64 = 240.;
/// The search field: NSSearchToolbarItem's own widths, 240 and never less than 160 (`initWithItemIdentifier:`, 0x7ff807916176). Closed it is a button of 37.
const SEARCH: (f64, f64, f64) = (240., 160., 37.);
const ROW: f64 = 20.;
/// Of the list: the header, and what is above the first row.
const HEADER: f64 = 28.;
const LEAD: f64 = 5.;
/// Each open folder moves its files this much to the right (indent of the TListView in the nib).
const INDENT: f64 = 16.;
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
    NewTab,
    OpenInTab,
    CloseTab,
    TurnTab(bool),
    TabBar,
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
    Sidebar,
    Find,
    Recents,
    /// The files with this tag, and this tag for the chosen ones.
    Tagged(String),
    Tag(String),
    /// To the folder that a found file is in.
    Reveal,
    QuickLook,
    Preview,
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
    /// Where files are searched, if it isn't a folder.
    pub source: Source,
    pub path: PathBuf,
    /// What is on screen, with the files of open folders after each of them.
    pub entries: Vec<Entry>,
    /// What is in the folder itself, and in those that are open in the list. None: not read yet.
    roots: Vec<Entry>,
    pub open: BTreeMap<PathBuf, Option<Vec<Entry>>>,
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

/// Rows that have just come or gone, while those below them move.
/// A file that comes or goes slides. Finder does this only for a single one: TListViewController and TColumnViewController dataSourceChanged:
/// (0x10054e40a, 0x10052f04e), 0.25 s, NSTableViewAnimationSlideDown.
/// The files of a folder that opens or closes in the list stay where they are and are uncovered: NSOutlineView, 0.2 s.
struct Change {
    at: usize,
    count: usize,
    /// What was there, if it has gone.
    gone: Vec<Entry>,
    slides: bool,
    way: Ease,
}
impl Change {
    /// `slides`: only for a single file. Otherwise for all the files of a folder.
    fn between(old: &[Entry], new: &[Entry], slides: bool) -> Option<Self> {
        let (longer, shorter, gone) = if old.len() > new.len() { (old, new, true) } else { (new, old, false) };
        let count = longer.len() - shorter.len();
        if count == 0 || slides && count > 1 {
            return None;
        }
        let at = shorter.iter().zip(longer).take_while(|(a, b)| a.name == b.name).count();
        shorter[at..].iter().zip(&longer[at + count..]).all(|(a, b)| a.name == b.name)
            .then(|| Self { at, count, gone: if gone { longer[at..at + count].to_vec() } else { vec![] }, slides, way: Ease::begin(if slides { 0.25 } else { 0.2 }, crate::ease::OUT) })
    }
    /// How far from its place this row still is.
    fn off(&self, i: usize, height: f64) -> f64 {
        let all = height * self.count as f64;
        if i < self.at || !self.slides && self.gone.is_empty() && i < self.at + self.count {
            0.
        } else if self.gone.is_empty() {
            all * (self.way.now() - 1.)
        } else {
            all * (1. - self.way.now())
        }
    }
}

impl Pane {
    fn new(path: &Path) -> Self {
        Self { path: path.into(), ..Self::default() }
    }
    /// The rows of the list: each folder's files in their order, after the folder if it is open.
    /// Without an order they stay as they are.
    fn laid(&self, by: Option<(Sort, bool)>) -> Vec<Entry> {
        fn add(p: &Pane, by: Option<(Sort, bool)>, files: &[Entry], within: &Path, depth: usize, all: &mut Vec<Entry>) {
            let mut files = files.to_vec();
            if let Some((by, up)) = by {
                folder::sort(&mut files, by, up);
            }
            for mut e in files {
                e.name = within.join(&e.name).into();
                let more = p.open.get(&p.path.join(&e.name)).filter(|_| e.folder);
                (e.depth, e.open) = (depth, more.is_some());
                let name = PathBuf::from(&e.name);
                all.push(e);
                if let Some(Some(files)) = more {
                    add(p, by.or(Some((Sort::Name, true))), files, &name, depth + 1, all);
                }
            }
        }
        let mut all = vec![];
        add(self, by, &self.roots, Path::new(""), 0, &mut all);
        all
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
    /// For what is dropped on it.
    pub path: Option<PathBuf>,
    /// What a click does. None: the name of a group.
    pub goes: Option<Command>,
}

/// Where we were, for Back and Forward.
struct Visit {
    source: Source,
    path: PathBuf,
    chosen: Vec<OsString>,
    scroll: f64,
    /// The folders that were open in the list.
    open: Vec<PathBuf>,
}

pub struct Shown {
    pub path: PathBuf,
    pub modified: i64,
    pub created: Option<i64>,
    pub preview: super::look::Preview,
}

/// What each tab has for itself. That of the one in front is in the window itself, and nothing that counts is here.
struct Tab {
    panes: Vec<Pane>,
    focus: usize,
    across: f64,
    past: Vec<Visit>,
    future: Vec<Visit>,
    style: Style,
    sort: (Sort, bool),
    recent: Option<(Sort, bool)>,
    search: Option<Field>,
    typing: bool,
    /// How much of its width it has: tabs move for 0.15 s (-[NSTabBar _animateButtonLayout:], 0x7ff80775c42f).
    wide: Ease,
}
/// Over and under the tabs together: NSTabBar's height. And the new tab's button.
const TABS: f64 = 36.;
const NEW_TAB: f64 = 28.;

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
    Search,
    /// The cross in the search field.
    Clear,
    /// Where to search: at home, or in this folder.
    Scope(bool),
    Above,
    Preview,
    Tab(usize),
    CloseTab(usize),
    NewTab,
    Toolbar,
    Side(usize),
    Sidebar,
    Header(usize),
    /// The line at the right end of a column of the list.
    Divider(usize),
    /// A file in a pane, and whether that is its name.
    Item(usize, usize, bool),
    /// The triangle of a folder in the list.
    Triangle(usize, usize),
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
    /// That of Recents, which begin in the order of their use.
    recent: Option<(Sort, bool)>,
    /// The search field while it is open, and whether it has the keys.
    search: Option<Field>,
    typing: bool,
    tabs: Vec<Tab>,
    tab: usize,
    /// Whether people want to see the tabs even when there is one, and how much of the line there is.
    tab_bar: bool,
    tab_line: Ease,
    side_scroll: f64,
    pub hidden: bool,
    pub path_bar: bool,
    pub status_bar: bool,
    /// How much of the two bars there is, the path first.
    bars: [Ease; 2],
    sidebar: Ease,
    /// How much there is of the preview beside the files, and whether columns have one for the chosen file.
    beside: Ease,
    pub last_column: bool,
    /// What was read for it: the file, when it was changed, when it was made, and what is in it.
    pub shown: Option<Shown>,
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
            look, active: true, size: (920., 436.), style: Style::Icons, sort: (Sort::Name, true), recent: None, search: None, typing: false, tabs: vec![Tab { wide: Ease::new(1.), ..Tab::new(path) }], tab: 0, tab_bar: false, tab_line: Ease::new(0.), side_scroll: 0., hidden: false, path_bar: false, status_bar: false, bars: [Ease::new(0.); 2], sidebar: Ease::new(1.), beside: Ease::new(0.).on(crate::ease::IN_OUT), last_column: true, shown: None, before: None, day24: false,
            panes: vec![Pane::new(path)], focus: 0, across: 0., past: vec![], future: vec![], sides: vec![], free: String::new(), work: None, icons: None, wanted: vec![], asked: Default::default(),
            widths: COLUMNS.map(|c| c.2), question: None, editing: None, editing_soon: None, hover: None, pressed: None, grip: None, carried: vec![], target: None, at: (-1., -1.), held: 0, band: None, pulling: None,
            knob: None, typed: (String::new(), None), scrolled: None,
        }
    }

    // ---- tabs ----

    /// Changes places with what a tab keeps.
    fn exchange(&mut self, i: usize) {
        use std::mem::swap;
        let t = &mut self.tabs[i];
        swap(&mut self.panes, &mut t.panes);
        swap(&mut self.focus, &mut t.focus);
        swap(&mut self.across, &mut t.across);
        swap(&mut self.past, &mut t.past);
        swap(&mut self.future, &mut t.future);
        swap(&mut self.style, &mut t.style);
        swap(&mut self.sort, &mut t.sort);
        swap(&mut self.recent, &mut t.recent);
        swap(&mut self.search, &mut t.search);
        swap(&mut self.typing, &mut t.typing);
    }
    #[cfg(test)]
    pub fn tabs(&self) -> usize {
        self.tabs.len()
    }
    pub fn show_tab(&mut self, i: usize) -> Vec<Effect> {
        if i == self.tab || i >= self.tabs.len() || self.question.is_some() {
            return vec![];
        }
        self.leave_tab();
        self.exchange(self.tab);
        self.tab = i;
        self.exchange(i);
        self.end_columns();
        vec![Effect::Read]
    }
    /// The next one, or the one before it, and round.
    pub fn turn_tab(&mut self, on: bool) -> Vec<Effect> {
        let n = self.tabs.len();
        self.show_tab((self.tab + if on { 1 } else { n - 1 }) % n)
    }
    /// What is under way belongs to the files that go out of sight.
    fn leave_tab(&mut self) {
        self.stop_editing();
        (self.before, self.band, self.pulling, self.knob, self.target, self.editing_soon) = (None, None, None, None, None, None);
        (self.pressed, self.hover, self.grip) = (None, None, None);
        self.typed = (String::new(), None);
        self.panes.iter_mut().for_each(|p| p.change = None);
    }
    /// After the one in front, and with its view.
    pub fn new_tab(&mut self, path: &Path) -> Vec<Effect> {
        if self.question.is_some() {
            return vec![];
        }
        let mut t = Tab::new(path);
        (t.style, t.sort) = (self.style, self.sort);
        t.wide.go(1., 0.15);
        self.tabs.insert(self.tab + 1, t);
        self.line_tabs();
        self.show_tab(self.tab + 1);
        // Columns begin at the disk
        self.show(Visit { source: Source::Folder, path: path.into(), chosen: vec![], scroll: 0., open: vec![] });
        vec![Effect::Read]
    }
    /// The last one goes with the window.
    pub fn close_tab(&mut self, i: usize) -> Vec<Effect> {
        if self.tabs.len() < 2 || i >= self.tabs.len() || self.question.is_some() {
            return vec![];
        }
        let done = if i == self.tab { self.show_tab(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 }) } else { vec![] };
        self.tabs.remove(i);
        self.tab -= (self.tab > i) as usize;
        (self.pressed, self.hover) = (None, None);
        self.line_tabs();
        done
    }
    pub fn close_this_tab(&mut self) -> Vec<Effect> {
        self.close_tab(self.tab)
    }
    pub fn show_tab_bar(&mut self) {
        self.tab_bar = !self.tab_bar;
        self.line_tabs();
    }
    fn line_tabs(&mut self) {
        self.tab_line.go((self.tab_bar || self.tabs.len() > 1) as u8 as f64, 0.15);
    }
    /// Where the line of tabs ends.
    fn below_tabs(&self) -> f64 {
        TOP + (TABS * self.tab_line.now()).round()
    }
    /// All of the same width, 1 apart, and the button for a new one at the end.
    fn tabs_at(&self) -> (Vec<Rect>, Rect) {
        let y = self.below_tabs() - TABS + 6.;
        let (x, end) = (self.split() + 10., self.size.0 - 10. - NEW_TAB);
        let all: f64 = self.tabs.iter().map(|t| t.wide.now()).sum::<f64>().max(0.01);
        let one = (end - 4. - x - (self.tabs.len() - 1) as f64) / all;
        let mut at = x;
        let tabs = self.tabs.iter().map(|t| {
            let (from, to) = (at.round(), at + one * t.wide.now());
            at = to + 1.;
            rect(from, y, (to.round() - from).max(0.), 24.)
        }).collect();
        (tabs, rect(end, y - 2., NEW_TAB, 28.))
    }
    fn cross(r: Rect) -> Rect {
        rect(r.x + 4., r.y + 4., 16., 16.)
    }
    fn paint_tabs(&self, c: &Context, back: Rgba) {
        let below = self.below_tabs();
        if below <= TOP {
            return;
        }
        let look = self.look;
        let _ = c.save();
        c.rectangle(self.split(), TOP, self.size.0 - self.split(), below - TOP);
        c.clip();
        draw::fill(c, rect(self.split(), TOP, self.size.0 - self.split(), TABS), 0., back);
        let (tabs, new) = self.tabs_at();
        if let (Some(a), Some(b)) = (tabs.first(), tabs.last()) {
            draw::fill(c, rect(a.x - 2., a.y - 2., b.x + b.w - a.x + 4., 28.), 14., look.quaternary());
        }
        for (i, r) in tabs.iter().enumerate() {
            let (front, over) = (i == self.tab, matches!(self.hover, Some(Hit::Tab(n) | Hit::CloseTab(n)) if n == i));
            if front || over {
                draw::fill(c, *r, 12., look.quaternary());
            }
            if !front && i + 1 < tabs.len() && i + 1 != self.tab {
                draw::fill(c, rect(r.x + r.w, r.y + 5., 1., 14.), 0., look.separator());
            }
            if over && self.tabs.len() > 1 {
                let x = Self::cross(*r);
                if self.hover == Some(Hit::CloseTab(i)) {
                    draw::fill(c, x, 8., look.quaternary());
                }
                symbols::menu(c, "fi-xmark", x.x + 8., x.y + 8., look.secondary());
            }
            let name = Self::name(if front { self.pane() } else { &self.tabs[i].panes[self.tabs[i].focus] });
            if r.w > 60. {
                draw::centred(c, &name, 11., "", r.x + r.w / 2., r.y + 16., r.w - 48., if front && self.active { look.label() } else { look.secondary() });
            }
        }
        if self.hover == Some(Hit::NewTab) {
            draw::fill(c, new, 14., look.quaternary());
        }
        symbols::menu(c, "fi-plus", new.x + new.w / 2., new.y + 14., look.secondary());
        let _ = c.restore();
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
        let all: Vec<PathBuf> = p.names().into_iter().map(|n| p.path.join(n)).collect();
        // What is in a chosen folder goes with it
        all.iter().filter(|a| !a.ancestors().skip(1).any(|up| all.iter().any(|o| o == up))).cloned().collect()
    }
    /// Whether this is a folder, which can get new files.
    pub fn real(&self) -> bool {
        self.pane().source == Source::Folder
    }
    pub fn title(&self) -> String {
        Self::name(self.pane())
    }
    fn name(p: &Pane) -> String {
        match &p.source {
            Source::Folder if is_trash(&p.path) => "Trash".into(),
            Source::Folder => title(&p.path),
            Source::Search { .. } => format!("Searching “{}”", title(&p.path)),
            Source::Recents => "Recents".into(),
            Source::Tagged(t) => t.clone(),
        }
    }
    /// The order of a pane. None: as they come.
    fn sorting(&self, source: &Source) -> Option<(Sort, bool)> {
        match (source, self.style) {
            (Source::Recents, _) => self.recent,
            (_, Style::Columns) => Some((Sort::Name, true)),
            _ => Some(self.sort),
        }
    }
    /// What a file is called here, if its folder can be seen.
    pub fn called(&self, path: &Path) -> Option<OsString> {
        let p = self.pane();
        if p.source != Source::Folder {
            return Some(path.into());
        }
        let within = path.parent()?;
        if within == p.path { path.file_name().map(Into::into) } else if p.open.contains_key(within) { path.strip_prefix(&p.path).ok().map(Into::into) } else { None }
    }
    pub fn entry(&self) -> Option<&Entry> {
        let p = self.pane();
        if p.chosen.len() == 1 { p.entries.get(*p.chosen.first()?) } else { None }
    }
    fn visit(&self) -> Visit {
        Visit { source: self.pane().source.clone(), path: self.path().into(), chosen: self.pane().names(), scroll: self.pane().scroll, open: self.pane().open.keys().cloned().collect() }
    }
    fn show(&mut self, v: Visit) {
        self.stop_editing();
        self.search = if let Source::Search { text, .. } = &v.source { Some(self.search.take().filter(|f| f.text() == text).unwrap_or_else(|| Field::new(text, false).bare())) } else { None };
        self.typing &= self.search.is_some();
        self.panes = match self.style {
            _ if v.source != Source::Folder => vec![Pane { source: v.source, ..Pane::new(&v.path) }],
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
        if self.style == Style::List {
            last.open = v.open.into_iter().map(|p| (p, None)).collect();
        }
        self.across = f64::MAX;
        self.end_columns();
    }
    pub fn go(&mut self, to: &Path) -> Vec<Effect> {
        if to == self.path() && self.real() && self.search.is_none() {
            return vec![];
        }
        self.past.push(self.visit());
        self.future.clear();
        // Going up chooses the folder that we come from
        let from = Some(self.path()).filter(|_| self.real()).and_then(|p| p.strip_prefix(to).ok()).and_then(|p| p.components().next()).map(|c| c.as_os_str().into());
        self.show(Visit { source: Source::Folder, path: to.into(), chosen: from.into_iter().collect(), scroll: 0., open: vec![] });
        vec![Effect::Read]
    }
    /// To Recents or to the files with a tag, which are looked for in this folder.
    pub fn collect(&mut self, source: Source, within: &Path) -> Vec<Effect> {
        if self.pane().source == source {
            return vec![];
        }
        self.past.push(self.visit());
        self.future.clear();
        self.show(Visit { source, path: within.into(), chosen: vec![], scroll: 0., open: vec![] });
        vec![Effect::Read]
    }

    // ---- searching ----

    /// The field opens and has the keys.
    pub fn find(&mut self) {
        self.stop_editing();
        self.search.get_or_insert_with(|| Field::new("", false).bare()).select_all();
        self.typing = true;
    }
    /// The text of the field is another one now.
    fn seek(&mut self, home: Option<bool>) -> Vec<Effect> {
        let Some(text) = self.search.as_ref().map(|f| f.text().trim().to_string()) else { return vec![] };
        let was = match &self.pane().source { Source::Search { home, .. } => Some(*home), _ => None };
        if text.is_empty() {
            return if was.is_some() { self.unseek(false) } else { vec![] };
        }
        let own = super::home();
        let home = home.or(was).unwrap_or(true);
        let search = Source::Search { text, home };
        if let Some(from) = self.past.last().map(|v| v.path.clone()).filter(|_| was.is_some()) {
            // One search is one step for Back, whatever its text was on the way
            let p = &mut self.panes[0];
            p.path = if home { own } else { from };
            (p.source, p.ready) = (search, false);
            p.clear();
            self.panes.truncate(1);
            self.focus = 0;
            return vec![Effect::Read];
        }
        let within = if home || !self.real() { own } else { self.path().into() };
        let field = self.search.take();
        self.past.push(self.visit());
        self.future.clear();
        self.show(Visit { source: search, path: within, chosen: vec![], scroll: 0., open: vec![] });
        (self.search, self.typing) = (field, true);
        vec![Effect::Read]
    }
    /// Back to where the search began.
    fn unseek(&mut self, close: bool) -> Vec<Effect> {
        let field = self.search.take().filter(|_| !close);
        let done = if matches!(self.pane().source, Source::Search { .. }) && let Some(v) = self.past.pop() {
            self.show(v);
            vec![Effect::Read]
        } else {
            vec![]
        };
        self.typing = field.is_some();
        self.search = field;
        done
    }
    /// The folder that can be searched instead of the home folder.
    fn scope(&self) -> Option<PathBuf> {
        matches!(self.pane().source, Source::Search { .. }).then(|| self.past.last().filter(|v| v.source == Source::Folder && v.path != super::home()).map(|v| v.path.clone()))?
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
    /// The files of a folder have been read, for the first time or again; or some were found.
    pub fn read(&mut self, source: &Source, path: &Path, new: Result<Vec<Entry>, String>) {
        let sorts: Vec<_> = self.panes.iter().map(|p| self.sorting(&p.source)).collect();
        for (i, p) in self.panes.iter_mut().enumerate().filter(|(_, p)| p.source == *source && p.path == path || *source == Source::Folder && p.open.contains_key(path)) {
            let (own, sort) = (p.source == *source && p.path == path, sorts[i]);
            let mut names = p.names();
            let lead = p.lead.and_then(|l| p.entries.get(l)).map(|e| e.name.clone());
            // It is new on screen: nothing of it was there
            let first = if own { !std::mem::replace(&mut p.ready, true) } else { p.open.get(path).is_some_and(Option::is_none) };
            if let Some((_, e, _)) = self.editing.as_ref().filter(|e| e.0 == i) {
                // What is being named may be somewhere else now
                let name = p.entries.get(*e).map(|e| e.name.clone());
                let still = |n: &OsString| p.path.join(n).parent() != Some(path) || new.as_ref().is_ok_and(|all| all.iter().any(|e| Some(e.name.as_os_str()) == Path::new(n).file_name()));
                match name.filter(|n| !(own && first) && still(n)) {
                    Some(n) => names = vec![n],
                    _ => self.editing = None,
                }
            }
            match &new {
                Ok(all) if own => (p.roots, p.failed) = (all.clone(), None),
                Ok(all) => _ = p.open.insert(path.into(), Some(all.clone())),
                Err(e) if own => (p.roots, p.failed) = (vec![], Some(e.clone())),
                Err(_) => _ = p.open.remove(path),
            }
            let now = p.laid(sort);
            let old = std::mem::replace(&mut p.entries, now);
            let change = if own && (first || new.is_err()) || self.style == Style::Icons { None } else { Change::between(&old, &p.entries, own || !first) };
            if change.is_some() || old.len() != p.entries.len() {
                p.change = change;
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
        let recent = self.pane().source == Source::Recents;
        let was = if recent { self.recent } else { Some(self.sort) };
        let up = if let Some((b, up)) = was && b == by { !up } else { matches!(by, Sort::Name | Sort::Kind) };
        if recent { self.recent = Some((by, up)) } else { self.sort = (by, up) }
        self.stop_editing();
        if self.style != Style::Columns {
            for p in &mut self.panes {
                let names = p.names();
                p.entries = p.laid(Some((by, up)));
                p.choose_names(&names);
            }
        }
    }
    /// A folder opens in the list, or closes.
    fn unfold(&mut self, pane: usize, i: usize, open: bool) -> Vec<Effect> {
        self.stop_editing();
        let sort = self.sorting(&self.panes[pane].source);
        let p = &mut self.panes[pane];
        let Some(path) = p.entries.get(i).filter(|e| e.folder && e.open != open).map(|e| p.path.join(&e.name)) else { return vec![] };
        if open {
            p.entries[i].open = true;
            p.open.insert(path, None);
            // Its files come when they have been read
            return vec![Effect::Read];
        }
        let (names, lead) = (p.names(), p.entries[i].name.clone());
        p.open.remove(&path);
        let now = p.laid(sort);
        let old = std::mem::replace(&mut p.entries, now);
        p.change = Change::between(&old, &p.entries, false);
        p.choose_names(&names);
        if !names.is_empty() && p.chosen.is_empty() {
            p.choose_names(&[lead]);
        }
        self.settle();
        vec![Effect::Read]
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
    /// Where the sidebar ends and the files begin.
    fn split(&self) -> f64 {
        (SPLIT * self.sidebar.now()).round()
    }
    /// Where the toolbar's own things begin: after the sidebar, or after the window's buttons without one.
    fn left(&self) -> f64 {
        self.split().max(BUTTONS)
    }
    /// Where the files begin, below the toolbar.
    fn top(&self) -> f64 {
        self.below_tabs() + if self.scoped() { BAR } else { 0. }
    }
    /// Whether there is a line that says where files are searched.
    fn scoped(&self) -> bool {
        matches!(self.pane().source, Source::Search { .. })
    }
    /// 0.3 s (cmdToggleSidebar:, 0x1006a209d).
    pub fn show_sidebar(&mut self, on: bool) {
        self.sidebar.go(on as u8 as f64, 0.3);
    }
    /// As the last window had it.
    pub fn begin_sidebar(&mut self, on: bool) {
        self.sidebar = Ease::new(on as u8 as f64);
    }
    pub fn has_sidebar(&self) -> bool {
        self.sidebar.to > 0.
    }
    fn width(&self) -> f64 {
        self.size.0 - self.split() - if self.style == Style::Columns { 0. } else { (PREVIEW * self.beside.now()).round() }
    }
    /// 0.3 s with easeInEaseOut (setPreviewColumnCollapsed:…, 0x100425e06). In columns it comes and goes at once, as there (0x1006a499f).
    pub fn show_preview(&mut self) {
        if self.style == Style::Columns {
            self.last_column = !self.last_column;
            self.end_columns();
        } else {
            self.beside.go(1. - self.beside.to, 0.3);
        }
    }
    pub fn begin_preview(&mut self, beside: bool, last_column: bool) {
        (self.beside, self.last_column) = (Ease::new(beside as u8 as f64).on(crate::ease::IN_OUT), last_column);
    }
    pub fn has_preview(&self) -> (bool, bool) {
        (self.beside.to > 0., self.last_column)
    }
    /// The columns, with the one for the chosen file.
    fn columns(&self) -> usize {
        self.panes.len() + (self.last_column && self.entry().is_some_and(|e| !e.folder)) as usize
    }
    fn preview_at(&self) -> Option<Rect> {
        if self.style == Style::Columns {
            let n = self.panes.len();
            return (self.columns() > n).then(|| {
                let x = self.split() + n as f64 * COLUMN - self.across;
                rect(x, self.top(), (self.size.0 - x).max(COLUMN), self.bottom() - self.top())
            });
        }
        (self.beside.now() > 0.).then(|| rect(self.split() + self.width(), self.below_tabs(), PREVIEW, self.size.1 - self.below_tabs()))
    }
    /// The file that the preview is of: the one that is chosen, or the folder. None: there is no preview, or there are several files.
    pub fn previewed(&self) -> Option<PathBuf> {
        self.preview_at()?;
        match &self.chosen()[..] {
            [one] => Some(one.clone()),
            [] if self.real() => Some(self.path().into()),
            _ => None,
        }
    }
    /// Where a pane shows its files.
    fn room(&self, pane: usize) -> Rect {
        match self.style {
            Style::Icons => rect(self.split(), self.top(), self.width(), self.bottom() - self.top()),
            Style::List => rect(self.split(), self.top() + HEADER, self.width(), self.bottom() - self.top() - HEADER),
            Style::Columns => rect(self.split() + pane as f64 * COLUMN - self.across, self.top(), COLUMN - 1., self.bottom() - self.top()),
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
        // Rows below those that come are still further up
        let last = last + p.change.as_ref().filter(|m| m.gone.is_empty()).map_or(0, |m| m.count);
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
        let most = (self.columns() as f64 * COLUMN - self.width()).max(0.);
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
        let mut y = TOP - self.side_scroll;
        self.sides.iter().enumerate().map(|(i, s)| {
            let h = if s.goes.is_some() { 32. } else { 19. };
            if s.goes.is_none() && i > 0 {
                y += 13.;
            }
            y += h;
            rect(18., y - h, SPLIT - 28., h)
        }).collect()
    }
    fn search_at(&self) -> Rect {
        let w = if self.search.is_some() { (self.size.0 - self.left() - 97. - 60.).clamp(SEARCH.1, SEARCH.0) } else { SEARCH.2 };
        rect(self.size.0 - 8. - w, 8., w, 36.)
    }
    /// The text in the open search field, and the cross behind it.
    fn query_at(&self) -> (Rect, Rect) {
        let r = self.search_at();
        (rect(r.x + 32., r.y + 8., r.w - 32. - 30., 20.), rect(r.x + r.w - 28., r.y + 8., 20., 20.))
    }
    fn action(&self) -> Rect {
        self.fitting(rect(self.search_at().x - 54., 8., 36., 36.))
    }
    fn styles(&self) -> Rect {
        self.fitting(rect(self.search_at().x - 183., 8., 111., 36.))
    }
    /// Nothing, if there is no room for it because the search field is open.
    fn fitting(&self, r: Rect) -> Rect {
        if r.x < self.left() + 91. { rect(-1000., 0., 0., 0.) } else { r }
    }
    /// The two places to search.
    fn scopes(&self) -> Vec<(Rect, String, bool)> {
        let mut x = self.split() + 14. + draw::width("Search:", 11., "") + 8.;
        let folder = self.scope().map(|p| (format!("“{}”", title(&p)), false));
        std::iter::once((title(&super::home()), true)).chain(folder).map(|(t, home)| {
            let r = rect(x, self.below_tabs() + 4., draw::width(&t, 11., "Medium") + 16., 20.);
            x += r.w + 4.;
            (r, t, home)
        }).collect()
    }
    fn steps(&self) -> Vec<(PathBuf, String)> {
        if !self.real() {
            // Where the chosen one is
            let Some(at) = self.chosen().into_iter().next() else { return vec![] };
            let mut all: Vec<_> = at.ancestors().map(|p| (p.to_path_buf(), title(p))).collect();
            all.reverse();
            return all;
        }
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
        let mut x = self.split() + 6. + 5.;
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
        let mut x = self.split() + 10.;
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
            Style::List => {
                let x = 45. + INDENT * self.panes[pane].entries.get(i).map_or(0, |e| e.depth) as f64;
                rect(self.split() + x, r.y, (self.column(0).1 - self.split() - x - 5.).max(0.), ROW)
            }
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
        for (i, hit) in [Hit::Close, Hit::Minimize, Hit::Zoom].into_iter().enumerate() {
            if rect(19. + 23. * i as f64, 19., 14., 14.).has(p) {
                return Some(hit);
            }
        }
        if p.0 < self.split() {
            if p.1 < TOP {
                return Some(Hit::Toolbar);
            }
            let sides = if p.1 < self.size.1 - 8. { self.sides_at() } else { vec![] };
            return Some(sides.iter().position(|r| r.has(p)).filter(|i| self.sides[*i].goes.is_some()).map_or(Hit::Sidebar, Hit::Side));
        }
        if p.1 < TOP {
            let back = rect(self.left() + 8., 8., 73., 36.);
            return Some(if back.has(p) {
                if p.0 < back.x + 36.5 { Hit::Back } else { Hit::Forward }
            } else if self.styles().has(p) {
                Hit::Style(((p.0 - self.styles().x) / 37.) as usize)
            } else if self.action().has(p) {
                Hit::Action
            } else if self.search.as_ref().is_some_and(|f| !f.text().is_empty()) && self.query_at().1.has(p) {
                Hit::Clear
            } else if self.search_at().has(p) {
                Hit::Search
            } else {
                Hit::Toolbar
            });
        }
        if p.1 < self.below_tabs() {
            let (tabs, new) = self.tabs_at();
            return Some(match tabs.iter().position(|r| r.has(p)) {
                Some(i) if self.tabs.len() > 1 && Self::cross(tabs[i]).has(p) => Hit::CloseTab(i),
                Some(i) => Hit::Tab(i),
                None if new.has(p) => Hit::NewTab,
                None => Hit::Above,
            });
        }
        if p.1 < self.top() {
            return Some(self.scopes().iter().find(|s| s.0.has(p)).map_or(Hit::Above, |s| Hit::Scope(s.2)));
        }
        if self.preview_at().is_some_and(|r| r.has(p)) {
            return Some(Hit::Preview);
        }
        if self.work.is_some() && rect(self.split() + self.width() - 32., h - BAR, 28., BAR).has(p) {
            return Some(Hit::Stop);
        }
        if p.1 >= self.bottom() {
            if self.path_bar && p.1 < self.bottom() + BAR {
                return Some(self.steps_at().iter().position(|s| s.0.has(p)).map_or(Hit::Bars, Hit::Path));
            }
            return Some(Hit::Bars);
        }
        let pane = if self.style == Style::Columns { ((p.0 - self.split() + self.across) / COLUMN) as usize } else { 0 };
        if pane >= self.panes.len() {
            return Some(Hit::Nothing(self.panes.len() - 1));
        }
        if self.style == Style::List && p.1 < self.top() + HEADER {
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
            if self.style == Style::List && e.folder && (p.0 - name.x + 26.5).abs() <= 6.5 {
                return Some(Hit::Triangle(pane, i));
            }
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
                self.icon(c, &e, rect(name.x - 19., r.y + 2., 16., 16.));
            }
        }
    }
    /// The folder under the pointer, for things that are let go there.
    fn folder_at(&self, hit: Hit) -> Option<PathBuf> {
        Some(match hit {
            Hit::Item(pane, i, _) | Hit::Triangle(pane, i) => {
                let p = &self.panes[pane];
                let e = p.entries.get(i)?;
                let path = p.path.join(&e.name);
                if e.folder { path } else if p.source == Source::Folder { path.parent()?.into() } else { return None }
            }
            Hit::Nothing(pane) => Some(&self.panes[pane]).filter(|p| p.source == Source::Folder)?.path.clone(),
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
            Hit::Triangle(pane, i) => Hit::Item(pane, i, false),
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
        if self.pressed == Some(Hit::Search) && let r = self.query_at().0 && let Some(f) = &mut self.search {
            return f.drag(r, p.0);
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
        // At once, not when the button comes up
        if let Hit::Tab(i) = hit {
            return self.show_tab(i);
        }
        if !matches!(hit, Hit::Search | Hit::Clear | Hit::Scope(_) | Hit::Above) && self.typing {
            self.typing = false;
            // Without a text it was only opened
            if self.search.as_ref().is_some_and(|f| f.text().is_empty()) {
                self.search = None;
            }
        }
        match hit {
            Hit::Search => {
                if self.search.is_none() {
                    self.find();
                } else {
                    let (r, extend) = (self.query_at().0, self.held & SHIFT != 0);
                    self.typing = true;
                    if let Some(f) = &mut self.search {
                        f.press(r, p.0, clicks, extend);
                    }
                }
            }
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
            Hit::Triangle(pane, i) => {
                self.focus = pane;
                let open = !self.panes[pane].entries[i].open;
                return self.unfold(pane, i, open);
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
            self.across = self.across.max(self.columns() as f64 * COLUMN - self.width());
            return vec![];
        }
        self.panes.truncate(pane + 1);
        self.panes.extend(next.as_deref().map(Pane::new));
        let end = self.columns() as f64 * COLUMN;
        self.across = self.across.max(end - self.width());
        self.settle();
        vec![Effect::Read]
    }

    pub fn release(&mut self, p: (f64, f64)) -> Vec<Effect> {
        let pressed = self.pressed.take();
        self.grip = None;
        (self.pulling, self.knob, self.band) = (None, None, None);
        if let Some(f) = &mut self.search {
            f.release();
        }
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
            Some(Hit::Side(i)) => self.sides[i].goes.clone().map_or(vec![], |c| vec![Effect::Command(c)]),
            Some(Hit::Clear) => self.unseek(true),
            Some(Hit::Scope(home)) => self.seek(Some(home)),
            Some(Hit::CloseTab(i)) => self.close_tab(i),
            Some(Hit::NewTab) => vec![Effect::Command(Command::NewTab)],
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
        if self.question.is_some() {
            return false;
        }
        if p.0 < self.split() {
            let was = self.side_scroll;
            let end = self.sides_at().last().map_or(0., |r| r.y + r.h) + was;
            self.side_scroll = (was + by).clamp(0., (end + 10. - self.size.1 + 8.).max(0.));
            return was != self.side_scroll;
        }
        let pane = if self.style == Style::Columns { ((p.0 - self.split() + self.across) / COLUMN) as usize } else { 0 };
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
        if Path::new(&e.name).file_name().and_then(|n| n.to_str()) != Some(e.shown.as_str()) {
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
    pub fn paste(&mut self, text: &str) -> Vec<Effect> {
        if let Some(e) = &mut self.editing {
            e.2.paste(text);
        } else if let Some(f) = self.search.as_mut().filter(|_| self.typing) {
            f.paste(text);
            return self.seek(None);
        }
        vec![]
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
        if self.typing && let Some(f) = &mut self.search {
            match k.key {
                Key::Escape => return self.unseek(true),
                Key::Return | Key::Tab | Key::Down => {
                    self.typing = false;
                    let (pane, some) = (self.focus, !self.pane().entries.is_empty());
                    if some && self.pane().chosen.is_empty() {
                        self.panes[pane].choose(0);
                    }
                    return vec![];
                }
                _ => {}
            }
            // The field has the keys for texts, the window the rest
            let texts = matches!(&k.plain, Key::Text(t) if k.down & COMMAND != 0 && ["a", "c", "v", "x", "z"].contains(&t.to_lowercase().as_str()));
            if k.down & COMMAND == 0 || texts || !matches!(k.plain, Key::Text(_)) {
                return if f.key(k, wish) { self.seek(None) } else { vec![] };
            }
        }
        if k.key == Key::Escape && self.search.is_some() {
            return self.unseek(true);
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
            // A folder opens in the list; Left closes it, or goes to the folder that this is in
            (Key::Right, Some(l)) if self.style == Style::List => return self.unfold(pane, l, true),
            (Key::Left, Some(l)) if self.style == Style::List => {
                let p = self.pane();
                let Some(e) = p.entries.get(l) else { return vec![] };
                if e.open {
                    return self.unfold(pane, l, false);
                }
                let Some(up) = p.entries[..l].iter().rposition(|o| o.depth < e.depth) else { return vec![] };
                up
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
            // A space in the middle of a name is part of it
            (Key::Text(t), _) if t == " " && self.typed.1.is_none_or(|w| w.elapsed() > TYPING) => return vec![Effect::Command(Command::QuickLook)],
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
        self.real() && is_trash(self.path())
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
        if n > 1 && self.real() {
            all.push(item(&format!("New Folder with Selection ({n} Items)"), "", Command::FolderWithSelection));
        }
        all.push(item("Open", "", Command::Open));
        if self.chosen().iter().all(|p| p.is_dir()) {
            all.push(item("Open in New Tab", "", Command::OpenInTab));
        }
        if !self.real() && n == 1 {
            all.push(item("Show in Enclosing Folder", "", Command::Reveal));
        }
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
        all.extend([item("Duplicate", "", Command::Duplicate), item("Quick Look", "", Command::QuickLook), None, item("Copy", "", Command::Copy)]);
        all.push(None);
        all.push(Some(Item { label: "Tags".into(), sub: self.tag_rows(), ..Item::default() }));
        all.push(None);
        all.push(item(&if n == 1 { format!("Copy “{}” as Pathname", self.entry().map_or("", |e| &e.shown)) } else { format!("Copy {n} Items as Pathnames") }, "", Command::CopyPath));
        all
    }
    /// The tags, with a mark at those that every chosen file has.
    fn tag_rows(&self) -> Vec<Option<Item>> {
        TAGS.iter().map(|(t, _)| Some(Item { label: (*t).into(), on: self.has_tag(t), command: Some(Command::Tag((*t).into())), ..Item::default() })).collect()
    }
    pub fn has_tag(&self, tag: &str) -> bool {
        let p = self.pane();
        !p.chosen.is_empty() && p.chosen.iter().filter_map(|i| p.entries.get(*i)).all(|e| e.tags.iter().any(|t| t == tag))
    }
    pub fn folder_menu(&self) -> Vec<Option<Item>> {
        let item = |label: &str, c| Some(Item { label: label.into(), command: Some(c), ..Item::default() });
        let mark = |label: &str, on, c| Some(Item { label: label.into(), on, command: Some(c), ..Item::default() });
        let mut all = if self.in_trash() { vec![item("Empty Trash", Command::EmptyTrash), None] } else if !self.real() { vec![] } else { vec![item("New Folder", Command::NewFolder), item("Paste", Command::Paste), None, item("Get Info", Command::Info), None] };
        all.push(Some(Item { label: "View".into(), sub: [("as Icons", Style::Icons), ("as List", Style::List), ("as Columns", Style::Columns)].map(|(l, s)| mark(l, self.style == s, Command::Style(s))).into(), ..Item::default() }));
        if self.style != Style::Columns {
            let by = [("Name", Sort::Name), ("Kind", Sort::Kind), ("Date Modified", Sort::Modified), ("Size", Sort::Size)];
            all.push(Some(Item { label: "Sort By".into(), sub: by.map(|(l, s)| mark(l, self.sort.0 == s, Command::Sort(s))).into(), ..Item::default() }));
        }
        all
    }

    /// The place of the sidebar with this symbol.
    fn side(&self, icon: &str) -> Option<Command> {
        self.sides.iter().find(|s| s.icon == icon).and_then(|s| s.goes.clone())
    }
    /// For the menu bar. What we don't have yet is left out.
    pub fn menu_bar(&self, (undo, redo): (bool, bool)) -> Vec<Option<Item>> {
        let (n, trash, busy) = (self.pane().chosen.len(), self.in_trash(), self.question.is_some() || self.editing.is_some());
        let when = |on: bool, label: &str, key, c| Some(Item { label: label.into(), key, command: (on && !busy).then_some(c), ..Item::default() });
        let mark = |on, label: &str, key, c| Some(Item { label: label.into(), key, on, command: (!busy).then_some(c), ..Item::default() });
        let title = |label: &str, sub| Some(Item { label: label.into(), sub, ..Item::default() });
        let (some, here) = (n > 0, !trash && self.real());
        let goes = |label: &str, key, c: Option<Command>| Some(Item { label: label.into(), key, command: c.filter(|_| !busy), ..Item::default() });
        let sort = [("Name", "Control+Alt+Super+1", Sort::Name), ("Kind", "Control+Alt+Super+2", Sort::Kind), ("Date Modified", "Control+Alt+Super+5", Sort::Modified), ("Size", "Control+Alt+Super+6", Sort::Size)];
        vec![
            title("File", vec![
                when(true, "New Finder Window", "Super+n", Command::NewWindow),
                when(true, "New Tab", "Super+t", Command::NewTab),
                when(here, "New Folder", "Shift+Super+n", Command::NewFolder),
                when(some && here, "New Folder with Selection", "Control+Super+n", Command::FolderWithSelection),
                when(some && !trash, "Open", "Super+o", Command::Open),
                if self.tabs.len() > 1 { when(true, "Close Tab", "Super+w", Command::CloseTab) } else { when(true, "Close Window", "Super+w", Command::Close) }, None,
                when(true, "Get Info", "Super+i", Command::Info),
                when(n == 1 && !trash, "Rename", "", Command::Rename),
                when(some && !trash, "Duplicate", "Super+d", Command::Duplicate),
                when(some, "Quick Look", "Super+y", Command::QuickLook), None,
                if trash { when(some, "Put Back", "Super+BackSpace", Command::PutBack) } else { when(some, "Move to Trash", "Super+BackSpace", Command::Trash) },
                when(true, "Empty Trash…", "Shift+Super+BackSpace", Command::EmptyTrash), None,
                title("Tags", if some && !trash { self.tag_rows() } else { vec![] }), None,
                when(!trash, "Find", "Super+f", Command::Find),
            ]),
            title("Edit", vec![
                when(undo, "Undo", "Super+z", Command::Undo),
                when(redo, "Redo", "Shift+Super+z", Command::Redo), None,
                when(some, "Copy", "Super+c", Command::Copy),
                when(some, "Copy as Pathname", "Alt+Super+c", Command::CopyPath),
                when(here, "Paste", "Super+v", Command::Paste),
                when(here, "Move Items Here", "Alt+Super+v", Command::MoveHere),
                when(true, "Select All", "Super+a", Command::SelectAll),
                when(some, "Deselect All", "Alt+Super+a", Command::DeselectAll),
            ]),
            title("View", vec![
                mark(self.style == Style::Icons, "as Icons", "Super+1", Command::Style(Style::Icons)),
                mark(self.style == Style::List, "as List", "Super+2", Command::Style(Style::List)),
                mark(self.style == Style::Columns, "as Columns", "Super+3", Command::Style(Style::Columns)), None,
                title("Sort By", if self.style == Style::Columns { vec![] } else { sort.map(|(l, k, s)| mark(self.sort.0 == s, l, k, Command::Sort(s))).into() }), None,
                when(true, if self.has_sidebar() { "Hide Sidebar" } else { "Show Sidebar" }, "Control+Super+s", Command::Sidebar),
                when(self.tabs.len() == 1, if self.tab_bar || self.tabs.len() > 1 { "Hide Tab Bar" } else { "Show Tab Bar" }, "Shift+Super+t", Command::TabBar),
                when(true, if (self.style == Style::Columns && self.last_column) || (self.style != Style::Columns && self.beside.to > 0.) { "Hide Preview" } else { "Show Preview" }, "Shift+Super+p", Command::Preview),
                when(true, if self.path_bar { "Hide Path Bar" } else { "Show Path Bar" }, "Alt+Super+p", Command::PathBar),
                when(true, if self.status_bar { "Hide Status Bar" } else { "Show Status Bar" }, "Super+/", Command::StatusBar), None,
                // The Finder has no row for this, only the key: Shift, Command and the period
                when(true, if self.hidden { "Hide Hidden Files" } else { "Show Hidden Files" }, "Shift+Super+.", Command::Hidden),
            ]),
            title("Go", vec![
                when(self.can(false), "Back", "Super+[", Command::Back),
                when(self.can(true), "Forward", "Super+]", Command::Forward),
                when(self.real() && self.path().parent().is_some() || n == 1, "Enclosing Folder", "Super+Up", Command::Up), None,
                when(true, "Recents", "Shift+Super+f", Command::Recents),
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
        next = self.bars.iter().chain([&self.sidebar, &self.beside, &self.tab_line]).chain(self.tabs.iter().map(|t| &t.wide)).fold(next, |n, b| shorter(n, b.next()));
        let shade = cairo::LinearGradient::new(0., 0., 0., TOP);
        let moved = self.style == Style::Icons && self.panes[0].scroll > 0.;
        for (at, alpha) in [(0., 1.), (0.75, 0.9), (1., 0.)] {
            shade.add_color_stop_rgba(at, back.0, back.1, back.2, if moved { alpha } else { 1. });
        }
        c.rectangle(0., 0., self.size.0, TOP);
        if c.set_source(&shade).is_ok() {
            let _ = c.fill();
        }
        draw::fill(c, rect(0., 0., self.split(), self.size.1), 0., back);
        if self.style == Style::List {
            self.paint_header(c);
        }
        next = shorter(next, self.paint_toolbar(c));
        self.paint_scopes(c, back);
        self.paint_tabs(c, back);
        self.paint_preview(c, back);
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
            if r.y > self.size.1 || r.y + r.h < 0. {
                continue;
            }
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
                        if n == 0 {
                            let ring = self.ground();
                            self.dots(c, &e, (middle - w / 2. - 12. - 4. * e.tags.len().min(3) as f64).max(r.x), y + 8.5, ring);
                        }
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
            let ring = if chosen { grey_or(look, front) } else { self.ground() };
            let named = |s: &Self, c: &Context, e: &Entry, name: Rect, line: f64| {
                let room = if e.tags.is_empty() { name.w } else { name.w - 24. };
                let x = draw::text(c, &middle(&e.shown, room, 13.), 13., "", (name.x, line), None, ink);
                s.dots(c, e, name.x + x + 6., line - 4.5, ring);
            };
            if self.style == Style::Columns {
                self.icon(c, &e, rect(r.x + 16., r.y + 2., 16., 16.));
                if !edited {
                    named(self, c, &e, name, line);
                }
                if e.folder {
                    symbols::menu(c, "fi-chevron-forward", r.x + r.w - 19., r.y + r.h / 2., if chosen && front { on(1.) } else { look.secondary() });
                }
                continue;
            }
            let second = if chosen && front { on(0.8) } else { look.secondary() };
            if e.folder {
                let _ = c.save();
                c.translate(name.x - 26.5, r.y + r.h / 2. + 0.5);
                if e.open {
                    c.rotate(std::f64::consts::FRAC_PI_2);
                }
                symbols::menu(c, "chevron", 0., 0., second);
                let _ = c.restore();
            }
            self.icon(c, &e, rect(name.x - 19., r.y + 2., 16., 16.));
            if !edited {
                named(self, c, &e, name, line);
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
        let slides = self.panes[pane].change.as_ref().map(|m| (m.at, m.count, m.slides, m.way.now(), m.gone.clone()));
        // The room between the rows that move apart or together
        let gap = |s: &Self, at: usize, count: usize, part: f64| {
            let r = s.cell(pane, at).moved(0., -s.panes[pane].scroll);
            let r = rect(r.x, r.y, r.w, r.h * count as f64);
            let _ = c.save();
            c.rectangle(r.x, r.y, r.w, r.h * part);
            c.clip();
            r.h
        };
        if let Some((at, count, moving, way, gone)) = slides.as_ref().filter(|s| !s.4.is_empty()) {
            let height = gap(self, *at, *count, 1. - way);
            if *moving {
                c.translate(0., height * way);
            }
            let (change, chosen) = (self.panes[pane].change.take(), std::mem::take(&mut self.panes[pane].chosen));
            self.panes[pane].entries.splice(at..at, gone.iter().cloned());
            let seen = self.seen(pane);
            self.paint_items(c, pane, seen.start.max(*at)..seen.end.min(at + count).max(seen.start.max(*at)));
            self.panes[pane].entries.drain(*at..at + count);
            (self.panes[pane].change, self.panes[pane].chosen) = (change, chosen);
            let _ = c.restore();
        }
        match slides {
            Some((at, count, _, way, gone)) if gone.is_empty() && at < seen.end && at + count > seen.start => {
                self.paint_items(c, pane, seen.start..at.max(seen.start));
                gap(self, at, count, way);
                self.paint_items(c, pane, at.max(seen.start)..(at + count).min(seen.end));
                let _ = c.restore();
                self.paint_items(c, pane, (at + count).min(seen.end)..seen.end);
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
        draw::fill(c, rect(self.split(), self.top(), self.width(), HEADER), 0., if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) });
        for (i, col) in COLUMNS.iter().enumerate() {
            let (a, b) = self.column(i);
            let sorting = self.sorting(&self.panes[0].source);
            let sorted = sorting.is_some_and(|s| s.0 == col.1);
            let x = if i == 0 { self.split() + 45. } else { a + 5. };
            draw::text(c, col.0, 11., if sorted { "Semi-Bold" } else { "" }, (x, self.top() + 17.5), Some(b - x - 20.), if sorted { look.label() } else { look.secondary() });
            if sorted {
                symbols::menu(c, if sorting.is_some_and(|s| s.1) { "chevron-up" } else { "chevron-down" }, b - 13., self.top() + 13.5, look.secondary());
            }
            if i < 3 {
                draw::fill(c, rect(b - 1., self.top() + 4., 1., 19.), 0., look.separator());
            }
        }
    }

    /// The chosen file beside the others, or the folder. Places, sizes and texts are the Finder's (observed); how a file without a picture looks is ours.
    fn paint_preview(&mut self, c: &Context, back: Rgba) {
        let Some(r) = self.preview_at() else { return };
        let look = self.look;
        let _ = c.save();
        c.rectangle(r.x.max(self.split()), r.y, r.x + r.w - r.x.max(self.split()), r.h);
        c.clip();
        draw::fill(c, r, 0., back);
        if self.style != Style::Columns {
            draw::fill(c, rect(r.x, r.y, 1., r.h), 0., look.separator());
        }
        let many = self.pane().chosen.len();
        let entry = self.entry().cloned().or_else(|| folder::entry(self.path()).or_else(|| root(self.path())).filter(|_| many == 0 && self.real()));
        let (Some(e), Some(path)) = (entry, self.previewed()) else {
            if many > 1 {
                draw::centred(c, &format!("{many} items"), 13., "", r.x + r.w / 2., r.y + r.h / 2., r.w - 20., look.secondary());
            }
            let _ = c.restore();
            return;
        };
        let shown = self.shown.take().filter(|s| s.path == path);
        let (x, w) = (r.x + 10., r.w - 20.);
        let mut y = if e.folder {
            self.icon(c, &e, rect(x, r.y + 20., 48., 48.));
            draw::text(c, &title(&path), 13., "Semi-Bold", (x + 58., r.y + 39.), Some(w - 58.), look.label());
            draw::text(c, "Folder", 13., "", (x + 58., r.y + 60.), Some(w - 58.), look.secondary());
            r.y + 88.
        } else {
            let room = rect(x, r.y + 10., w, 205.);
            match shown.as_ref().map(|s| &s.preview) {
                Some(super::look::Preview::Picture(p)) => _ = super::look::picture(c, p, room, 6.),
                Some(super::look::Preview::Text(t)) => super::look::page(c, t, rect(room.x + (room.w - 158.) / 2., room.y, 158., room.h), 5., 10., 6.),
                _ => self.icon(c, &e, rect(room.x + (room.w - 128.) / 2., room.y + 38., 128., 128.)),
            }
            draw::text(c, &middle(&e.shown, w, 13.), 13., "Semi-Bold", (x, r.y + 256.), None, look.label());
            draw::text(c, &format!("{} - {}", e.kinds.last().map_or("", |k| k), folder::size(e.size)), 13., "", (x, r.y + 277.), Some(w), look.secondary());
            r.y + 288.
        };
        draw::text(c, "Information", 13., "Semi-Bold", (x, y + 13.), None, look.label());
        y += 21.;
        let now = super::clock::seconds(std::time::SystemTime::now());
        let rows: Vec<_> = shown.as_ref().and_then(|s| s.created).map(|t| ("Created", t)).into_iter().chain([("Modified", e.modified)]).collect();
        for (i, (name, at)) in rows.iter().enumerate() {
            let left = draw::text(c, name, 11., "Medium", (x, y + 14.), None, look.secondary());
            let dates = folder::dates(*at, now, self.day24);
            let width = |t: &str| draw::width(t, 11., "Medium");
            let date = folder::fitting(&dates, w - left - 6., width);
            draw::text(c, date, 11., "Medium", (x + w - width(date), y + 14.), None, look.label());
            if i + 1 < rows.len() {
                draw::fill(c, rect(x, y + 21., w, 1.), 0., look.separator());
            }
            y += 23.;
        }
        if !e.tags.is_empty() {
            draw::text(c, "Tags", 13., "Semi-Bold", (x, y + 23.), None, look.label());
            y += 44.;
            for t in e.tags.iter() {
                self.dot(c, t, x + 5., y, 4., None);
                draw::text(c, t, 13., "", (x + 16., y + 4.5), Some(w - 16.), look.label());
                y += 20.;
            }
        }
        let _ = c.restore();
        self.shown = shown;
    }
    /// Where files are searched.
    fn paint_scopes(&self, c: &Context, back: Rgba) {
        if !self.scoped() {
            return;
        }
        let look = self.look;
        let home = matches!(self.pane().source, Source::Search { home: true, .. });
        draw::fill(c, rect(self.split(), self.below_tabs(), self.width(), BAR), 0., back);
        draw::text(c, "Search:", 11., "", (self.split() + 14., self.below_tabs() + 18.), None, look.secondary());
        for (r, name, at_home) in self.scopes() {
            if home == at_home {
                draw::fill(c, r, 10., look.quaternary());
            }
            draw::text(c, &name, 11., "Medium", (r.x + 8., r.y + 14.), None, look.label());
        }
        draw::fill(c, rect(self.split(), self.below_tabs() + BAR - 1., self.width(), 1.), 0., look.separator());
    }
    fn ground(&self) -> Rgba {
        if self.look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) }
    }
    /// A tag's circle.
    fn dot(&self, c: &Context, tag: &str, x: f64, y: f64, radius: f64, ring: Option<Rgba>) {
        let known = TAGS.iter().find(|t| t.0 == tag).map(|t| t.1[self.look.dark as usize]);
        if let Some(ring) = ring {
            draw::circle(c, x, y, radius + 1., ring);
        }
        match known {
            Some((r, g, b)) => draw::circle(c, x, y, radius, (r as f64 / 255., g as f64 / 255., b as f64 / 255., 1.)),
            None => {
                draw::colour(c, self.look.secondary());
                c.new_path();
                c.arc(x, y, radius - 0.5, 0., std::f64::consts::TAU);
                c.set_line_width(1.);
                let _ = c.stroke();
            }
        }
    }
    /// The last three tags of a file, one half over the other, with their left end here.
    fn dots(&self, c: &Context, e: &Entry, x: f64, y: f64, ring: Rgba) {
        for (i, t) in e.tags.iter().rev().take(3).enumerate() {
            self.dot(c, t, x + 4. + 4. * i as f64, y, 4., Some(ring));
        }
    }

    fn paint_toolbar(&mut self, c: &Context) -> Option<Duration> {
        let look = self.look;
        let down = |h: Hit| self.pressed == Some(h) && self.hover == Some(h);
        let ink = |on: bool| if !on { look.tertiary() } else if look.dark { (1., 1., 1., 0.898) } else { (0., 0., 0., 0.698) };
        glass(c, look, rect(self.left() + 8., 8., 73., 36.), 18., false);
        for (i, (hit, name)) in [(Hit::Back, "fi-chevron-backward"), (Hit::Forward, "fi-chevron-forward")].into_iter().enumerate() {
            let r = rect(self.left() + 8. + 36.5 * i as f64, 8., 36.5, 36.);
            if down(hit) {
                draw::fill(c, r.grown(-3.), 15., look.quaternary());
            }
            symbols::menu(c, name, r.x + r.w / 2., 26., ink(self.can(i == 1)));
        }
        let styles = self.styles();
        if styles.x > 0. {
            glass(c, look, styles, 18., false);
        }
        for (i, name) in ["fi-square-grid-2x2", "fi-list-bullet", "fi-rectangle-split-3x1"].into_iter().enumerate() {
            let r = rect(styles.x + 37. * i as f64, styles.y, 37., 36.);
            if self.style as usize == i || down(Hit::Style(i)) {
                draw::fill(c, r.grown(-3.), 15., look.quaternary());
            }
            symbols::menu(c, name, r.x + r.w / 2., 26., ink(true));
        }
        let search = self.search_at();
        glass(c, look, search, 18., false);
        let (field, cross) = self.query_at();
        symbols::menu(c, "fi-magnifyingglass", search.x + 18.5, 26., ink(true));
        let (active, mut next) = (self.active && self.typing, None);
        if let Some(f) = &mut self.search {
            if f.text().is_empty() {
                draw::text(c, "Search", 13., "", (field.x, 30.5), None, look.tertiary());
            } else {
                symbols::menu(c, "fi-xmark-circle-fill", cross.x + 10., 26., look.secondary());
            }
            next = f.paint(c, look, field, active, false);
        } else if down(Hit::Search) {
            draw::fill(c, search.grown(-3.), 15., look.quaternary());
        }
        let r = self.action();
        if r.x > 0. {
            glass(c, look, r, 18., false);
        }
        symbols::menu(c, "fi-ellipsis", r.x + r.w / 2., 26., ink(true));
        let x = self.left() + 8. + 83.;
        let end = [styles.x, r.x, search.x].into_iter().find(|x| *x > 0.).unwrap_or(self.size.0);
        draw::text(c, &self.title(), 15., "Semi-Bold", (x, 31.), Some((end - x - 12.).max(0.)), if self.active { look.label() } else { look.secondary() });
        next
    }

    /// What is in the panes, on the window's colour.
    fn paint_files(&mut self, c: &Context) -> Option<Duration> {
        let look = self.look;
        draw::colour(c, if look.dark { (0.1176, 0.1176, 0.1176, 1.) } else { (1., 1., 1., 1.) });
        let _ = c.paint();
        let mut next = None;
        for pane in 0..self.panes.len() {
            let r = self.room(pane);
            if r.x + r.w < self.split() || r.x > self.size.0 {
                continue;
            }
            let _ = c.save();
            // Icons go on under the toolbar and fade there
            c.rectangle(r.x.max(self.split()), if self.style == Style::Icons { 0. } else { r.y }, r.w - (self.split() - r.x).max(0.), r.y + r.h - if self.style == Style::Icons { 0. } else { r.y });
            c.clip();
            next = shorter(next, self.paint_pane(c, pane));
            let _ = c.restore();
            if self.style == Style::Columns {
                draw::fill(c, rect(r.x + r.w, self.top(), 1., r.h), 0., look.separator());
            }
        }
        next
    }

    fn paint_bars(&mut self, c: &Context, back: Rgba) {
        let look = self.look;
        let bottom = self.bottom();
        if self.bars[0].now() > 0. {
            draw::fill(c, rect(self.split(), bottom, self.width(), BAR), 0., back);
            draw::fill(c, rect(self.split(), bottom, self.width(), 1.), 0., look.separator());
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
            draw::fill(c, rect(self.split(), y, self.width(), BAR), 0., back);
            draw::fill(c, rect(self.split(), y, self.width(), 1.), 0., look.separator());
            let (all, n) = (self.pane().entries.len(), self.pane().chosen.len());
            let count = if n > 0 { format!("{n} of {all} selected") } else if all == 1 { "1 item".into() } else { format!("{all} items") };
            let text = if self.free.is_empty() { count } else { format!("{count}, {} available", self.free) };
            draw::centred(c, &text, 11., "", self.split() + (self.width() - 10.) / 2., y + 18., self.width() - 20., look.secondary());
        }
        if let Some((text, part)) = &self.work {
            let y = self.size.1 - BAR;
            draw::fill(c, rect(self.split(), y, self.width(), BAR), 0., back);
            draw::fill(c, rect(self.split(), y, self.width(), 1.), 0., look.separator());
            draw::text(c, text, 11., "", (self.split() + 14., y + 18.), Some(self.width() - 214.), look.secondary());
            let end = self.split() + self.width();
            symbols::menu(c, "fi-xmark-circle-fill", end - 18., y + 14., look.secondary());
            let r = rect(end - 188., y + 11., 150., 6.);
            draw::fill(c, r, 3., look.track());
            draw::fill(c, rect(r.x, r.y, (r.w * part.clamp(0., 1.)).max(6.), 6.), 3., look.accent());
        }
    }

    fn paint_sidebar(&self, c: &Context) {
        let look = self.look;
        let _ = c.save();
        c.translate(self.split() - SPLIT, 0.);
        if self.split() > 0. {
            self.paint_places(c);
        }
        let _ = c.restore();
        // The window's buttons stay
        let over = matches!(self.hover, Some(Hit::Close | Hit::Minimize | Hit::Zoom));
        for (i, (name, hit)) in [("close", Hit::Close), ("minimize", Hit::Minimize), ("zoom", Hit::Zoom)].into_iter().enumerate() {
            let state = if over && self.pressed == Some(hit) { "pressed" } else if over { "hovered" } else if self.active { "idle" } else { "inactive" };
            controls::window_button(c, look, name, state, (19. + 23. * i as f64, 19.));
        }
    }
    fn paint_places(&self, c: &Context) {
        let look = self.look;
        glass(c, look, rect(8., 8., SPLIT - 8., self.size.1 - 16.), 18., true);
        let trash = self.in_trash();
        let end = self.size.1 - 8.;
        // The longest place that holds this folder
        let here = self.sides.iter().enumerate().filter(|(_, s)| match &self.pane().source {
            Source::Folder => s.path.as_deref() == Some(self.path()),
            Source::Recents => s.goes == Some(Command::Recents),
            Source::Tagged(t) => s.goes == Some(Command::Tagged(t.clone())),
            Source::Search { .. } => false,
        } || (trash && s.icon == "fi-trash")).map(|(i, _)| i).next();
        // They go on below the buttons and to the end of the glass
        c.rectangle(8., TOP - 8., SPLIT - 8., end - TOP + 8.);
        c.clip();
        for (i, (s, r)) in self.sides.iter().zip(self.sides_at()).enumerate() {
            let y = r.y + r.h / 2.;
            if s.goes.is_none() {
                draw::text(c, &s.title, 13., "", (22., y + 4.5), Some(SPLIT - 44.), look.secondary());
                continue;
            }
            if here == Some(i) || self.pressed == Some(Hit::Side(i)) || self.target == Some(Hit::Side(i)) {
                draw::fill(c, r, 8., look.quaternary());
            }
            if let Some(Command::Tagged(t)) = &s.goes {
                self.dot(c, t, 38., y, 5., None);
                draw::text(c, &s.title, 13., "", (52., y + 4.5), Some(SPLIT - 72.), look.label());
                continue;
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
fn is_trash(p: &Path) -> bool {
    p.starts_with(crate::apps::data_home().join("Trash")) || p.ancestors().any(|a| crate::trash::disk_of(a).is_some())
}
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
        if k.plain == Key::Tab && k.down & 4 != 0 {
            return Some(Command::TurnTab(k.down & SHIFT == 0));
        }
        // Control and Command together have their own
        if k.down & COMMAND == COMMAND {
            let Key::Text(t) = &k.plain else { return None };
            return Some(match (t.to_lowercase().as_str(), k.down & 8 != 0) {
                ("n", false) => Command::FolderWithSelection,
                ("s", false) => Command::Sidebar,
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
                ("f", false, false) if !self.in_trash() => Command::Find,
                ("f", true, false) => Command::Recents,
                ("w", false, false) => if self.tabs.len() > 1 { Command::CloseTab } else { Command::Close },
                ("w", true, false) => Command::Close,
                ("t", false, false) => Command::NewTab,
                ("t", true, false) => Command::TabBar,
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
                ("p", true, false) => Command::Preview,
                ("y", false, false) => Command::QuickLook,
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

impl Tab {
    fn new(path: &Path) -> Self {
        Self { panes: vec![Pane::new(path)], focus: 0, across: 0., past: vec![], future: vec![], style: Style::Icons, sort: (Sort::Name, true), recent: None, search: None, typing: false, wide: Ease::new(0.) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabs_keep_what_is_theirs() {
        let mut f = Finder::new(Look { dark: true, plain: false, scale: 1. }, Path::new("src"));
        f.go(Path::new("src/finder"));
        f.new_tab(Path::new("test"));
        f.style = Style::List;
        assert!((f.tabs(), f.tab, f.path(), f.can(false)) == (2, 1, Path::new("test"), false));
        f.turn_tab(true);
        assert!((f.tab, f.path(), f.can(false), f.style == Style::Icons) == (0, Path::new("src/finder"), true, true));
        // One before it goes: this one stays in front
        f.new_tab(Path::new("examples"));
        assert!(f.close_tab(0).is_empty() && f.path() == Path::new("examples") && f.tab == 0);
        f.close_this_tab();
        assert!(f.path() == Path::new("test") && f.style == Style::List && f.tabs() == 1 && f.close_this_tab().is_empty());
    }

    #[test]
    fn one_row_slides() {
        let all: Vec<Entry> = folder::read(Path::new("src/finder"), false).unwrap();
        let mut less = all.clone();
        less.remove(2);
        let came = Change::between(&less, &all, true).unwrap();
        assert!(came.at == 2 && came.gone.is_empty() && came.off(1, 20.) == 0. && came.off(3, 20.) < -15.);
        let went = Change::between(&all, &less, true).unwrap();
        assert!(went.at == 2 && went.gone.len() == 1 && went.off(2, 20.) > 15.);
        less.remove(0);
        assert!(Change::between(&all, &less, true).is_none() && Change::between(&all, &all, true).is_none());
    }
    #[test]
    fn a_folder_that_goes_while_a_row_slides() {
        let dir = Path::new("src/finder");
        let all = folder::read(dir, false).unwrap();
        let mut f = Finder::new(Look { dark: true, plain: false, scale: 1. }, dir);
        f.style = Style::List;
        f.read(&Source::Folder, dir, Ok(all.clone()));
        f.read(&Source::Folder, dir, Ok(all[..all.len() - 1].to_vec()));
        assert!(f.panes[0].change.is_some());
        let picture = draw::canvas(920., 436., 1.).unwrap();
        f.paint(&Context::new(&picture).unwrap());
        f.read(&Source::Folder, dir, Err("gone".into()));
        f.paint(&Context::new(&picture).unwrap());
        assert!(f.panes[0].change.is_none() && f.panes[0].entries.is_empty());
    }
    #[test]
    fn a_folder_opens_in_the_list() {
        let (dir, within) = (Path::new("src"), Path::new("src/finder"));
        let mut f = Finder::new(Look { dark: true, plain: false, scale: 1. }, dir);
        f.style = Style::List;
        f.read(&Source::Folder, dir, folder::read(dir, false).map_err(|e| e.to_string()));
        let n = f.panes[0].entries.len();
        let at = f.panes[0].entries.iter().position(|e| e.shown == "finder").unwrap();
        f.unfold(0, at, true);
        assert!(f.panes[0].entries.len() == n && f.panes[0].entries[at].open);
        let inside = folder::read(within, false).unwrap();
        let more = inside.len();
        f.read(&Source::Folder, within, Ok(inside));
        let p = &f.panes[0];
        assert!(p.entries.len() == n + more && p.entries[at + 1].depth == 1 && p.entries[at + 1].name.to_str().unwrap().starts_with("finder/"));
        // What is in a chosen folder isn't meant twice
        assert_eq!(p.change.as_ref().map(|c| (c.at, c.count, c.slides)), Some((at + 1, more, false)));
        f.panes[0].chosen = [at, at + 1].into();
        assert_eq!((f.chosen(), f.called(&within.join("view.rs")).unwrap()), (vec![within.to_path_buf()], "finder/view.rs".into()));
        f.unfold(0, at, false);
        assert!(f.panes[0].entries.len() == n && f.panes[0].chosen == [at].into());
    }
    #[test]
    fn a_search_is_one_step_back() {
        let mut f = Finder::new(Look { dark: true, plain: false, scale: 1. }, Path::new("src"));
        f.find();
        for t in ["a", "ab"] {
            f.search = Some(Field::new(t, false).bare());
            assert_eq!(f.seek(None).len(), 1);
        }
        assert!(f.pane().source == Source::Search { text: "ab".into(), home: true } && f.past.len() == 1 && f.scope() == Some("src".into()));
        f.seek(Some(false));
        assert!(f.path() == Path::new("src") && !f.real());
        f.back(false);
        assert!(f.path() == Path::new("src") && f.real() && f.search.is_none());
        f.back(true);
        assert!(f.search.as_ref().is_some_and(|s| s.text() == "ab") && f.scope().is_some());
    }
}
