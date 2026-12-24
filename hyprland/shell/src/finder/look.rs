//! What is in a file, without opening it: the picture for the preview beside the files, and Quick Look's window. Programs that the installer brings
//! read the files (ffmpeg, rsvg-convert, pdftoppm), each in a process of its own.
use super::{clock, folder::{self, Entry}, info, settings, view};
use crate::{apps::{self, Icons}, draw::{self, Look, Rect, rect}, hypr, keys::Key, window::{App, Event, Pressed, Wish}};
use calloop::channel::Sender;
use cairo::ImageSurface;
use std::{fs, io::Read, path::{Path, PathBuf}, process::{Command, Stdio}, time::Duration};

/// As it comes from the thread that reads it.
pub enum Seen {
    /// A PNG.
    Picture(Vec<u8>),
    Text(String),
    Nothing,
}
/// To draw.
pub enum Preview {
    Picture(ImageSurface),
    Text(String),
    Nothing,
}
impl From<Seen> for Preview {
    fn from(s: Seen) -> Self {
        match s {
            Seen::Picture(png) => ImageSurface::create_from_png(&mut &png[..]).map_or(Self::Nothing, Self::Picture),
            Seen::Text(t) => Self::Text(t),
            Seen::Nothing => Self::Nothing,
        }
    }
}

/// Texts with other names than text/…
const TEXTS: [&str; 10] = ["application/json", "application/xml", "application/x-shellscript", "application/toml", "application/yaml", "application/x-yaml", "application/javascript", "application/x-desktop", "application/x-perl", "application/sql"];

/// Not larger than this, in pixels, and never made larger.
pub fn see(path: &Path, mime: &str, (w, h): (u32, u32)) -> Seen {
    let run = |program: &str, args: &[&str], file: &std::ffi::OsStr, rest: &[&str]| -> Option<Vec<u8>> {
        let out = Command::new(program).args(args).arg(file).args(rest).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
        (out.status.success() && out.stdout.starts_with(b"\x89PNG")).then_some(out.stdout)
    };
    // A device or a pipe would be waited for without an end
    if !fs::metadata(path).is_ok_and(|m| m.is_file()) {
        return Seen::Nothing;
    }
    let text = || -> Option<String> {
        let mut all = vec![];
        fs::File::open(path).ok()?.take(64 * 1024).read_to_end(&mut all).ok()?;
        // Something else than its name says
        if all.contains(&0) {
            return None;
        }
        Some(String::from_utf8_lossy(&all).replace('\t', "    ").replace('\r', ""))
    };
    let done = match mime {
        "image/svg+xml" | "image/svg+xml-compressed" => run("rsvg-convert", &["-a", "-w", &w.to_string(), "-h", &h.to_string()], path.as_os_str(), &[]),
        "application/pdf" => run("pdftoppm", &["-png", "-singlefile", "-f", "1", "-scale-to-x", "-1", "-scale-to-y", &h.to_string()], path.as_os_str(), &[]),
        m if m.starts_with("image/") || m.starts_with("video/") || m.starts_with("audio/") => {
            // Only this file: a list of others isn't followed
            let mut file = std::ffi::OsString::from("file:");
            file.push(path);
            let size = format!("scale=w='min({w},iw)':h='min({h},ih)':force_original_aspect_ratio=decrease");
            run("ffmpeg", &["-nostdin", "-v", "error", "-protocol_whitelist", "file,pipe", "-i"], &file, &["-map", "0:v:0", "-frames:v", "1", "-vf", &size, "-f", "image2pipe", "-c:v", "png", "-"])
        }
        m if m.starts_with("text/") || TEXTS.contains(&m) => return text().map_or(Seen::Nothing, Seen::Text),
        _ => None,
    };
    done.map_or(Seen::Nothing, Seen::Picture)
}

/// In the middle of this place, and not larger than it is itself. Where it was drawn.
pub fn picture(c: &cairo::Context, p: &ImageSurface, room: Rect, radius: f64) -> Rect {
    let (w, h) = (p.width() as f64, p.height() as f64);
    let k = (room.w / w).min(room.h / h).min(1.);
    let r = rect(room.x + (room.w - w * k) / 2., room.y + (room.h - h * k) / 2., w * k, h * k);
    let _ = c.save();
    draw::rounded(c, r, radius);
    c.clip();
    c.translate(r.x, r.y);
    c.scale(k, k);
    let _ = c.set_source_surface(p, 0., 0.);
    c.source().set_filter(cairo::Filter::Good);
    let _ = c.paint();
    let _ = c.restore();
    r
}
/// A sheet of paper with the beginning of the text.
pub fn page(c: &cairo::Context, text: &str, r: Rect, size: f64, edge: f64, radius: f64) {
    let _ = c.save();
    draw::rounded(c, r, radius);
    c.clip();
    draw::fill(c, r, 0., (1., 1., 1., 1.));
    let pitch = (size * 1.25).ceil();
    let mut y = r.y + edge;
    for line in text.lines() {
        if y > r.y + r.h {
            break;
        }
        if line.is_empty() {
            y += pitch;
            continue;
        }
        let left = ((r.y + r.h - y) / pitch).ceil().max(1.) as i32;
        let line: String = line.chars().take(4000).collect();
        let t = draw::Text::new(c, &line, size, "", Some(r.w - 2. * edge), left);
        t.show(c, r.x + edge, y + t.baseline, (0., 0., 0., 0.85));
        y += t.h.max(pitch);
    }
    let _ = c.restore();
}

// ---- Quick Look ----

/// The ordinary title bar, as Get Info. The Dock knows that it is the Finder's (apps::find).
pub const ID: &str = "liquidnix-finder-look";

pub enum Message {
    /// Another file was chosen.
    Show(PathBuf),
    Seen(PathBuf, Seen),
    Themes(apps::Themes),
    Icon(apps::Warm),
    Close,
}
/// What the window tells the one that it belongs to.
pub enum Say {
    Open(Sender<Message>),
    /// A key that moves on.
    Key(Pressed),
    /// Open the file itself.
    OpenIt,
    Closed,
}

pub struct QuickLook {
    path: PathBuf,
    entry: Option<Entry>,
    preview: Option<Preview>,
    icons: Option<Icons>,
    asked: Option<String>,
    look: Look,
    /// The largest that it can be.
    most: (f64, f64),
    size: (f64, f64),
    to: Sender<Message>,
    say: Box<dyn Fn(Say) + Send>,
}
/// For a file without a picture: its icon and what it is.
const PLAIN: (f64, f64) = (500., 260.);
const PAPER: (f64, f64) = (620., 720.);

impl QuickLook {
    pub fn new(path: PathBuf, look: Look, to: Sender<Message>, say: Box<dyn Fn(Say) + Send>) -> Self {
        say(Say::Open(to.clone()));
        let icons = to.clone();
        std::thread::spawn(move || icons.send(Message::Themes(Icons::look(None))));
        let screens = hypr::json("monitors");
        let screen = screens.as_array().and_then(|a| a.iter().find(|m| m["focused"] == true).or(a.first()));
        let side = |k: &str| screen.and_then(|m| Some(m[k].as_f64()? / m["scale"].as_f64()?));
        let most = (side("width").unwrap_or(1280.) * 0.7, side("height").unwrap_or(800.) * 0.75);
        let mut all = Self { path: PathBuf::new(), entry: None, preview: None, icons: None, asked: None, look, most, size: PLAIN, to, say };
        all.show(path);
        all
    }
    /// What is there now stays until the next one has been read.
    fn show(&mut self, path: PathBuf) {
        self.entry = info::known(&path).map(|k| k.0);
        self.path = path.clone();
        self.asked = None;
        let (to, mime) = (self.to.clone(), self.entry.as_ref().map(|e| e.mime.clone()));
        let scale = self.look.scale;
        let most = ((self.most.0 * scale) as u32, (self.most.1 * scale) as u32);
        std::thread::spawn(move || {
            let seen = mime.map_or(Seen::Nothing, |m| see(&path, &m, most));
            to.send(Message::Seen(path, seen))
        });
    }
    fn fit(&mut self) {
        self.size = match &self.preview {
            Some(Preview::Picture(p)) => {
                let (w, h) = (p.width() as f64, p.height() as f64);
                let k = (self.most.0 / w).min(self.most.1 / h).min(1.);
                ((w * k).round().max(240.), (h * k).round().max(120.))
            }
            Some(Preview::Text(_)) => (PAPER.0.min(self.most.0), PAPER.1.min(self.most.1)),
            _ => PLAIN,
        };
    }
}

impl App for QuickLook {
    type Message = Message;

    fn size(&self) -> (f64, f64) {
        self.size
    }
    fn paint(&mut self, c: &cairo::Context, _: bool) -> Option<Duration> {
        let (look, all) = (self.look, rect(0., 0., self.size.0, self.size.1));
        let grey = if look.dark { 30. / 255. } else { 1. };
        draw::colour(c, (grey, grey, grey, 1.));
        let _ = c.paint();
        match &self.preview {
            Some(Preview::Picture(p)) => _ = picture(c, p, all, 0.),
            Some(Preview::Text(t)) => page(c, t, all, 13., 24., 0.),
            None => {}
            Some(Preview::Nothing) => {
                let Some(e) = &self.entry else { return None };
                let name = view::icon_name(e, self.icons.as_ref());
                if let Some(icons) = &self.icons {
                    let (sizes, at) = (icons.get(&name), rect(36., 66., 128., 128.));
                    if !sizes.is_empty() {
                        draw::image(c, sizes, at.grown(-64. * (1. - icons.scale(&name))), 1.);
                    } else if self.asked.as_deref() != Some(&name) {
                        let to = self.to.clone();
                        icons.warm([name.as_str()].into_iter(), move |i| to.send(Message::Icon(i)).is_ok());
                        self.asked = Some(name);
                    }
                }
                let now = clock::seconds(std::time::SystemTime::now());
                let dates = folder::dates(e.modified, now, settings::on("clock.24h"));
                draw::text(c, &e.shown, 22., "Semi-Bold", (196., 116.), Some(self.size.0 - 220.), look.label());
                let what = if e.folder { e.kinds[0].clone() } else { format!("{} - {}", e.kinds.last().map_or("", |k| k), folder::size(e.size)) };
                draw::text(c, &what, 13., "", (196., 140.), Some(self.size.0 - 220.), look.secondary());
                draw::text(c, &format!("Modified {}", dates[0]), 13., "", (196., 160.), Some(self.size.0 - 220.), look.secondary());
            }
        }
        None
    }
    fn event(&mut self, event: Event<Message>, wish: &mut Wish) {
        wish.redraw = true;
        match event {
            Event::Press(_, 2) => {
                (self.say)(Say::OpenIt);
                wish.close = true;
            }
            Event::Press(..) => wish.drag = true,
            Event::Key(k) => match &k.key {
                Key::Escape => wish.close = true,
                Key::Text(t) if t == " " => wish.close = true,
                Key::Up | Key::Down | Key::Left | Key::Right => (self.say)(Say::Key(k)),
                _ if k.down & view::COMMAND != 0 && matches!(&k.plain, Key::Text(t) if ["w", "y"].contains(&t.to_lowercase().as_str())) => wish.close = true,
                _ => {}
            },
            Event::Look(look) => self.look = look,
            Event::Close => wish.close = true,
            Event::Message(m) => match m {
                Message::Show(p) => {
                    wish.title = Some(view::title(&p));
                    self.show(p);
                }
                // Not of one that was passed over
                Message::Seen(p, seen) if p == self.path => {
                    self.preview = Some(seen.into());
                    self.fit();
                }
                Message::Seen(..) => wish.redraw = false,
                Message::Themes(t) => (self.icons, self.asked) = (Some(Icons::of(t)), None),
                Message::Icon(i) => if let Some(icons) = &mut self.icons { icons.warmed(i) },
                Message::Close => wish.close = true,
            },
            _ => wish.redraw = false,
        }
    }
}
impl Drop for QuickLook {
    fn drop(&mut self) {
        (self.say)(Say::Closed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sees_texts_and_pictures() {
        let dir = std::env::temp_dir().join(format!("liquidnix-look-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("a.txt"), "one\ttwo\r\n").unwrap();
        fs::write(dir.join("b.txt"), b"one\0two").unwrap();
        assert!(matches!(see(&dir.join("a.txt"), "text/plain", (100, 100)), Seen::Text(t) if t == "one    two\n"));
        assert!(matches!(see(&dir.join("b.txt"), "text/plain", (100, 100)), Seen::Nothing));
        assert!(matches!(see(&dir, "inode/directory", (100, 100)), Seen::Nothing));
        let picture = ImageSurface::create(cairo::Format::Rgb24, 400, 100).unwrap();
        picture.write_to_png(&mut fs::File::create(dir.join("c d%d.png")).unwrap()).unwrap();
        if Command::new("ffmpeg").arg("-version").output().is_ok() {
            let Preview::Picture(p) = see(&dir.join("c d%d.png"), "image/png", (200, 200)).into() else { panic!("no picture") };
            assert_eq!((p.width(), p.height()), (200, 50));
        }
        fs::remove_dir_all(dir).unwrap();
    }
}
