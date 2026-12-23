//! Files on the clipboard, in the forms that other file managers know. A small process of our own offers them (`liquidnix-finder --clipboard`), so they stay
//! there when the window is gone, until something else is copied.
use std::{error::Error, ffi::OsStr, io::{Read, Write}, os::unix::{ffi::OsStrExt, process::CommandExt}, path::{Path, PathBuf}, process::{Command, Stdio}};
use wayland_client::{
    Connection, Dispatch, QueueHandle, delegate_noop, event_created_child,
    globals::{GlobalListContents, registry_queue_init},
    protocol::{wl_registry::WlRegistry, wl_seat::WlSeat},
};
use wayland_protocols::ext::data_control::v1::client::{
    ext_data_control_device_v1::{self, ExtDataControlDeviceV1}, ext_data_control_manager_v1::ExtDataControlManagerV1, ext_data_control_offer_v1::ExtDataControlOfferV1,
    ext_data_control_source_v1::{self, ExtDataControlSourceV1},
};

const GNOME: &str = "x-special/gnome-copied-files";
const LIST: &str = "text/uri-list";
const KDE_CUT: &str = "application/x-kde-cutselection";

pub fn uri(path: &Path) -> String {
    let mut text = "file://".to_string();
    for b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(b) { text.push(*b as char) } else { text += &format!("%{b:02X}") }
    }
    text
}
/// Only files of this computer.
pub fn path(uri: &str) -> Option<PathBuf> {
    let rest = uri.trim_end_matches('\r').strip_prefix("file://")?;
    let rest = &rest[rest.find('/')?..];
    super::files::decoded(rest.as_bytes())
}

/// What each form holds.
fn form(kind: &str, paths: &[PathBuf]) -> Vec<u8> {
    let join = |all: Vec<Vec<u8>>, by: &[u8]| all.join(by);
    match kind {
        GNOME => join(std::iter::once(b"copy".to_vec()).chain(paths.iter().map(|p| uri(p).into_bytes())).collect(), b"\n"),
        LIST => paths.iter().flat_map(|p| (uri(p) + "\r\n").into_bytes()).collect(),
        // As the Finder does: a text gets the names
        _ => join(paths.iter().map(|p| p.file_name().unwrap_or(p.as_os_str()).as_bytes().to_vec()).collect(), b"\n"),
    }
}
const TEXTS: [&str; 5] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "TEXT", "STRING"];

/// What is dragged by one of our windows has this form too, with the disk it is on in its name, so that another of our windows knows before it is let go.
const OURS: &str = "application/x-liquidnix-files;disk=";
/// The forms of what is dragged. Without "copy" or "cut": that form belongs to the clipboard.
pub fn dragged(paths: &[PathBuf]) -> Vec<(String, Vec<u8>)> {
    let disk = disk_of(paths).map_or("several".into(), |d| d.to_string());
    [format!("{OURS}{disk}"), LIST.into()].into_iter().chain(TEXTS.map(String::from)).map(|k| { let data = form(if k.starts_with(OURS) { LIST } else { &k }, paths); (k, data) }).collect()
}
/// The one disk that all of them are on.
pub fn disk_of(paths: &[PathBuf]) -> Option<u64> {
    let disk = |p: &PathBuf| Some(std::os::unix::fs::MetadataExt::dev(&std::fs::symlink_metadata(p).ok()?));
    let first = disk(paths.first()?)?;
    paths.iter().all(|p| disk(p) == Some(first)).then_some(first)
}
/// Which of the forms on offer we take.
pub fn best(offered: &[String]) -> Option<String> {
    offered.iter().find(|k| k.starts_with(OURS)).or(offered.iter().find(|k| *k == LIST)).cloned()
}
/// The disk, if one of our windows gave it out.
pub fn ours(kind: &str) -> Option<u64> {
    kind.strip_prefix(OURS)?.parse().ok()
}
pub fn listed(data: &[u8]) -> Vec<PathBuf> {
    String::from_utf8_lossy(data).lines().filter(|l| !l.starts_with('#')).filter_map(path).collect()
}

pub fn copy(paths: &[PathBuf]) -> Result<(), String> {
    let program = crate::apps::program();
    let mut child = Command::new(program).arg("--clipboard").stdin(Stdio::piped()).stdout(Stdio::null()).process_group(0).spawn().map_err(|e| e.to_string())?;
    let all = paths.iter().map(|p| p.as_os_str().as_bytes()).collect::<Vec<_>>().join(&0);
    let sent = child.stdin.take().map(|mut i| i.write_all(&all));
    std::thread::spawn(move || child.wait());
    sent.unwrap_or(Ok(())).map_err(|e| e.to_string())
}

/// The files on the clipboard, and whether another program cut them. It waits for that program, so not on the window's thread.
pub fn files() -> (Vec<PathBuf>, bool) {
    let paste = |args: &[&str]| -> Option<String> {
        let out = Command::new("wl-paste").args(args).stderr(Stdio::null()).output().ok().filter(|o| o.status.success())?;
        String::from_utf8(out.stdout).ok()
    };
    let kinds = paste(&["--list-types"]).unwrap_or_default();
    let has = |k: &str| kinds.lines().any(|l| l == k);
    if has(GNOME) {
        let text = paste(&["-n", "-t", GNOME]).unwrap_or_default();
        return (text.lines().skip(1).filter_map(path).collect(), text.lines().next() == Some("cut"));
    }
    if !has(LIST) {
        return (vec![], false);
    }
    let cut = has(KDE_CUT) && paste(&["-n", "-t", KDE_CUT]).is_some_and(|t| t.starts_with('1'));
    (paste(&["-n", "-t", LIST]).unwrap_or_default().lines().filter(|l| !l.starts_with('#')).filter_map(path).collect(), cut)
}
/// After what was cut has been moved.
pub fn clear() {
    let _ = Command::new("wl-copy").arg("--clear").status();
}

struct Holder {
    paths: Vec<PathBuf>,
    over: bool,
}

/// The process that offers them. It reads the paths from its input, with a zero between them.
pub fn hold() -> Result<(), Box<dyn Error>> {
    let mut all = vec![];
    std::io::stdin().read_to_end(&mut all)?;
    let paths: Vec<PathBuf> = all.split(|b| *b == 0).filter(|p| !p.is_empty()).map(|p| OsStr::from_bytes(p).into()).collect();
    if paths.is_empty() {
        return Ok(());
    }
    let connection = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Holder>(&connection)?;
    let q = queue.handle();
    let manager: ExtDataControlManagerV1 = globals.bind(&q, 1..=1, ())?;
    let seat: WlSeat = globals.bind(&q, 1..=1, ())?;
    let device = manager.get_data_device(&seat, &q, ());
    let source = manager.create_data_source(&q, ());
    for kind in [GNOME, LIST].into_iter().chain(TEXTS) {
        source.offer(kind.into());
    }
    device.set_selection(Some(&source));
    let mut holder = Holder { paths, over: false };
    while !holder.over {
        queue.blocking_dispatch(&mut holder)?;
    }
    Ok(())
}

impl Dispatch<ExtDataControlSourceV1, ()> for Holder {
    fn event(state: &mut Self, _: &ExtDataControlSourceV1, event: ext_data_control_source_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_data_control_source_v1::Event::Send { mime_type, fd } => {
                crate::window::give(fd, form(&mime_type, &state.paths).into());
            }
            ext_data_control_source_v1::Event::Cancelled => state.over = true,
            _ => {}
        }
    }
}
impl Dispatch<ExtDataControlDeviceV1, ()> for Holder {
    fn event(state: &mut Self, _: &ExtDataControlDeviceV1, event: ext_data_control_device_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match event {
            ext_data_control_device_v1::Event::DataOffer { id } => id.destroy(),
            ext_data_control_device_v1::Event::Finished => state.over = true,
            _ => {}
        }
    }
    event_created_child!(Holder, ExtDataControlDeviceV1, [ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE => (ExtDataControlOfferV1, ())]);
}
impl Dispatch<WlRegistry, GlobalListContents> for Holder {
    fn event(_: &mut Self, _: &WlRegistry, _: wayland_client::protocol::wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(Holder: ignore WlSeat);
delegate_noop!(Holder: ExtDataControlManagerV1);
delegate_noop!(Holder: ignore ExtDataControlOfferV1);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn addresses_of_files() {
        let odd = PathBuf::from(OsStr::from_bytes(b"/tmp/a b%\xff\n\xc3\xa9.txt"));
        assert_eq!(uri(&odd), "file:///tmp/a%20b%25%FF%0A%C3%A9.txt");
        assert_eq!(path(&uri(&odd)), Some(odd));
        assert_eq!(path("file://localhost/etc\r"), Some("/etc".into()));
        for bad in ["http://x/y", "file://", "file:///a%0", "file:///a%zz", "file:///a%00b"] {
            assert_eq!(path(bad), None, "{bad}");
        }
        let two = ["/a b".into(), "/c".into()];
        assert_eq!(form(GNOME, &two), b"copy\nfile:///a%20b\nfile:///c");
        assert_eq!(form(LIST, &two), b"file:///a%20b\r\nfile:///c\r\n");
        assert_eq!(form("text/plain", &two), b"a b\nc");
        let all = dragged(&["/".into()]);
        let kinds: Vec<String> = all.iter().map(|f| f.0.clone()).collect();
        assert_eq!(ours(&best(&kinds).unwrap()), disk_of(&["/".into()]));
        assert_eq!((best(&["text/plain".into()]), best(&[LIST.into()]).as_deref(), ours(LIST)), (None, Some(LIST), None));
        assert_eq!(listed(b"# note\r\nfile:///a%20b\r\nhttp://x/\r\nfile:///c\r\n"), two);
    }
}
