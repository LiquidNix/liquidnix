//! Files that are dropped on the Dock's Trash: DOCKTrashTile's `dragEnter:`, `dragLeave:` and `dragDrop:` (1000f41fd, 1000f441f, 1000f4561). The tile is dark
//! and has its label while they are over it. The sound comes only if they could be moved (1000a895c).
use crate::{Action, Event, State, alert::Question, apps};
use smithay_client_toolkit::{
    data_device_manager::{WritePipe, data_device::DataDeviceHandler, data_offer::{DataOfferHandler, DragOffer}, data_source::DataSourceHandler},
    delegate_data_device,
};
use std::{fs::File, io::Read, os::fd::OwnedFd, process::{Command, Stdio}};
use wayland_client::{Connection, QueueHandle, protocol::{wl_data_device::WlDataDevice, wl_data_device_manager::DndAction, wl_data_source::WlDataSource, wl_surface::WlSurface}};

const LIST: &str = "text/uri-list";

/// The addresses of files in a list, and nothing if something else is in it.
fn files(list: &str) -> Vec<&str> {
    let all: Vec<&str> = list.lines().map(str::trim_end).filter(|l| !l.is_empty() && !l.starts_with('#')).collect();
    if all.iter().all(|l| l.starts_with("file:///")) { all } else { vec![] }
}

fn to_trash(list: &str) -> Result<bool, String> {
    let all = files(list);
    if all.is_empty() {
        return Ok(false);
    }
    let own = Some(apps::program().with_file_name("liquidnix-finder")).filter(|p| p.is_file());
    let done = Command::new(own.unwrap_or("liquidnix-finder".into())).arg("--put-in-trash").args(all).stdin(Stdio::null()).output().map_err(|e| e.to_string())?;
    if done.status.success() { Ok(true) } else { Err(String::from_utf8_lossy(&done.stderr).trim().to_string()) }
}

impl State {
    fn offered(&self, device: &WlDataDevice) -> Option<DragOffer> {
        self.data.as_ref()?.1.as_ref().filter(|d| d.inner() == device)?.data().drag_offer()
    }
    fn files_over(&mut self, device: &WlDataDevice, at: (f64, f64)) {
        let Some(offer) = self.offered(device) else { return };
        let Some(i) = self.docks.of(&offer.surface) else { return offer.accept_mime_type(offer.serial, None) };
        self.dock_moves(i, at);
        let d = &mut self.docks.all[i];
        let takes = d.over_trash(at) && offer.with_mime_types(|kinds| kinds.iter().any(|k| k == LIST));
        if d.takes != Some(takes) {
            (d.takes, d.dirty) = (Some(takes), true);
            offer.accept_mime_type(offer.serial, takes.then(|| LIST.to_string()));
            // Moved by us and not by the other program, which is to know that they are gone
            let (all, best) = if takes { (DndAction::Copy | DndAction::Move, DndAction::Move) } else { (DndAction::empty(), DndAction::empty()) };
            offer.set_actions(all, best);
        }
    }
    /// They are elsewhere, or let go. True if it was over the Trash.
    fn files_gone(&mut self) -> bool {
        let Some(i) = self.docks.all.iter().position(|d| d.takes.is_some()) else { return false };
        let over = self.docks.all[i].takes.take() == Some(true);
        self.dock_leaves(i);
        over
    }
}

impl DataDeviceHandler for State {
    fn enter(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice, x: f64, y: f64, surface: &WlSurface) {
        if let Some(i) = self.docks.of(surface) {
            self.dock_enters(i, (x, y));
        }
        self.files_over(device, (x, y));
    }
    fn motion(&mut self, _: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice, x: f64, y: f64) {
        self.files_over(device, (x, y));
    }
    fn leave(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {
        self.files_gone();
    }
    fn selection(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataDevice) {}
    fn drop_performed(&mut self, connection: &Connection, _: &QueueHandle<Self>, device: &WlDataDevice) {
        let Some(offer) = self.offered(device) else { return };
        if !self.files_gone() {
            return offer.destroy();
        }
        let Ok(pipe) = offer.receive(LIST.into()) else { return offer.destroy() };
        let _ = connection.flush(); // the other program gets its end only now
        let events = self.sender.clone();
        std::thread::spawn(move || {
            let mut list = String::new();
            // A program that never closes its end only keeps this thread
            let read = File::from(OwnedFd::from(pipe)).take(64 << 20).read_to_string(&mut list);
            let done = read.map_err(|e| e.to_string()).and_then(|_| to_trash(&list));
            // "Finished" tells the other program that they were moved, and it may delete what it has: only once that is true
            if done == Ok(true) {
                offer.finish();
            }
            offer.destroy();
            match done {
                Ok(true) => apps::play("drag to trash.aif"),
                Ok(false) => {}
                Err(e) => {
                    let told = Question { cancel: false, ..Question::new("user-trash", "The operation can’t be completed.", e, "OK", Action::Close) };
                    let _ = events.send(Event::Ask(Box::new(told)));
                }
            }
        });
    }
}
impl DataOfferHandler for State {
    fn source_actions(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
    fn selected_action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &mut DragOffer, _: DndAction) {}
}
/// Nothing is dragged out of here this way.
impl DataSourceHandler for State {
    fn accept_mime(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: Option<String>) {}
    fn send_request(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: String, _: WritePipe) {}
    fn cancelled(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_dropped(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn dnd_finished(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource) {}
    fn action(&mut self, _: &Connection, _: &QueueHandle<Self>, _: &WlDataSource, _: DndAction) {}
}
delegate_data_device!(State);

#[cfg(test)]
mod tests {
    #[test]
    fn only_files() {
        assert_eq!(super::files("# from a program\r\nfile:///a%20b\r\nfile:///c\r\n"), ["file:///a%20b", "file:///c"]);
        assert!(super::files("https://example.org/\r\n").is_empty() && super::files("file:///a\nhttps://b/").is_empty() && super::files("").is_empty());
    }
}
