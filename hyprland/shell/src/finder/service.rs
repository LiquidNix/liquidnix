//! What other programs call to show a file or a folder: org.freedesktop.FileManager1.
use super::{Place, clipboard};
use std::{ffi::OsString, path::PathBuf};
use zbus::interface;

struct Service<F, I>(F, I);

/// The files by their folders, in the order they came: a window for each folder.
fn places(uris: Vec<String>, inside: bool) -> Vec<Place> {
    let mut all: Vec<(PathBuf, Vec<OsString>)> = vec![];
    for p in uris.iter().filter_map(|u| clipboard::path(u)).filter(|p| p.is_absolute() && p.symlink_metadata().is_ok()) {
        let (dir, name) = match (p.parent(), p.file_name()) {
            (Some(d), Some(n)) if !(inside && p.is_dir()) => (d.to_path_buf(), Some(n.to_os_string())),
            _ => (p, None),
        };
        match all.iter_mut().find(|a| a.0 == dir) {
            Some(a) => a.1.extend(name),
            None => all.push((dir, name.into_iter().collect())),
        }
    }
    // Nobody wants more windows than this from one click
    all.truncate(10);
    all.into_iter().map(|(d, n)| Place(d, n)).collect()
}

#[interface(name = "org.freedesktop.FileManager1")]
impl<F: Fn(Place) + Send + Sync + 'static, I: Fn(PathBuf) + Send + Sync + 'static> Service<F, I> {
    fn show_folders(&self, uris: Vec<String>, _startup: String) {
        places(uris, true).into_iter().for_each(&self.0);
    }
    fn show_items(&self, uris: Vec<String>, _startup: String) {
        places(uris, false).into_iter().for_each(&self.0);
    }
    fn show_item_properties(&self, uris: Vec<String>, _startup: String) {
        uris.iter().filter_map(|u| clipboard::path(u)).filter(|p| p.is_absolute() && p.symlink_metadata().is_ok()).take(10).for_each(&self.1);
    }
}

/// Another file manager that has the name keeps it.
pub fn offer(open: impl Fn(Place) + Send + Sync + 'static, info: impl Fn(PathBuf) + Send + Sync + 'static) -> zbus::Result<()> {
    use zbus::fdo::{RequestNameFlags, RequestNameReply};
    let Some(bus) = super::menubar::bus() else { return Ok(()) };
    bus.object_server().at("/org/freedesktop/FileManager1", Service(open, info))?;
    let got = bus.request_name_with_flags("org.freedesktop.FileManager1", RequestNameFlags::DoNotQueue.into());
    match got {
        Ok(RequestNameReply::PrimaryOwner) => {}
        _ => eprintln!("liquidnix-finder: another program shows files for others"),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_window_for_each_folder() {
        let all = |inside| places(["file:///usr/bin/sh", "file:///usr/lib", "file:///usr/bin/env", "file:///not/there", "http://x/usr"].map(String::from).into(), inside);
        let shown: Vec<_> = all(false).into_iter().map(|p| (p.0, p.1)).collect();
        assert_eq!(shown, [("/usr/bin".into(), vec!["sh".into(), "env".into()]), ("/usr".into(), vec![OsString::from("lib")])]);
        assert_eq!(all(true)[1].0, PathBuf::from("/usr/lib"));
    }
}
