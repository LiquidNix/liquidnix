//! Get Info: one window for each item. Places and texts are those of the Finder's own window; the title bar above
//! is the one every window gets from the plugin, so everything here is 32 higher than in that file.
use crate::{
    ease::Ease,
    apps::{self, Icons}, clock, controls, draw::{self, Look, rect}, files, folder::{self, Entry}, settings, symbols, view,
    window::{App, Event, Wish}, keys::Key,
};
use calloop::channel::Sender;
use std::{
    fs, os::unix::fs::MetadataExt, path::{Path, PathBuf}, process::Command, sync::{Arc, Mutex, atomic::{AtomicBool, Ordering::Relaxed}},
    time::{Duration, SystemTime},
};

/// Not the Finder's own: this window has the ordinary title bar. The Dock knows that it is the Finder's (apps::find).
pub const ID: &str = "liquidnix-finder-info";
const WIDTH: f64 = 265.;
/// Under the header. The Finder has its field for tags here, 35 high, which we don't have.
const FIRST: f64 = 51.;
/// A closed section.
const CLOSED: f64 = 20.;
const ROW: f64 = 14.;
const SECTIONS: [&str; 4] = ["General:", "Open with:", "Preview:", "Sharing & Permissions:"];
/// The next window has them as people left them in the last one.
static OPEN: Mutex<[bool; 4]> = Mutex::new([true, false, true, false]);

pub enum Message {
    /// Bytes, the same on disk, and how many things are in it; whether that is all.
    Size(u64, u64, u64, bool),
    OpensWith(String),
    Themes(apps::Themes),
    Icon(apps::Warm),
    Settings,
    /// Something in its folder has changed.
    Again,
}

pub struct Info {
    path: PathBuf,
    entry: Entry,
    meta: fs::Metadata,
    size: Option<(u64, u64, u64, bool)>,
    opens: String,
    icons: Option<Icons>,
    asked: bool,
    open: [bool; 4],
    /// How far each is open: 0.15 s, as _setExpandedPriv: has it (0x10016ae64).
    ways: [Ease; 4],
    look: Look,
    day24: bool,
    to: Sender<Message>,
    over: Arc<AtomicBool>,
}

impl Info {
    pub fn new(path: PathBuf, (entry, meta): (Entry, fs::Metadata), look: Look, to: Sender<Message>) -> Self {
        let over = Arc::new(AtomicBool::new(false));
        let say = to.clone();
        std::thread::spawn(move || say.send(Message::Themes(Icons::look(None))));
        let say = to.clone();
        settings::watch(move || _ = say.send(Message::Settings));
        let (say, p, stop) = (to.clone(), path.clone(), over.clone());
        std::thread::spawn(move || measure(&p, &stop, |b, d, n, all| _ = say.send(Message::Size(b, d, n, all))));
        let (say, mime) = (to.clone(), entry.mime.to_string());
        std::thread::spawn(move || {
            let out = Command::new("xdg-mime").args(["query", "default", &mime]).output();
            let id = out.map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".desktop").to_string()).unwrap_or_default();
            say.send(Message::OpensWith(if id.is_empty() { "None".into() } else { apps::find(&apps::load_apps(), &id).name }))
        });
        if let Some(dir) = path.parent() {
            let (say, first) = (to.clone(), AtomicBool::new(true));
            // The first reading is the one we have
            folder::watch(vec![dir.into()], over.clone(), move |_| first.swap(false, Relaxed) || say.send(Message::Again).is_ok());
        }
        let open = *OPEN.lock().unwrap();
        Self { path, entry, meta, size: None, opens: String::new(), icons: None, asked: false, open, ways: open.map(|o| Ease::new(o as u8 as f64)), look, day24: settings::on("clock.24h"), to, over }
    }

    fn general(&self) -> Vec<(&'static str, String)> {
        let place: Vec<String> = self.path.parent().into_iter().flat_map(|p| p.ancestors()).map(view::title).collect();
        let place: Vec<String> = place.into_iter().rev().collect();
        let mut all = vec![("Kind:", self.entry.kinds.first().cloned().unwrap_or_default()), ("Size:", self.size_text())];
        if self.path.parent().is_some() {
            all.push(("Where:", place.join(" ▸ ")));
        }
        if let Ok(t) = self.meta.created() {
            all.push(("Created:", self.date(clock::seconds(t))));
        }
        all.push(("Modified:", self.date(self.entry.modified)));
        if self.entry.link && let Ok(to) = fs::read_link(&self.path) {
            all.push(("Original:", to.to_string_lossy().into()));
        }
        all
    }
    fn date(&self, at: i64) -> String {
        let t = clock::local(at);
        clock::format(&t, if self.day24 { "%B %-d, %Y at %H:%M" } else { "%B %-d, %Y at %-I:%M %p" })
    }
    fn size_text(&self) -> String {
        let Some((bytes, disk, items, all)) = self.size else { return "Calculating size…".into() };
        let exact = match bytes { 0 => "Zero bytes".into(), 1 => "1 byte".into(), n => format!("{} bytes", grouped(n)) };
        let text = format!("{exact} ({} on disk)", folder::size(disk));
        match (self.entry.folder, all) {
            (true, true) => format!("{text} for {} item{}", grouped(items), if items == 1 { "" } else { "s" }),
            (true, false) => format!("{text}…"),
            _ => text,
        }
    }
    fn rights(&self) -> Vec<(String, &'static str)> {
        let mode = self.meta.mode();
        let me = rustix::process::getuid().as_raw() == self.meta.uid();
        let owner = named("/etc/passwd", self.meta.uid());
        vec![
            (if me { format!("{owner} (Me)") } else { owner }, privilege(mode >> 6)),
            (named("/etc/group", self.meta.gid()), privilege(mode >> 3)),
            ("everyone".into(), privilege(mode)),
        ]
    }
    /// The top of each section, and the end of the last.
    fn tops(&self) -> [f64; 5] {
        let mut tops = [FIRST; 5];
        for i in 0..4 {
            tops[i + 1] = tops[i] + CLOSED + (27. + self.body(i) + 6. - CLOSED) * self.ways[i].now();
        }
        tops
    }
    fn body(&self, section: usize) -> f64 {
        match section {
            0 => self.general().iter().map(|r| controls::label_height(&r.1, 11., "", 179.)).sum(),
            1 => 20.,
            2 => 128.,
            _ => ROW * 4. + 6.,
        }
    }
    fn header(&self, p: (f64, f64)) -> Option<usize> {
        let tops = self.tops();
        (0..4).find(|i| rect(0., tops[*i] + 3., WIDTH, CLOSED - 3.).has(p))
    }
    fn icon(&mut self, c: &cairo::Context, at: draw::Rect) {
        let name = view::icon_name(&self.entry, self.icons.as_ref());
        let Some(icons) = &self.icons else { return };
        let sizes = icons.get(&name);
        if !sizes.is_empty() {
            draw::image(c, sizes, at.grown(-at.w * (1. - icons.scale(&name)) / 2.), 1.);
        } else if !std::mem::replace(&mut self.asked, true) {
            let to = self.to.clone();
            icons.warm([name.as_str()].into_iter(), move |i| to.send(Message::Icon(i)).is_ok());
        }
    }
}

pub fn known(path: &Path) -> Option<(Entry, fs::Metadata)> {
    let meta = fs::metadata(path).or_else(|_| fs::symlink_metadata(path)).ok()?;
    let entry = folder::entry(path).or_else(|| folder::entry(&path.join("home")).map(|e| Entry { shown: view::title(path), modified: meta.mtime(), link: false, ..e }))?;
    Some((entry, meta))
}

/// Everything in it, without following links or going to other disks. Says how far it is now and then.
fn measure(path: &Path, over: &AtomicBool, mut say: impl FnMut(u64, u64, u64, bool)) {
    let Ok(top) = fs::metadata(path).or_else(|_| fs::symlink_metadata(path)) else { return };
    let (mut bytes, mut disk, mut items, mut last) = (0, 0, 0, SystemTime::now());
    if !top.is_dir() {
        return say(top.size(), top.blocks() * 512, 0, true);
    }
    // A file with several names counts once
    let mut seen = std::collections::HashSet::new();
    let mut folders = vec![path.to_path_buf()];
    while let Some(dir) = folders.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            if over.load(Relaxed) {
                return;
            }
            let Ok(m) = e.metadata() else { continue };
            items += 1;
            if m.is_dir() {
                if m.dev() == top.dev() {
                    folders.push(e.path());
                }
                continue;
            }
            if m.nlink() < 2 || seen.insert((m.dev(), m.ino())) {
                (bytes, disk) = (bytes + m.size(), disk + m.blocks() * 512);
            }
            if last.elapsed().is_ok_and(|t| t > Duration::from_millis(300)) {
                last = SystemTime::now();
                say(bytes, disk, items, false);
            }
        }
    }
    say(bytes, disk, items, true)
}

fn grouped(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (i, d) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(d);
    }
    out
}
fn privilege(bits: u32) -> &'static str {
    match (bits & 4 != 0, bits & 2 != 0) {
        (true, true) => "Read & Write",
        (true, false) => "Read only",
        (false, true) => "Write only (Drop Box)",
        _ => "No Access",
    }
}
/// The name for a number in /etc/passwd or /etc/group.
fn named(file: &str, id: u32) -> String {
    let text = fs::read_to_string(file).unwrap_or_default();
    let found = text.lines().find_map(|l| {
        let mut parts = l.split(':');
        let name = parts.next()?;
        (parts.nth(1)?.parse() == Ok(id)).then(|| name.to_string())
    });
    found.unwrap_or_else(|| id.to_string())
}

impl App for Info {
    type Message = Message;

    fn size(&self) -> (f64, f64) {
        (WIDTH, self.tops()[4].ceil())
    }
    fn paint(&mut self, c: &cairo::Context, _: bool) -> Option<Duration> {
        let look = self.look;
        let grey = if look.dark { 30. / 255. } else { 1. };
        draw::colour(c, (grey, grey, grey, 1.));
        let _ = c.paint();
        // The picture is 32 in a view of 42
        self.icon(c, rect(11., 11., 32., 32.));
        let size = self.size.map_or(if self.entry.folder { "--".into() } else { folder::size(self.entry.size) }, |s| folder::size(s.0));
        let wide = draw::width(&size, 13., "");
        draw::text(c, &size, 13., "", (257. - wide, 22.), None, look.label());
        draw::text(c, &self.entry.shown, 13., "Bold", (49., 22.), Some(257. - wide - 8. - 49.), look.label());
        let dates = folder::dates(self.entry.modified, clock::seconds(SystemTime::now()), self.day24);
        let at = draw::text(c, "Modified: ", 11., "", (49., 39.), None, look.secondary());
        draw::text(c, folder::fitting(&dates, 208. - at, |t| draw::width(t, 11., "")), 11., "", (49. + at, 39.), Some(208. - at), look.secondary());
        let tops = self.tops();
        for (i, title) in SECTIONS.iter().enumerate() {
            let y = tops[i];
            draw::line(c, 0., y + 1.5, WIDTH, look.separator());
            let _ = c.save();
            c.translate(13.5, y + 12.5);
            let way = self.ways[i].now();
            c.rotate(std::f64::consts::FRAC_PI_2 * way);
            symbols::menu(c, "chevron", 0., 0., look.secondary());
            let _ = c.restore();
            draw::text(c, title, 11., "", (22., y + 17.), None, look.label());
            if way == 0. {
                continue;
            }
            let _ = c.save();
            c.rectangle(0., y + CLOSED, WIDTH, tops[i + 1] - y - CLOSED);
            c.clip();
            let mut y = y + 27.;
            match i {
                0 => {
                    for (name, value) in self.general() {
                        draw::text(c, name, 11., "", (68. - draw::width(name, 11., ""), y + 11.), None, look.label());
                        y += controls::label(c, &value, 11., "", (72., y), 179., look.label());
                    }
                }
                1 => _ = draw::text(c, &self.opens, 13., "", (16., y + 14.), Some(233.), look.label()),
                2 => self.icon(c, rect((WIDTH - 128.) / 2., y, 128., 128.)),
                _ => {
                    let you = match (rustix::fs::access(&self.path, rustix::fs::Access::READ_OK).is_ok(), rustix::fs::access(&self.path, rustix::fs::Access::WRITE_OK).is_ok()) {
                        (true, true) => "You can read and write",
                        (true, false) => "You can only read",
                        (false, true) => "You can only write",
                        _ => "You have no access",
                    };
                    draw::text(c, you, 11., "", (16., y + 11.), None, look.label());
                    y += ROW + 6.;
                    for (who, what) in self.rights() {
                        draw::text(c, &who, 11., "", (16., y + 11.), Some(110.), look.label());
                        draw::text(c, what, 11., "", (134., y + 11.), Some(115.), look.label());
                        y += ROW;
                    }
                }
            }
            let _ = c.restore();
        }
        self.ways.iter().find_map(Ease::next)
    }
    fn event(&mut self, event: Event<Message>, wish: &mut Wish) {
        wish.redraw = true;
        match event {
            Event::Press(at, _) => {
                if let Some(i) = self.header(at) {
                    self.open[i] = !self.open[i];
                    self.ways[i].go(self.open[i] as u8 as f64, 0.15);
                    *OPEN.lock().unwrap() = self.open;
                }
            }
            Event::Key(k) if k.down & view::COMMAND != 0 && matches!(&k.plain, Key::Text(t) if t.eq_ignore_ascii_case("w")) => wish.close = true,
            Event::Look(look) => self.look = look,
            Event::Close => wish.close = true,
            Event::Message(m) => match m {
                Message::Size(b, d, n, all) => self.size = Some((b, d, n, all)),
                Message::OpensWith(a) => self.opens = a,
                Message::Themes(t) => (self.icons, self.asked) = (Some(Icons::of(t)), false),
                Message::Icon(i) => if let Some(icons) = &mut self.icons { icons.warmed(i) },
                Message::Settings => {
                    draw::set_accent(&settings::text("look.accent"));
                    self.day24 = settings::on("clock.24h");
                    self.look = crate::hypr::monitor(None).look;
                }
                // Gone, or with another name: there is nothing left to tell
                Message::Again => match known(&self.path) {
                    Some((e, m)) => {
                        if !e.folder {
                            self.size = Some((m.size(), m.blocks() * 512, 0, true));
                        }
                        (self.entry, self.meta) = (e, m);
                    }
                    None => wish.close = true,
                },
            },
            _ => wish.redraw = false,
        }
        if wish.close {
            self.over.store(true, Relaxed);
        }
    }
}
impl Drop for Info {
    fn drop(&mut self) {
        self.over.store(true, Relaxed);
    }
}
pub fn title(path: &Path) -> String {
    format!("{} Info", path.file_name().map_or_else(|| view::title(path), files::shown))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn what_is_in_a_folder() {
        let dir = std::env::temp_dir().join(format!("liquidnix-info-{}", std::process::id()));
        fs::create_dir_all(dir.join("in")).unwrap();
        fs::write(dir.join("a"), "12345").unwrap();
        fs::hard_link(dir.join("a"), dir.join("in/same")).unwrap();
        std::os::unix::fs::symlink("/usr", dir.join("in/away")).unwrap();
        let mut last = (0, 0, false);
        measure(&dir, &AtomicBool::new(false), |b, _, n, all| last = (b, n, all));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(last, (5 + 4, 4, true), "the file once, the link as itself");
    }
    #[test]
    fn as_the_finder_writes_them() {
        assert_eq!([0, 999, 1000, 1_234_567].map(grouped), ["0", "999", "1,000", "1,234,567"]);
        assert_eq!([6, 4, 2, 0].map(privilege), ["Read & Write", "Read only", "Write only (Drop Box)", "No Access"]);
        assert_eq!(named("/etc/passwd", 0), "root");
    }
}
