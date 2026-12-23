//! Test tool: the lock screen as a file, without locking anything.
//! lockshot WALLPAPER WIDTH HEIGHT SCALE TIME DATE NAME PICTURE|- TYPED OUT.ppm [MESSAGE]        sizes in points; TYPED: how many characters are in the field
#![allow(dead_code)]
#[path = "../src/assets.rs"]
mod assets;
#[path = "../src/draw.rs"]
mod draw;
#[path = "../src/font.rs"]
mod font;
#[path = "../src/lock/scene.rs"]
mod scene;
mod apps {
    pub fn data_home() -> std::path::PathBuf {
        std::path::PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".local/share")
    }
}

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let (w, h, scale): (f64, f64, f64) = (a[1].parse().unwrap(), a[2].parse().unwrap(), a[3].parse().unwrap());
    let (pw, ph) = ((w * scale) as usize, (h * scale) as usize);
    let mut picture = scene::load(a[0].as_ref(), pw, ph).expect("no wallpaper");
    let p = scene::places(w, h);
    let dark = scene::bright(&picture, &p, scale);
    let face = scene::load(a[7].as_ref(), (54. * scale) as usize, (54. * scale) as usize);
    let start = std::time::Instant::now();
    scene::still(&mut picture, &p, scale, &scene::Still { time: Some(&a[4]), date: &a[5], name: &a[6], picture: face.as_ref(), layout: Some("Belgian"), message: a.get(10).map_or("", |m| m) });
    let middle = start.elapsed();
    scene::field(&mut picture, &p, scale, dark, &scene::Field { typed: a[8].parse().unwrap(), caret: true, ..Default::default() });
    eprintln!("still {middle:?}, field {:?}, dark {dark}", start.elapsed() - middle);
    let mut out = vec![0; pw * ph * 4];
    picture.bytes(&mut out, scene::Area { x: 0, y: 0, w: pw, h: ph });
    let rgb: Vec<u8> = out.chunks_exact(4).flat_map(|p| [p[2], p[1], p[0]]).collect();
    std::fs::write(&a[9], [format!("P6 {pw} {ph} 255\n").into_bytes(), rgb].concat()).unwrap();
}
