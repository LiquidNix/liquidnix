//! The Trash: the freedesktop.org one of the home folder and of every mounted disk. Our own code, because `gio trash` only works with gvfs, which many
//! systems don't have.
use crate::apps::{self, App};
use std::{env, fs, io, os::unix::fs::{MetadataExt, PermissionsExt}, path::{Path, PathBuf}};

/// The places of the disks that can have a Trash of their own. What we throw away goes to one of these or to the home folder's, and what we show and
/// empty is looked for in the same ones: nothing may end where nobody sees it.
pub fn disks() -> Vec<PathBuf> {
    // Only for the real home folder: a test with a folder of its own must never see the disks.
    let user = uid().to_string();
    let real = fs::read_to_string("/etc/passwd").unwrap_or_default().lines().find_map(|l| {
        let f: Vec<&str> = l.split(':').collect();
        (f.get(2)? == &user).then(|| PathBuf::from(f[5]))
    });
    if real.is_none_or(|h| apps::data_home() != h.join(".local/share") || env::var_os("HOME").is_none_or(|e| h != Path::new(&e))) {
        return vec![];
    }
    local(&fs::read_to_string("/proc/self/mounts").unwrap_or_default())
}
/// From the kernel's list. Disks and memory only: asking a server that is away would wait for it.
fn local(mounts: &str) -> Vec<PathBuf> {
    let mut all = vec![];
    for line in mounts.lines() {
        let mut parts = line.split(' ');
        let (Some(from), Some(place), Some(kind)) = (parts.next(), parts.next(), parts.next()) else { continue };
        let place = PathBuf::from(place.replace("\\040", " ").replace("\\011", "\t").replace("\\012", "\n").replace("\\134", "\\"));
        if (from.starts_with("/dev/") || ["tmpfs", "zfs", "bcachefs"].contains(&kind)) && !all.contains(&place) {
            all.push(place);
        }
    }
    all
}

/// The folders with `files` and `info` in them; the home folder's is the first.
pub fn trashes() -> Vec<PathBuf> {
    let mut all = vec![apps::data_home().join("Trash")];
    let user = uid();
    for place in disks() {
        for dir in [place.join(format!(".Trash-{user}")), place.join(format!(".Trash/{user}"))] {
            // The rules of the specification: a real folder, and ours
            if fs::symlink_metadata(&dir).is_ok_and(|m| m.is_dir() && m.uid() == user) && !all.contains(&dir) {
                all.push(dir);
            }
        }
    }
    all
}

/// The user's number, without a crate for it: the owner of our own process's folder.
pub fn uid() -> u32 {
    fs::metadata("/proc/self").map_or(u32::MAX, |m| m.uid())
}

pub fn full() -> bool {
    trashes().iter().any(|t| fs::read_dir(t.join("files")).is_ok_and(|mut d| d.next().is_some()))
}
/// How many things `empty` would delete, as people count them.
#[allow(dead_code)] // for the Finder
pub fn count() -> usize {
    trashes().iter().map(|t| fs::read_dir(t.join("files")).map_or(0, |d| d.count())).sum()
}
/// The disk that a Trash of its own belongs to: PLACE/.Trash-1000 or PLACE/.Trash/1000.
#[allow(dead_code)] // for the Finder
pub fn disk_of(trash: &Path) -> Option<&Path> {
    let (name, up, user) = (trash.file_name()?.to_str()?, trash.parent()?, uid().to_string());
    if name.strip_prefix(".Trash-") == Some(&user) {
        Some(up)
    } else {
        up.parent().filter(|_| name == user && up.file_name().is_some_and(|n| n == ".Trash"))
    }
}

/// Folders without the right to write, such as a module cache, can't be emptied before they get it.
fn unlock(dir: &Path) {
    if let Ok(m) = fs::symlink_metadata(dir) && m.is_dir() {
        let _ = fs::set_permissions(dir, fs::Permissions::from_mode(m.mode() | 0o700));
        fs::read_dir(dir).into_iter().flatten().flatten().for_each(|e| unlock(&e.path()));
    }
}

pub fn remove(path: &Path) -> io::Result<()> {
    if !fs::symlink_metadata(path)?.is_dir() {
        return fs::remove_file(path); // a link itself, never what it points to
    }
    fs::remove_dir_all(path).or_else(|_| {
        unlock(path);
        fs::remove_dir_all(path)
    })
}

/// Deletes what is in the Trash for good, and tells what could not be deleted.
pub fn empty() -> Vec<String> {
    let mut failed = vec![];
    for trash in trashes() {
        for part in ["files", "info", "expunged"] {
            for e in fs::read_dir(trash.join(part)).into_iter().flatten().flatten() {
                let of = |p: &Path| p.file_name().unwrap_or_default().to_string_lossy().to_string();
                let name = of(&e.path());
                // The note about a file stays for as long as the file
                if part == "info" && name.strip_suffix(".trashinfo").is_some_and(|n| fs::symlink_metadata(trash.join("files").join(n)).is_ok()) {
                    continue;
                }
                if let Err(error) = remove(&e.path()) {
                    failed.push(format!("{}: {error}", e.path().display()));
                }
            }
        }
        let _ = fs::remove_file(trash.join("directorysizes"));
    }
    failed
}

/// A command that shows the Trash in the app for folders.
pub fn open(apps: &[App], folders: &str) -> String {
    let program = apps::find(apps, folders).exec.and_then(|e| e.split_whitespace().next().map(String::from)).unwrap_or_default();
    let program = program.rsplit('/').next().unwrap_or_default().to_string();
    if program == "liquidnix-finder" {
        return "exec liquidnix-finder --trash".into();
    }
    let kde = ["dolphin", "krusader", "konqueror"].iter().any(|n| program.ends_with(n));
    let gvfs = Path::new("/usr/lib/gvfsd-trash").exists() || Path::new("/usr/libexec/gvfsd-trash").exists() || Path::new("/usr/lib/gvfs/gvfsd-trash").exists();
    if kde {
        format!("exec {program} trash:/")
    } else if gvfs {
        "exec gio open trash:///".into()
    } else {
        format!("exec xdg-open {}", apps::shell_quote(&apps::data_home().join("Trash/files").to_string_lossy()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disks_and_memory_but_no_servers() {
        let text = "/dev/sda1 / ext4 rw 0 0\ntmpfs /tmp tmpfs rw 0 0\nproc /proc proc rw 0 0\nme@away: /home/me/far fuse.sshfs rw 0 0\nnas:/x /mnt/nas nfs4 rw 0 0\n/dev/sdb1 /run/media/me/MY\\040STICK vfat rw 0 0\n";
        assert_eq!(local(text), ["/", "/tmp", "/run/media/me/MY STICK"].map(PathBuf::from));
    }

    #[test]
    fn deletes_links_and_locked_folders_but_nothing_outside() {
        let dir = env::temp_dir().join(format!("liquidnix-trash-{}", std::process::id()));
        let (inside, outside) = (dir.join("files"), dir.join("outside"));
        fs::create_dir_all(inside.join("locked/deep")).unwrap();
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("keep"), "x").unwrap();
        fs::write(inside.join("locked/deep/file"), "x").unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("locked/link")).unwrap();
        std::os::unix::fs::symlink(&outside, inside.join("link")).unwrap();
        fs::set_permissions(inside.join("locked/deep"), fs::Permissions::from_mode(0o500)).unwrap();
        fs::read_dir(&inside).unwrap().flatten().for_each(|e| remove(&e.path()).unwrap());
        assert_eq!(fs::read_dir(&inside).unwrap().count(), 0);
        assert!(outside.join("keep").exists());
        fs::remove_dir_all(dir).unwrap();
    }
}
