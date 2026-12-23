//! Icons in other forms than PNG and SVG, as PNG: Windows' .ico, the icon inside a Windows program, .xpm, and what rsvg-convert can read (JPEG, GIF, WebP).
use cairo::{Format, ImageSurface};
use std::{fs::{self, File}, io::Write, os::unix::fs::FileExt, path::Path, process::{Command, Stdio}};

/// What `png` can read, by the end of the name.
pub const FORMS: [&str; 11] = ["svg", "svgz", "png", "xpm", "ico", "jpg", "jpeg", "gif", "webp", "exe", "icon"];

fn form(path: &Path) -> String {
    path.extension().unwrap_or_default().to_string_lossy().to_lowercase()
}

pub fn png(path: &Path) -> Option<Vec<u8>> {
    match form(path).as_str() {
        "svg" | "svgz" => rsvg(Some(path), None),
        "exe" => ico(&Program::open(path)?.icon()?),
        "xpm" => xpm(&fs::read_to_string(path).ok()?),
        _ => any(fs::read(path).ok()?),
    }
}

/// By what is in it: names lie.
fn any(data: Vec<u8>) -> Option<Vec<u8>> {
    if data.starts_with(b"\x89PNG") {
        return Some(data);
    }
    if data.starts_with(&[0, 0, 1, 0]) {
        return ico(&data);
    }
    let kind = match data.get(..4)? {
        [0xff, 0xd8, ..] => "jpeg",
        b"GIF8" => "gif",
        b"RIFF" => "webp",
        b"/* X" => return xpm(&String::from_utf8_lossy(&data)),
        _ => return rsvg(None, Some(&data)),
    };
    let svg = format!("<svg xmlns='http://www.w3.org/2000/svg' width='256' height='256'><image width='256' height='256' href='data:image/{kind};base64,{}'/></svg>", base64(&data));
    rsvg(None, Some(svg.as_bytes()))
}

/// The width of the largest picture in this file, to choose the best of several.
pub fn width(path: &Path) -> u32 {
    let best = |d: &[u8]| entries(d).iter().map(|e| e.0).max();
    match form(path).as_str() {
        "exe" => Program::open(path).and_then(|p| best(&p.icon()?)),
        "ico" => fs::read(path).ok().and_then(|d| best(&d)),
        "svg" => Some(1024),
        "png" => File::open(path).ok().and_then(|f| { let mut b = [0; 4]; f.read_exact_at(&mut b, 16).ok()?; Some(u32::from_be_bytes(b)) }),
        _ => Some(32), // Steam's
    }.unwrap_or(0)
}

fn rsvg(file: Option<&Path>, data: Option<&[u8]>) -> Option<Vec<u8>> {
    let mut run = Command::new("rsvg-convert");
    run.args(["-a", "-w", "256", "-h", "256"]).args(file).stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::null());
    let mut child = run.spawn().ok()?;
    let mut input = child.stdin.take()?;
    if let Some(data) = data {
        let _ = input.write_all(data);
    }
    drop(input);
    let out = child.wait_with_output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len() * 4 / 3 + 4);
    for three in data.chunks(3) {
        let n = three.iter().fold(0u32, |n, b| n << 8 | *b as u32) << (8 * (3 - three.len()));
        (0..4).for_each(|i| out.push(if i <= three.len() { LETTERS[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' }));
    }
    out
}

fn u16_at(d: &[u8], at: usize) -> Option<usize> {
    Some(u16::from_le_bytes(d.get(at..at + 2)?.try_into().ok()?) as usize)
}
fn u32_at(d: &[u8], at: usize) -> Option<usize> {
    Some(u32::from_le_bytes(d.get(at..at + 4)?.try_into().ok()?) as usize)
}

/// Width, bits a pixel, start and length of each picture in an .ico.
fn entries(d: &[u8]) -> Vec<(u32, usize, usize, usize)> {
    let n = if d.starts_with(&[0, 0, 1, 0]) { u16_at(d, 4).unwrap_or(0) } else { 0 };
    (0..n).filter_map(|i| {
        let at = 6 + 16 * i;
        let w = match *d.get(at)? { 0 => 256, w => w as u32 };
        Some((w, u16_at(d, at + 6)?, u32_at(d, at + 12)?, u32_at(d, at + 8)?))
    }).collect()
}

/// The largest picture of an .ico with the most colours, or the next one if that is broken.
fn ico(d: &[u8]) -> Option<Vec<u8>> {
    let mut all = entries(d);
    all.sort_by_key(|e| std::cmp::Reverse((e.0, e.1)));
    all.into_iter().find_map(|(_, _, at, len)| {
        let one = d.get(at..at.checked_add(len)?)?;
        if one.starts_with(b"\x89PNG") { Some(one.to_vec()) } else { bitmap(one) }
    })
}

fn surface(w: usize, h: usize, pixel: impl Fn(usize, usize) -> Option<[u8; 4]>) -> Option<Vec<u8>> {
    let mut image = ImageSurface::create(Format::ARgb32, w as i32, h as i32).ok()?;
    let stride = image.stride() as usize;
    let mut data = image.data().ok()?;
    for y in 0..h {
        for x in 0..w {
            let [r, g, b, a] = pixel(x, y)?;
            let part = |v: u8| (v as u32 * a as u32 + 127) / 255;
            let argb = (a as u32) << 24 | part(r) << 16 | part(g) << 8 | part(b);
            data[y * stride + x * 4..][..4].copy_from_slice(&argb.to_ne_bytes());
        }
    }
    drop(data);
    let mut out = vec![];
    image.write_to_png(&mut out).ok()?;
    Some(out)
}

/// A BITMAPINFOHEADER with twice the height: the colours, and below them one bit a pixel for what is left out.
fn bitmap(d: &[u8]) -> Option<Vec<u8>> {
    let (head, w, h, bits) = (u32_at(d, 0)?, u32_at(d, 4)?, u32_at(d, 8)? / 2, u16_at(d, 14)?);
    if w == 0 || h == 0 || w > 1024 || h > 1024 || ![1, 4, 8, 24, 32].contains(&bits) || u32_at(d, 16)? != 0 {
        return None;
    }
    let colours = if bits > 8 { 0 } else { match u32_at(d, 32)? { 0 => 1 << bits, n => n.min(256) } };
    let (table, line) = (head, (w * bits).div_ceil(32) * 4);
    let (start, mask_line) = (table + colours * 4, w.div_ceil(32) * 4);
    let mask = start + line * h;
    let alpha = bits == 32 && (0..w * h).any(|i| d.get(start + i * 4 + 3).is_some_and(|a| *a > 0)); // old ones have none
    surface(w, h, |x, y| {
        let row = start + (h - 1 - y) * line;
        let left_out = d.get(mask + (h - 1 - y) * mask_line + x / 8).is_some_and(|b| b >> (7 - x % 8) & 1 == 1);
        let whole = if left_out { 0 } else { 255 };
        let at = match bits {
            32 | 24 => row + x * bits / 8,
            _ => table + 4 * (*d.get(row + x * bits / 8)? as usize >> (8 - bits - x * bits % 8) & ((1 << bits) - 1)),
        };
        let p = d.get(at..at + 3)?;
        Some([p[2], p[1], p[0], if alpha { *d.get(at + 3)? } else { whole }])
    })
}

fn xpm(text: &str) -> Option<Vec<u8>> {
    let mut lines = text.split('"').skip(1).step_by(2);
    let n: Vec<usize> = lines.next()?.split_whitespace().filter_map(|n| n.parse().ok()).collect();
    let [w, h, colours, letters] = *n.get(..4)? else { return None };
    if w == 0 || h == 0 || w > 1024 || h > 1024 || letters == 0 {
        return None;
    }
    let mut table = std::collections::HashMap::new();
    for _ in 0..colours {
        let l = lines.next()?;
        let words: Vec<&str> = l.get(letters..)?.split_whitespace().collect();
        let value = words.iter().position(|w| *w == "c").and_then(|i| words.get(i + 1)).copied().unwrap_or("None");
        let hex = |s: &str| u8::from_str_radix(s.get(..2)?, 16).ok();
        let colour = match value.strip_prefix('#') {
            Some(v) => { let each = v.len() / 3; [hex(v)?, hex(v.get(each..)?)?, hex(v.get(2 * each..)?)?, 255] }
            None => match value.to_lowercase().as_str() { "none" => [0; 4], "white" => [255; 4], "red" => [255, 0, 0, 255], "gray" | "grey" => [190, 190, 190, 255], _ => [0, 0, 0, 255] },
        };
        table.insert(l.get(..letters)?.to_string(), colour);
    }
    let rows: Vec<&str> = lines.take(h).collect();
    surface(w, h, |x, y| table.get(rows.get(y)?.get(x * letters..(x + 1) * letters)?).copied())
}

/// A Windows program: its resources hold its icon and its name. Only what is asked for is read, games can be large.
pub struct Program {
    file: File,
    /// Address, length in the file, and place there of each section.
    sections: Vec<(usize, usize, usize)>,
    resources: usize,
}
impl Program {
    fn part(file: &File, at: usize, len: usize) -> Option<Vec<u8>> {
        let mut d = vec![0; len.min(16 << 20)];
        file.read_exact_at(&mut d, at as u64).ok()?;
        Some(d)
    }
    pub fn open(path: &Path) -> Option<Self> {
        let file = File::open(path).ok()?;
        let dos = Self::part(&file, 0, 64)?;
        let pe = u32_at(&dos, 60).filter(|_| dos.starts_with(b"MZ"))?;
        let head = Self::part(&file, pe, 24)?;
        let (n, optional) = (u16_at(&head, 6).filter(|_| head.starts_with(b"PE\0\0"))?, u16_at(&head, 20)?);
        let options = Self::part(&file, pe + 24, optional)?;
        let folders = if u16_at(&options, 0)? == 0x20b { 112 } else { 96 };
        let resources = u32_at(&options, folders + 16).filter(|a| *a != 0)?;
        let table = Self::part(&file, pe + 24 + optional, n * 40)?;
        let sections = table.chunks(40).filter_map(|s| Some((u32_at(s, 12)?, u32_at(s, 16)?, u32_at(s, 20)?))).collect();
        Some(Self { file, sections, resources })
    }
    fn read(&self, address: usize, len: usize) -> Option<Vec<u8>> {
        let s = self.sections.iter().find(|s| address >= s.0 && address + len <= s.0 + s.1)?;
        Self::part(&self.file, s.2 + address - s.0, len)
    }
    /// The rows of one folder of the resources: number (or its name's place) and what it points to.
    fn folder(&self, at: usize) -> Vec<(usize, usize)> {
        let read = || {
            let head = self.read(self.resources + at, 16)?;
            let n = u16_at(&head, 12)? + u16_at(&head, 14)?;
            let rows = self.read(self.resources + at + 16, n * 8)?;
            Some(rows.chunks(8).filter_map(|r| Some((u32_at(r, 0)?, u32_at(r, 4)?))).collect())
        };
        read().unwrap_or_default()
    }
    /// The first thing of a kind, or the one with this number, in its first language.
    fn resource(&self, kind: usize, number: Option<usize>) -> Option<Vec<u8>> {
        const FOLDER: usize = 1 << 31;
        let names = self.folder(self.folder(0).into_iter().find(|r| r.0 == kind)?.1 & !FOLDER);
        let one = names.into_iter().find(|r| number.is_none_or(|n| r.0 == n))?.1;
        let leaf = if one & FOLDER != 0 { self.folder(one & !FOLDER).first()?.1 } else { one };
        let place = self.read(self.resources + leaf, 8)?;
        self.read(u32_at(&place, 0)?, u32_at(&place, 4)?)
    }
    /// Its icon as an .ico: Windows shows the first group (type 14), whose pictures are resources of their own (type 3).
    pub fn icon(&self) -> Option<Vec<u8>> {
        let group = self.resource(14, None)?;
        let n = u16_at(&group, 4)?;
        let (mut head, mut body) = (vec![0u8, 0, 1, 0], Vec::<u8>::new());
        let all: Vec<_> = (0..n).filter_map(|i| {
            let row = group.get(6 + 14 * i..20 + 14 * i)?;
            Some((row, self.resource(3, Some(u16_at(row, 12)?))?))
        }).collect();
        head.extend((all.len() as u16).to_le_bytes());
        for (row, picture) in &all {
            head.extend(&row[..8]);
            head.extend((picture.len() as u32).to_le_bytes());
            head.extend(((6 + 16 * all.len() + body.len()) as u32).to_le_bytes());
            body.extend(picture);
        }
        head.extend(body);
        (!all.is_empty()).then_some(head)
    }
    /// What it calls itself (type 16).
    pub fn name(&self) -> Option<String> {
        let d = self.resource(16, None)?;
        ["ProductName", "FileDescription"].iter().find_map(|key| {
            let key: Vec<u8> = key.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect();
            let mut at = d.windows(key.len()).position(|w| w == key)? + key.len();
            while u16_at(&d, at)? == 0 {
                at += 2;
            }
            let text: Vec<u16> = (0..).map_while(|i| u16_at(&d, at + 2 * i).filter(|c| *c != 0)).map(|c| c as u16).collect();
            Some(String::from_utf16_lossy(&text).trim().to_string()).filter(|t| t.chars().any(char::is_alphanumeric))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pixel(png: &[u8], x: usize, y: usize) -> [u8; 4] {
        let mut s = ImageSurface::create_from_png(&mut &*png).unwrap();
        let at = y * s.stride() as usize + x * 4;
        s.data().unwrap()[at..at + 4].try_into().unwrap() // blue, green, red, alpha
    }
    #[test]
    fn old_forms() {
        let x = xpm("/* XPM */ static char *a[] = {\"2 1 2 1\", \"a c #ff0000\", \". c None\", \"a.\"};").unwrap();
        assert_eq!((pixel(&x, 0, 0), pixel(&x, 1, 0)), ([0, 0, 255, 255], [0; 4]));
        // 2 × 1 with 4 bits: the second colour and the first, which the mask leaves out
        let mut d = vec![0, 0, 1, 0, 1, 0, 2, 1, 16, 0, 1, 0, 4, 0];
        let mut b: Vec<u8> = [40u32, 2, 2].iter().flat_map(|n| n.to_le_bytes()).chain([1, 0, 4, 0]).chain([0; 24]).collect();
        b.extend((0..16).flat_map(|i| [i * 10, 1, 2, 0]));
        b.extend([0x10, 0, 0, 0, 0x40, 0, 0, 0]);
        d.extend((b.len() as u32).to_le_bytes());
        d.extend(22u32.to_le_bytes());
        d.extend(b);
        let i = any(d.clone()).unwrap();
        assert_eq!((pixel(&i, 0, 0), pixel(&i, 1, 0)), ([10, 1, 2, 255], [0; 4]));
        (0..d.len()).for_each(|n| drop(any(d[..n].to_vec()))); // cut off anywhere: nothing, but no crash
        assert_eq!((base64(b"M"), base64(b"Ma"), base64(b"Man")), ("TQ==".into(), "TWE=".into(), "TWFu".into()));
    }
}
