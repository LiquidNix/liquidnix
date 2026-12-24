//! Files from many folders in one view: those that a search finds, those that were used lately, and those with a tag. There is no index: the folders are read.
use super::{clipboard, folder::{self, Entry}};
use rustix::fs::{XattrFlags, lgetxattr, lremovexattr, lsetxattr};
use std::{collections::VecDeque, fs, io, os::unix::ffi::OsStrExt, path::{Path, PathBuf}, sync::Arc, time::{Duration, Instant}};

/// What a pane shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Source {
    #[default]
    Folder,
    /// Names with all of these words, in the home folder or only in the pane's own one.
    Search { text: String, home: bool },
    Recents,
    Tagged(String),
}

/// More than anybody looks through.
const MOST: usize = 2000;

/// Calls `say` with everything found so far, now and then, and with true at the end. It stops when that says false.
pub fn find(source: &Source, within: &Path, hidden: bool, say: impl Fn(Vec<Entry>, bool) -> bool) {
    match source {
        Source::Folder => {}
        Source::Recents => _ = say(recents(), true),
        Source::Search { text, .. } => {
            let words: Vec<String> = text.to_lowercase().split_whitespace().map(String::from).collect();
            walk(within, hidden, |p| {
                let name = p.file_name().unwrap_or_default().to_string_lossy().to_lowercase();
                words.iter().all(|w| name.contains(w.as_str()))
            }, say);
        }
        Source::Tagged(tag) => walk(within, hidden, |p| tags(p).iter().any(|t| t == tag), say),
    }
}

/// The nearest folders first. Links aren't followed, and what was thrown away isn't found.
fn walk(within: &Path, hidden: bool, fits: impl Fn(&Path) -> bool, say: impl Fn(Vec<Entry>, bool) -> bool) {
    let (mut all, mut new, mut told) = (vec![], false, Instant::now());
    let trash = crate::apps::data_home().join("Trash");
    let mut folders = VecDeque::from([within.to_path_buf()]);
    while let Some(dir) = folders.pop_front() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let (path, name) = (e.path(), e.file_name());
            if !hidden && (name.as_bytes().starts_with(b".") || name.as_bytes().ends_with(b"~")) || path == trash {
                continue;
            }
            if e.file_type().is_ok_and(|t| t.is_dir()) {
                folders.push_back(path.clone());
            }
            if fits(&path) {
                all.extend(entry(&path));
                new = true;
            }
        }
        if all.len() >= MOST {
            break;
        }
        // Also without anything new, to hear whether anybody still wants to know
        if told.elapsed() > Duration::from_millis(250) {
            told = Instant::now();
            if !say(if std::mem::take(&mut new) { all.clone() } else { vec![] }, false) {
                return;
            }
        }
    }
    all.truncate(MOST);
    say(all, true);
}

/// With its whole path as its name, so joining it to any folder gives where it is.
fn entry(path: &Path) -> Option<Entry> {
    Some(Entry { name: path.into(), ..folder::entry(path)? })
}

/// The files that programs say were opened, the last one first.
fn recents() -> Vec<Entry> {
    listed(&fs::read_to_string(crate::apps::data_home().join("recently-used.xbel")).unwrap_or_default()).into_iter().filter(|p| p.is_file()).take(200).filter_map(|p| entry(&p)).collect()
}
fn listed(text: &str) -> Vec<PathBuf> {
    let value = |s: &str, key: &str| Some(s.split_once(&format!(" {key}=\""))?.1.split_once('"')?.0.to_string());
    let mut all: Vec<(String, PathBuf)> = text.split("<bookmark").skip(1).filter_map(|b| {
        let b = b.split_once('>')?.0;
        let place = value(b, "href")?.replace("&apos;", "'").replace("&quot;", "\"").replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&");
        // Times are written so that their text has their order
        Some((value(b, "visited").or(value(b, "modified"))?, clipboard::path(&place)?))
    }).collect();
    all.sort_by(|a, b| b.0.cmp(&a.0));
    all.into_iter().map(|a| a.1).collect()
}

// ---- tags ----

/// Those of a new Mac, in its order, with the system's colours in light and dark.
pub const TAGS: [(&str, [(u8, u8, u8); 2]); 7] = [
    ("Red", [(255, 56, 60), (255, 66, 69)]), ("Orange", [(255, 141, 40), (255, 146, 48)]), ("Yellow", [(255, 204, 0), (255, 214, 0)]), ("Green", [(52, 199, 89), (48, 209, 88)]),
    ("Blue", [(0, 136, 255), (0, 145, 255)]), ("Purple", [(203, 48, 224), (219, 52, 242)]), ("Gray", [(142, 142, 147), (152, 152, 157)]),
];
/// Where other file managers have them too: names with commas between.
const TAGGED: &str = "user.xdg.tags";

pub fn tags(path: &Path) -> Arc<[String]> {
    let mut room = [0u8; 1024];
    match lgetxattr(path, TAGGED, &mut room) {
        Ok(n) => String::from_utf8_lossy(&room[..n]).split(',').map(str::trim).filter(|t| !t.is_empty()).map(String::from).collect(),
        Err(_) => [].into(),
    }
}
/// Every one of them gets this tag, or loses it. The other tags stay.
pub fn tag(files: &[PathBuf], tag: &str, on: bool) -> io::Result<()> {
    for f in files {
        // Too long for us to read: then it can't be written again either
        if lgetxattr(f, TAGGED, &mut [0u8; 0][..]).is_ok_and(|n| n > 1024) {
            return Err(io::Error::other("It has more tags than can be changed here."));
        }
        let mut all: Vec<String> = tags(f).iter().filter(|t| *t != tag).cloned().collect();
        if on {
            all.push(tag.into());
        }
        match all.is_empty() {
            true => match lremovexattr(f, TAGGED) {
                Err(e) if e != rustix::io::Errno::NODATA => return Err(e.into()),
                _ => {}
            },
            false => lsetxattr(f, TAGGED, all.join(",").as_bytes(), XattrFlags::empty())?,
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_come_and_go_and_leave_others_alone() {
        let f = std::env::temp_dir().join(format!("liquidnix-tags-{}", std::process::id()));
        fs::write(&f, "").unwrap();
        // Not every kind of disk has room for them
        if lsetxattr(&f, TAGGED, b"Mine", XattrFlags::empty()).is_ok() {
            tag(&[f.clone()], "Red", true).unwrap();
            assert_eq!(tags(&f)[..], ["Mine", "Red"]);
            tag(&[f.clone()], "Mine", false).unwrap();
            tag(&[f.clone()], "Red", false).unwrap();
            assert!(tags(&f).is_empty() && lgetxattr(&f, TAGGED, &mut [0u8; 9]).is_err());
        }
        fs::remove_file(f).unwrap();
    }
    #[test]
    fn finds_names_with_all_words() {
        let dir = std::env::temp_dir().join(format!("liquidnix-find-{}", std::process::id()));
        fs::create_dir_all(dir.join("Trip to Rome/.hidden")).unwrap();
        for f in ["Trip to Rome/rome trip.txt", "Trip to Rome/.hidden/trip rome", "rome.txt"] {
            fs::write(dir.join(f), "").unwrap();
        }
        let found = std::cell::RefCell::new(vec![]);
        find(&Source::Search { text: "TRIP ro".into(), home: false }, &dir, false, |all, last| { if last { *found.borrow_mut() = all } true });
        let names: Vec<_> = found.borrow().iter().map(|e| e.shown.clone()).collect();
        assert_eq!((names, PathBuf::from(&found.borrow()[1].name)), (vec!["Trip to Rome".to_string(), "rome trip.txt".into()], dir.join("Trip to Rome/rome trip.txt")));
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_last_used_first() {
        let text = r#"<xbel><bookmark href="file:///a%20b.txt" added="2026-01-01T00:00:00Z" modified="2026-01-01T00:00:00Z" visited="2026-01-02T00:00:00Z"><title>x</title></bookmark>
            <bookmark href="file:///c&amp;d" added="2026-01-01T00:00:00Z" modified="2026-01-05T00:00:00Z" visited="2026-01-05T00:00:00Z"/><bookmark href="https://example.com/" visited="2026-01-06T00:00:00Z"/></xbel>"#;
        assert_eq!(listed(text), [PathBuf::from("/c&d"), "/a b.txt".into()]);
    }
}
