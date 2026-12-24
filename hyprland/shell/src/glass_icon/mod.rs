//! Puts a flat icon on macOS's tile, as IconServices does with an app whose icon has no layers: ISFallbackIconFactory (7ff814aca386) and
//! ISIconStackComposer (7ff814b00a68). The glass is drawn by `icon` (../../../../tools/installer/icon.c). The pictures are in a folder of their own; the
//! original icon is never changed, so to go back is only to look at it again (`Icons::path` in ../apps.rs).
use crate::{apps::{self, App, Icons}, assets};
use cairo::{Context, Filter, Format, ImageSurface};
use shape::{Kind, Picture};
use std::{collections::HashMap, fs::{self, File}, io::Write, path::{Path, PathBuf}, process::{Command, Stdio}, sync::{Mutex, atomic::{AtomicUsize, Ordering::Relaxed}}, time::UNIX_EPOCH};

pub mod shape;

/// Goes up when the drawing changes: then all of them are made again.
const VERSION: u32 = 1;
const SIDE: i32 = 512;
/// The tile in the finished picture: 824 of 1024.
const INSET: f64 = 100. / 1024.;
/// How large a picture is on the grey tile: by its shape.
const FREE: f64 = 0.84;
const ROUND: f64 = 0.73;
const OTHER: f64 = 0.68;
/// The grey tile: from above to below, and between these heights.
const GREY: (f64, f64) = (0.88, 0.75);
const RAMP: (f64, f64) = (0.1, 0.9);

/// What becomes of a flat picture.
struct Made {
    picture: Picture,
    /// Of the tile. 1: it is the tile.
    size: f64,
}

fn made(p: Picture) -> Made {
    let Some((b, radius)) = shape::detect(&p) else {
        return Made { picture: shape::without_shadow(&p).unwrap_or(p), size: FREE };
    };
    if radius == 0 && (b.w, b.h) == (p.w, p.h) {
        return Made { picture: p, size: 1. };
    }
    let cut = p.cut(b);
    match shape::kind(b.w, b.h, radius) {
        Kind::Rounder => {
            let standard = (b.w.min(b.h) as f64 * shape::STANDARD) as f32;
            Made { picture: shape::with_corners(cut, radius, standard.ceil() as i32), size: 1. }
        }
        Kind::Standard | Kind::Fuller => Made { picture: cut, size: 1. },
        Kind::Circle => Made { picture: cut, size: ROUND },
        _ => Made { picture: cut, size: OTHER },
    }
}

/// Of any form, at most as large as the finished icon.
fn read(path: &Path) -> Option<Picture> {
    let svg = path.extension().is_some_and(|e| e == "svg" || e == "svgz");
    let png = if svg {
        let side = SIDE.to_string();
        Command::new("rsvg-convert").args(["-a", "-w", &side, "-h", &side]).arg(path).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?.stdout
    } else {
        apps::pictures::png(path)?
    };
    let from = ImageSurface::create_from_png(&mut &*png).ok()?;
    let k = (SIDE as f64 / from.width().max(from.height()) as f64).min(1.);
    let (w, h) = ((from.width() as f64 * k).round() as i32, (from.height() as f64 * k).round() as i32);
    let mut to = ImageSurface::create(Format::ARgb32, w, h).ok()?;
    {
        let c = Context::new(&to).ok()?;
        c.scale(w as f64 / from.width() as f64, h as f64 / from.height() as f64);
        c.set_source_surface(&from, 0., 0.).ok()?;
        c.source().set_filter(Filter::Best);
        c.paint().ok()?;
    }
    let stride = to.stride() as usize;
    let data = to.data().ok()?;
    let rows = (0..h as usize).flat_map(|y| data[y * stride..][..w as usize * 4].chunks(4).map(|c| [c[2], c[1], c[0], c[3]]).collect::<Vec<_>>());
    Some(Picture { w, h, data: rows.collect() })
}
fn write(p: &Picture, path: &Path) -> Option<()> {
    let bytes = p.data.iter().flat_map(|c| [c[2], c[1], c[0], c[3]]).collect::<Vec<u8>>();
    let s = ImageSurface::create_for_data(bytes, Format::ARgb32, p.w, p.h, p.w * 4).ok()?;
    s.write_to_png(&mut File::create(path).ok()?).ok()
}

/// The program that draws the glass.
fn drawer() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(p) = std::env::var_os("ICON") {
        return Some(p.into());
    }
    [apps::program().with_file_name("icon"), "/usr/share/liquidnix/import/icon".into()].into_iter().find(|p| p.is_file())
}
pub fn possible() -> bool {
    drawer().is_some()
}

fn convert(from: &Path, to: &Path) -> Option<()> {
    static COUNT: AtomicUsize = AtomicUsize::new(0);
    let m = made(read(from)?);
    // It can't read names with spaces: its files have a number, and it runs in their folder
    let (dir, n) = (to.parent()?, COUNT.fetch_add(1, Relaxed));
    let (flat, new) = (dir.join(format!("{n}.flat")), dir.join(format!("{n}.new")));
    write(&m.picture, &flat)?;
    let most = m.picture.w.max(m.picture.h) as f64;
    let (w, h) = (1024. * m.size * m.picture.w as f64 / most, 1024. * m.size * m.picture.h as f64 / most);
    let ((a, b), (from, until)) = (GREY, RAMP);
    let job = format!(
        "{n}.new\n{SIDE} {INSET} 0 0\nbg {a} {a} {a} 1 {b} {b} {b} 1 {from} {until}\ngroup 1 0 0 0 0 0 0 0 1\npng {n}.flat {} {} {w} {h} 0 1 0 0\nend\n",
        (1024. - w) / 2., (1024. - h) / 2.
    );
    let mut child = Command::new(drawer()?).current_dir(dir).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().ok()?;
    let sent = child.stdin.take()?.write_all(job.as_bytes());
    let worked = child.wait().is_ok_and(|s| s.success()) && sent.is_ok();
    let _ = fs::remove_file(&flat);
    if worked { fs::rename(&new, to).ok() } else { fs::remove_file(&new).ok().and(None) }
}

/// The names of the icons that can be converted, with their files. macOS's own are finished, and so are the ones made from them.
pub fn flat(apps: &[App], icons: &Icons) -> Vec<(String, PathBuf)> {
    let own = assets::all("icons");
    let mut all: Vec<(String, PathBuf)> = apps.iter().filter(|a| !a.hidden && !a.icon.is_empty()).filter_map(|a| Some((a.icon.clone(), icons.original(&a.icon)?))).collect();
    all.retain(|(name, path)| !own.iter().any(|o| path.starts_with(o)) && !Path::new(name).file_name().is_some_and(|n| n.to_string_lossy().starts_with("com.apple.")));
    all.sort();
    all.dedup();
    all
}

/// Makes what is missing or out of date, a few at a time. True if something is new.
pub fn fill(apps: &[App], icons: &Icons) -> bool {
    let dir = apps::glass_dir();
    let Some(_alone) = fs::create_dir_all(&dir).ok().and_then(|_| File::create(dir.join("lock")).ok()).filter(|l| l.lock().is_ok()) else { return false };
    let age = |p: &Path| fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    let old = fs::read_to_string(dir.join("index")).unwrap_or_default();
    let old: HashMap<&str, &str> = old.lines().filter_map(|l| l.split_once('\t')).collect();
    let wanted: Vec<(String, PathBuf, String)> = flat(apps, icons).into_iter().map(|(name, path)| {
        let from = format!("{VERSION} {} {}", age(&path), path.display());
        (apps::glass_name(&name), path, from)
    }).collect();
    let jobs: Vec<_> = wanted.iter().filter(|(name, _, from)| old.get(name.as_str()) != Some(&from.as_str())).collect();
    if jobs.is_empty() {
        return false;
    }
    let (next, failed) = (AtomicUsize::new(0), Mutex::new(vec![]));
    std::thread::scope(|s| {
        for _ in 0..std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 4) {
            s.spawn(|| while let Some((name, path, _)) = jobs.get(next.fetch_add(1, Relaxed)) {
                let to = dir.join(format!("{name}.png"));
                if convert(path, &to).is_none() {
                    let _ = fs::remove_file(&to);
                    failed.lock().unwrap().push(name.as_str());
                }
            });
        }
    });
    // Also those that failed: they would fail again. Whatever isn't in it belongs to an app that is gone.
    failed.lock().unwrap().iter().for_each(|n| eprintln!("liquidnix: the icon {n} can't be converted"));
    for f in fs::read_dir(&dir).into_iter().flatten().flatten().map(|f| f.path()).filter(|f| f.extension().is_some_and(|e| e == "png")) {
        if !wanted.iter().any(|w| f.file_stem().is_some_and(|s| s == w.0.as_str())) {
            let _ = fs::remove_file(f);
        }
    }
    let lines: String = wanted.iter().map(|(name, _, from)| format!("{name}\t{from}\n")).collect();
    fs::write(dir.join("index.new"), lines).and_then(|_| fs::rename(dir.join("index.new"), dir.join("index"))).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sizes_on_the_tile() {
        use shape::tests::tile;
        assert_eq!(made(tile(400, 200., [9; 3])).size, ROUND);
        assert_eq!(made(tile(400, 20., [9; 3])).size, OTHER);
        assert_eq!(made(tile(512, 0., [9; 3])).size, 1.);
        let app = made(tile(400, 90., [9; 3]));
        assert_eq!((app.size, app.picture.w), (1., 400));
        // Rounder than the standard: the corners are painted in as far as the standard needs them
        let round = made(tile(400, 116., [9, 9, 200])).picture;
        let d = (400. * 0.26 * (1. - 0.5f64.sqrt())).ceil() as i32;
        assert_eq!(round.at(d, d), [9, 9, 200, 255]);
    }
    /// FLAT=folder of PNGs, OUT=folder: to look at them.
    #[test]
    #[ignore]
    fn a_whole_folder() {
        let (from, to) = (PathBuf::from(std::env::var("FLAT").unwrap()), PathBuf::from(std::env::var("OUT").unwrap()));
        let all: Vec<_> = fs::read_dir(from).unwrap().flatten().map(|f| f.path()).collect();
        std::thread::scope(|s| all.chunks(all.len().div_ceil(4)).for_each(|part| _ = s.spawn(|| part.iter().for_each(|f| {
            if convert(f, &to.join(f.file_name().unwrap())).is_none() { println!("no {}", f.display()) }
        }))));
    }
}
