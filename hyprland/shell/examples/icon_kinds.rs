//! Which of macOS's kinds each picture is:   icon_kinds FILE...   (each as PNG)
#[path = "../src/glass_icon/shape.rs"]
#[allow(dead_code)]
mod shape;
fn main() {
    for f in std::env::args().skip(1) {
        let Some(p) = std::fs::File::open(&f).ok().and_then(|mut i| cairo::ImageSurface::create_from_png(&mut i).ok()) else { println!("unreadable {f}"); continue };
        let (w, h) = (p.width(), p.height());
        let mut own = cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).unwrap();
        {
            let c = cairo::Context::new(&own).unwrap();
            c.set_source_surface(&p, 0., 0.).unwrap();
            c.paint().unwrap();
        }
        let stride = own.stride() as usize;
        let data = own.data().unwrap();
        let data = (0..h as usize).flat_map(|y| data[y * stride..][..w as usize * 4].chunks(4).map(|c| [c[2], c[1], c[0], c[3]]).collect::<Vec<_>>()).collect();
        match shape::detect(&shape::Picture { w, h, data }) {
            Some((b, r)) => println!("{:?} {w}x{h} {},{} {}x{} r{r} {f}", shape::kind(b.w, b.h, r), b.x, b.y, b.w, b.h),
            None => println!("none {w}x{h} {f}"),
        }
    }
}
