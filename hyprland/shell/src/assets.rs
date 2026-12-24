//! Where Apple's files are (docs/apple-files.md): the person's own in ~/.local/share/liquidnix, or macosui as it was called at first, then those that `liquidnix import` made for the whole computer.
//! LIQUIDNIX_APPLE names one folder to use instead of all, for tests.
use std::path::PathBuf;

fn places() -> Vec<PathBuf> {
    match std::env::var("LIQUIDNIX_APPLE").ok().filter(|p| p.starts_with('/')) {
        Some(only) => vec![only.into()],
        None => vec![crate::apps::data_home().join("liquidnix"), crate::apps::data_home().join("macosui"), "/var/lib/liquidnix/apple/current".into()],
    }
}
/// The picture for the dark look: "NAME (dark).jpg" beside it.
#[allow(dead_code)]
pub fn dark_one(p: &std::path::Path) -> Option<PathBuf> {
    let name = format!("{} (dark).{}", p.file_stem()?.to_str()?, p.extension()?.to_str()?);
    Some(p.with_file_name(name)).filter(|p| p.is_file())
}
/// The first place that has this file or folder; if none has, where it would be.
pub fn path(name: impl AsRef<std::path::Path>) -> PathBuf {
    let all = places();
    all.iter().map(|p| p.join(&name)).find(|p| p.exists()).unwrap_or_else(|| all[0].join(&name))
}
/// The same in every place, the person's own first.
#[allow(dead_code)]
pub fn all(name: &str) -> Vec<PathBuf> {
    places().iter().map(|p| p.join(name)).collect()
}
