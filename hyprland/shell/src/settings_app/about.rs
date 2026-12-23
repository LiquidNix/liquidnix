//! "About This Computer": the About window of macOS's System Information with what this computer really has.
//! Places, sizes and what a click does are those of its SPAboutViewController.
use crate::{controls::{self, State}, draw::{self, Look, Rect, rect}, hypr, keys::Key, window::{self, App, Event, Wish}};
use std::{error::Error, fs, process::Command, time::Duration};

/// Not the name of Settings, so the plugin gives it the corners of a window without a toolbar, and no title bar of its own (../../../plugin/TitleBar.cpp).
const ID: &str = "liquidnix-about";
const WIDTH: f64 = 280.;
/// Left and right of everything, and below it.
const EDGE: f64 = 30.;
const PICTURE: Rect = Rect { x: 44., y: 30., w: 192., h: 192. };
/// The first row: 10 under the picture is the name, 26 high, and 20 under that the rows.
const ROWS: f64 = 278.;

pub fn run() -> Result<(), Box<dyn Error>> {
    if let Some(open) = hypr::clients().into_iter().find(|c| c.class == ID) {
        if open.minimized || open.hidden { hypr::restore(&open) } else { hypr::focus(&open) }
        return Ok(());
    }
    window::run(ID, "", |look, _| About::new(look, Computer::read()))
}

/// What can't be read is empty, and then has no row.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Computer {
    pub laptop: bool,
    pub name: String,
    pub processor: String,
    pub graphics: String,
    pub driver: String,
    pub memory: String,
    pub disk: String,
    pub system: String,
    pub versions: String,
}

fn file(path: &str) -> String {
    fs::read_to_string(path).unwrap_or_default().trim().to_string()
}
fn output(program: &str, words: &[&str]) -> String {
    Command::new(program).args(words).output().ok().filter(|o| o.status.success()).map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).unwrap_or_default()
}

impl Computer {
    pub fn read() -> Self {
        let dmi = |name: &str| file(&format!("/sys/class/dmi/id/{name}"));
        let blocks = fs::read_dir("/sys/devices/system/memory").map_or(0, |d| {
            d.flatten().filter(|e| e.file_name().to_string_lossy().strip_prefix("memory").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))).count()
        }) as u64;
        let block = u64::from_str_radix(&file("/sys/devices/system/memory/block_size_bytes"), 16).unwrap_or(0);
        // What / is on; for a Btrfs subvolume there is the folder in brackets behind it
        let root = output("findmnt", &["-no", "SOURCE", "/"]);
        let root = root.split('[').next().unwrap_or_default();
        let release = file("/etc/os-release");
        let hyprland = hypr::json("version")["version"].as_str().unwrap_or_default().to_string();
        Self {
            // Portable, Laptop, Notebook, Sub Notebook, Tablet, Convertible, Detachable (SMBIOS 7.4.1)
            laptop: matches!(dmi("chassis_type").as_str(), "8" | "9" | "10" | "14" | "30" | "31" | "32"),
            name: name(&dmi("sys_vendor"), &dmi("product_name"), &dmi("product_version"), &dmi("board_name")),
            processor: processor(&file("/proc/cpuinfo"), file("/sys/devices/system/cpu/cpu0/acpi_cppc/nominal_freq").parse().unwrap_or(0)),
            graphics: graphics(&output("lspci", &["-mm"])),
            driver: driver(),
            memory: Some(blocks * block >> 30).filter(|g| *g > 0).map_or_else(String::new, |g| format!("{g} GB")),
            disk: if root.starts_with('/') { disk(&output("lsblk", &["-snP", "-o", "TYPE,LABEL,MODEL", root])) } else { String::new() },
            system: release.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=")).map(|n| n.trim_matches('"').into()).unwrap_or_default(),
            versions: [("LiquidNix", env!("CARGO_PKG_VERSION")), ("Hyprland", &hyprland), ("Linux", &file("/proc/sys/kernel/osrelease"))].iter().filter(|v| !v.1.is_empty()).map(|(n, v)| format!("{n} {v}")).collect::<Vec<_>>().join("\n"),
        }
    }
    fn rows(&self) -> Vec<(&'static str, &str)> {
        [("Processor", &self.processor), ("Graphics", &self.graphics), ("Memory", &self.memory), ("Startup disk", &self.disk), ("System", &self.system)].into_iter().filter(|r| !r.1.is_empty()).map(|(n, v)| (n, v.as_str())).collect()
    }
}

/// The maker's name for it. Many boards of self-built computers only have a number there, or a text nobody has filled in; Lenovo keeps its names in the version.
fn name(vendor: &str, product: &str, version: &str, board: &str) -> String {
    let real = |t: &str| {
        let low = t.to_lowercase();
        !t.is_empty() && !["to be filled", "system product name", "system version", "default string", "not applicable", "not specified", "invalid", "unknown", "o.e.m"].iter().any(|n| low.contains(n)) && low != "none"
    };
    let board_name = board.split(" (").next().unwrap_or_default();
    if vendor.eq_ignore_ascii_case("lenovo") && real(version) {
        version.into()
    } else if real(product) && !(board != product && board.contains(product)) {
        product.into()
    } else if real(board_name) {
        board_name.into()
    } else {
        "Computer".into()
    }
}

/// As the Mac writes an Intel one: "3.8 GHz 8-Core AMD Ryzen 7 5800X".
fn processor(info: &str, mhz: u32) -> String {
    let value = |name: &str| info.lines().find_map(|l| l.split_once(':').filter(|p| p.0.trim() == name).map(|p| p.1.trim()));
    let Some(model) = value("model name") else { return String::new() };
    let (model, said) = model.split_once('@').map_or((model, ""), |(m, g)| (m, g.trim()));
    let words = model.replace("(R)", "").replace("(TM)", "").replace("(tm)", "");
    let words: Vec<_> = words.split_whitespace().filter(|w| !matches!(*w, "CPU" | "Processor") && !w.ends_with("-Core")).collect();
    let speed = if mhz > 0 { format!("{:.1} GHz ", mhz as f64 / 1000.) } else { said.strip_suffix("GHz").and_then(|g| g.trim().parse::<f64>().ok()).map_or(String::new(), |g| format!("{g:.1} GHz ")) };
    let cores = value("cpu cores").filter(|n| *n != "1").map_or(String::new(), |n| format!("{n}-Core "));
    format!("{speed}{cores}{}", words.join(" "))
}

/// Every card of `lspci -mm`, by the name in brackets if there is one, with its maker.
fn graphics(cards: &str) -> String {
    let card = |line: &str| {
        let words: Vec<_> = line.split('"').collect();
        let (class, maker, device) = (words.get(1)?, words.get(3)?, words.get(5)?);
        if !(class.starts_with("VGA") || class.starts_with("3D") || class.starts_with("Display")) {
            return None;
        }
        let inside = |t: &str| t.rsplit_once('[').and_then(|(_, t)| t.strip_suffix(']')).map(str::to_string);
        let device = inside(device).unwrap_or(device.to_string());
        let maker = match *maker {
            m if m.starts_with("NVIDIA") => "NVIDIA",
            m if m.starts_with("Advanced Micro Devices") => "AMD",
            m if m.starts_with("Intel") => "Intel",
            _ => "",
        };
        Some(if maker.is_empty() || device.starts_with(maker) { device } else { format!("{maker} {device}") })
    };
    cards.lines().filter_map(card).collect::<Vec<_>>().join("\n")
}

/// The kernel's part for each card, with the version if it has its own.
fn driver() -> String {
    let cards = fs::read_dir("/sys/class/drm").into_iter().flatten().flatten().filter(|e| e.file_name().to_string_lossy().strip_prefix("card").is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit())));
    let mut all: Vec<String> = cards.filter_map(|e| Some(fs::read_link(e.path().join("device/driver")).ok()?.file_name()?.to_string_lossy().to_string())).map(|n| {
        let version = file(&format!("/sys/module/{n}/version"));
        if version.is_empty() { n } else { format!("{n} {version}") }
    }).collect();
    all.sort();
    all.dedup();
    all.join("\n")
}

/// The name of the volume, as on the Mac, or else the model of its disk. From `lsblk -s`: the volume first, then what it is on.
fn disk(lines: &str) -> String {
    let value = |line: &str, name: &str| line.split_once(&format!("{name}=\"")).and_then(|(_, r)| r.split('"').next()).unwrap_or_default().trim().to_string();
    let label = lines.lines().next().map(|l| value(l, "LABEL")).filter(|l| !l.is_empty());
    label.or_else(|| lines.lines().map(|l| value(l, "MODEL")).find(|m| !m.is_empty())).unwrap_or_default()
}

const LEGAL: &str = "LiquidNix is not made by Apple Inc.\nMac and macOS are its trademarks.";

#[derive(Clone, Copy, PartialEq)]
enum Part {
    Close,
    More,
    System,
}

struct About {
    look: Look,
    computer: Computer,
    /// The system's name has been clicked and gives its versions.
    versions: bool,
    over: Option<Part>,
    pressed: Option<Part>,
    /// The pointer is over the three buttons.
    near: bool,
}

struct Places {
    /// Where the values begin.
    column: f64,
    /// Name, value and where they stand.
    rows: Vec<(&'static str, String, Rect)>,
    more: Rect,
    height: f64,
}

impl About {
    fn new(look: Look, computer: Computer) -> Self {
        Self { look, computer, versions: false, over: None, pressed: None, near: false }
    }
    fn places(&self) -> Places {
        let rows = self.computer.rows();
        let names = rows.iter().map(|r| draw::width(r.0, 11., "").ceil()).fold(0., f64::max);
        let column = EDGE + names + 10.;
        let mut y = ROWS;
        let rows: Vec<_> = rows.into_iter().map(|(name, value)| {
            let value = if name == "System" && self.versions { &self.computer.versions } else { value };
            let r = rect(column, y, WIDTH - EDGE - column, controls::label_height(value, 11., "", WIDTH - EDGE - column));
            y += r.h + 2.;
            (name, value.to_string(), r)
        }).collect();
        let more = rect(94., y - 2. + 20., 92., 24.);
        Places { column, rows, more, height: more.y + 24. + 14. + 28. + EDGE }
    }
    fn at(&self, at: (f64, f64)) -> Option<Part> {
        let p = self.places();
        if rect(9., 9., 14., 14.).has(at) {
            Some(Part::Close)
        } else if p.more.has(at) {
            Some(Part::More)
        } else {
            p.rows.iter().find(|r| r.0 == "System" && r.2.has(at)).map(|_| Part::System)
        }
    }
}

impl App for About {
    type Message = ();

    fn size(&self) -> (f64, f64) {
        (WIDTH, self.places().height)
    }

    fn paint(&mut self, c: &cairo::Context, active: bool) -> Option<Duration> {
        let (p, look) = (self.places(), self.look);
        let v = if look.dark { 0.118 } else { 1. };
        draw::fill(c, rect(0., 0., WIDTH, p.height), 0., (v, v, v, 1.));
        // It can only be closed
        let held = self.pressed == Some(Part::Close) && self.over == Some(Part::Close);
        controls::window_buttons(c, look, controls::close_state(held, self.near, active));
        controls::picture(c, if self.computer.laptop { "macbookpro" } else { "imac" }, PICTURE);
        draw::centred(c, &self.computer.name, 22., "Bold", WIDTH / 2., 253., WIDTH - 2. * EDGE, look.label());
        for (name, value, r) in &p.rows {
            draw::text(c, name, 11., "", (p.column - 10. - draw::width(name, 11., ""), r.y + 11.), None, look.label());
            controls::label(c, value, 11., "", (r.x, r.y), r.w, look.secondary());
        }
        let held = self.pressed == Some(Part::More) && self.over == Some(Part::More);
        controls::button(c, look, p.more, "More Info…", State { pressed: held, ..State::default() }, active);
        for (i, line) in LEGAL.lines().enumerate() {
            draw::centred(c, line, 11., "", WIDTH / 2., p.more.y + 38. + 11. + 14. * i as f64, WIDTH, look.tertiary());
        }
        None
    }

    fn event(&mut self, event: Event<()>, wish: &mut Wish) {
        match event {
            Event::Point(at) => {
                let new = (self.at(at), rect(9., 9., 60., 14.).has(at));
                wish.redraw = new != (self.over, self.near);
                (self.over, self.near) = new;
            }
            Event::Leave => {
                (self.over, self.near) = (None, false);
                wish.redraw = true;
            }
            Event::Press(at, _) => {
                self.pressed = self.at(at);
                // movableByWindowBackground
                wish.drag = self.pressed.is_none();
                wish.redraw = true;
            }
            Event::Release(at) => {
                let part = self.pressed.take();
                wish.redraw = true;
                if part.is_none() || self.at(at) != part {
                    return;
                }
                match part {
                    Some(Part::Close) => wish.close = true,
                    Some(Part::System) => self.versions = true,
                    Some(Part::More) => {
                        let _ = Command::new(crate::apps::program()).arg("about").spawn();
                    }
                    None => {}
                }
            }
            Event::Key(k) if k.key == Key::Escape || k.down & 64 != 0 && k.plain == Key::Text(".".into()) => wish.close = true,
            Event::Look(look) => self.look = look,
            Event::Close => wish.close = true,
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names() {
        assert_eq!(name("Micro-Star International Co., Ltd.", "MS-7C56", "6.0", "B550-A PRO (MS-7C56)"), "B550-A PRO");
        assert_eq!(name("LENOVO", "20XW0055GE", "ThinkPad X1 Carbon Gen 9", "20XW0055GE"), "ThinkPad X1 Carbon Gen 9");
        assert_eq!(name("Framework", "Laptop 13 (AMD Ryzen 7040Series)", "A7", "FRANMDCP07"), "Laptop 13 (AMD Ryzen 7040Series)");
        assert_eq!(name("ASUS", "System Product Name", "System Version", "PRIME X670E-PRO"), "PRIME X670E-PRO");
        assert_eq!(name("", "", "", ""), "Computer");
    }
    #[test]
    fn processors() {
        let amd = "processor\t: 0\nmodel name\t: AMD Ryzen 7 5800X 8-Core Processor\ncpu cores\t: 8\n";
        assert_eq!(processor(amd, 3800), "3.8 GHz 8-Core AMD Ryzen 7 5800X");
        assert_eq!(processor("model name\t: Intel(R) Core(TM) i7-8565U CPU @ 1.80GHz\ncpu cores\t: 4", 0), "1.8 GHz 4-Core Intel Core i7-8565U");
        assert_eq!(processor("", 0), "");
    }
    #[test]
    fn cards() {
        let two = "00:02.0 \"VGA compatible controller\" \"Intel Corporation\" \"WhiskeyLake-U GT2 [UHD Graphics 620]\" -r02 \"Dell\" \"Device\"\n00:14.0 \"USB controller\" \"Intel Corporation\" \"USB\"\n2b:00.0 \"3D controller\" \"NVIDIA Corporation\" \"AD104 [GeForce RTX 4070 Ti]\" -ra1 -p00 \"\" \"\"";
        assert_eq!(graphics(two), "Intel UHD Graphics 620\nNVIDIA GeForce RTX 4070 Ti");
    }
    #[test]
    fn disks() {
        assert_eq!(disk("TYPE=\"part\" LABEL=\"\" MODEL=\"\"\nTYPE=\"disk\" LABEL=\"\" MODEL=\"KINGSTON SNV2S1000G\""), "KINGSTON SNV2S1000G");
        assert_eq!(disk("TYPE=\"crypt\" LABEL=\"Arch\" MODEL=\"\"\nTYPE=\"disk\" LABEL=\"\" MODEL=\"X\""), "Arch");
    }
    #[test]
    fn the_macs_places() {
        let computer = Computer { processor: "a".into(), graphics: "b\nc".into(), memory: "d".into(), disk: "e".into(), system: "f".into(), ..Default::default() };
        let a = About::new(Look { dark: true, plain: false, scale: 1. }, computer);
        let p = a.places();
        assert_eq!(p.rows.iter().map(|r| r.2.y).collect::<Vec<_>>(), [278., 294., 324., 340., 356.]);
        assert_eq!((p.more.y, p.height), (390., 486.)); // its own with one row of 16 more: 406 and 502
    }
}
