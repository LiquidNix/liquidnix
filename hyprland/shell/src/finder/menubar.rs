//! Our Finder's menus for the menu bar, in the way that Qt and KDE programs have it: com.canonical.dbusmenu on the session bus, and the window tells the compositor
//! where (window.rs). Texts, order and keys are the Finder's.
use super::view::{Command, Item};
use std::{collections::HashMap, sync::{Arc, LazyLock, Mutex}};
use zbus::{blocking::{Connection, connection}, interface, zvariant::{StructureBuilder, Value}};

const FACE: &str = "com.canonical.dbusmenu";
/// One connection for all windows.
static BUS: LazyLock<Option<Connection>> = LazyLock::new(|| connection::Builder::session().and_then(|b| b.build()).inspect_err(|e| eprintln!("liquidnix-finder: no menus in the bar: {e}")).ok());

pub fn bus() -> Option<&'static Connection> {
    BUS.as_ref()
}

#[derive(Default)]
struct Tree {
    items: Vec<Option<Item>>,
    /// The number of a row is its place in here, for as long as the window lives: a click on what has changed since can't mean something else.
    names: Vec<String>,
    revision: u32,
}
type Props = HashMap<String, Value<'static>>;
type Node = (i32, Props, Vec<Value<'static>>);

impl Tree {
    fn number(&mut self, name: &str) -> i32 {
        let i = self.names.iter().position(|n| n == name).unwrap_or_else(|| {
            self.names.push(name.into());
            self.names.len() - 1
        });
        i as i32 + 1
    }
    fn nodes(&mut self, items: &[Option<Item>], within: &str, depth: i32) -> Vec<Node> {
        items.iter().enumerate().map(|(i, item)| {
            let mut props = Props::new();
            let Some(item) = item else {
                props.insert("type".into(), "separator".into());
                return (self.number(&format!("{within}/{i}-")), props, vec![]);
            };
            let name = format!("{within}/{}", item.label);
            let id = self.number(&name);
            props.insert("label".into(), item.label.replace('_', "__").into());
            if item.command.is_none() && item.sub.is_empty() {
                props.insert("enabled".into(), false.into());
            }
            if item.on {
                props.insert("toggle-type".into(), "checkmark".into());
                props.insert("toggle-state".into(), 1i32.into());
            }
            if !item.key.is_empty() {
                props.insert("shortcut".into(), vec![item.key.split('+').map(String::from).collect::<Vec<_>>()].into());
            }
            let mut children = vec![];
            if !item.sub.is_empty() {
                props.insert("children-display".into(), "submenu".into());
                if depth != 0 {
                    children = self.nodes(&item.sub, &name, depth - 1).into_iter().filter_map(packed).collect();
                }
            }
            (id, props, children)
        }).collect()
    }
    fn find<'a>(names: &[String], id: i32, items: &'a [Option<Item>], within: &str) -> Option<&'a Item> {
        let want = names.get(usize::try_from(id).ok()?.checked_sub(1)?)?;
        items.iter().flatten().find_map(|i| {
            let name = format!("{within}/{}", i.label);
            if name == *want { Some(i) } else { Self::find(names, id, &i.sub, &name) }
        })
    }
}
fn packed((id, props, children): Node) -> Option<Value<'static>> {
    Some(StructureBuilder::new().add_field(id).add_field(props).add_field(children).build().ok()?.into())
}

struct Server {
    tree: Arc<Mutex<Tree>>,
    chosen: Box<dyn Fn(Command) + Send + Sync>,
}

#[interface(name = "com.canonical.dbusmenu")]
impl Server {
    fn get_layout(&self, parent: i32, depth: i32, _names: Vec<String>) -> (u32, Node) {
        let mut t = self.tree.lock().unwrap();
        let items = t.items.clone();
        let mut props = Props::from([("children-display".into(), "submenu".into())]);
        let (from, within) = match Tree::find(&t.names, parent, &items, "") {
            Some(i) => {
                props.insert("label".into(), i.label.clone().into());
                (i.sub.clone(), t.names[parent as usize - 1].clone())
            }
            None => (items, String::new()),
        };
        let children = if depth == 0 { vec![] } else { t.nodes(&from, &within, depth - 1).into_iter().filter_map(packed).collect() };
        (t.revision, (parent, props, children))
    }
    fn get_group_properties(&self, ids: Vec<i32>, _names: Vec<String>) -> Vec<(i32, Props)> {
        fn all(t: &mut Tree, items: &[Option<Item>], within: &str, into: &mut Vec<(i32, Props)>) {
            into.extend(t.nodes(items, within, 0).into_iter().map(|n| (n.0, n.1)));
            for i in items.iter().flatten().filter(|i| !i.sub.is_empty()) {
                all(t, &i.sub, &format!("{within}/{}", i.label), into);
            }
        }
        let mut t = self.tree.lock().unwrap();
        let (items, mut out) = (t.items.clone(), vec![]);
        all(&mut t, &items, "", &mut out);
        out.retain(|n| ids.is_empty() || ids.contains(&n.0));
        out
    }
    fn event(&self, id: i32, kind: &str, _data: Value<'_>, _time: u32) {
        if kind != "clicked" {
            return;
        }
        let command = {
            let t = self.tree.lock().unwrap();
            Tree::find(&t.names, id, &t.items, "").and_then(|i| i.command.clone())
        };
        command.into_iter().for_each(&self.chosen);
    }
    fn event_group(&self, events: Vec<(i32, String, Value<'_>, u32)>) -> Vec<i32> {
        events.into_iter().for_each(|(id, kind, data, time)| self.event(id, &kind, data, time));
        vec![]
    }
    fn about_to_show(&self, _id: i32) -> bool {
        false
    }
    fn about_to_show_group(&self, _ids: Vec<i32>) -> (Vec<i32>, Vec<i32>) {
        (vec![], vec![])
    }
    #[zbus(property)]
    fn version(&self) -> u32 {
        3
    }
    #[zbus(property)]
    fn status(&self) -> &str {
        "normal"
    }
    #[zbus(property)]
    fn text_direction(&self) -> &str {
        "ltr"
    }
}

/// The menus of one window.
pub struct Menus {
    path: String,
    tree: Arc<Mutex<Tree>>,
}

impl Menus {
    pub fn new(number: usize, chosen: impl Fn(Command) + Send + Sync + 'static) -> Option<Self> {
        let (path, tree) = (format!("/MenuBar/{number}"), Arc::<Mutex<Tree>>::default());
        BUS.as_ref()?.object_server().at(path.as_str(), Server { tree: tree.clone(), chosen: Box::new(chosen) }).ok()?;
        Some(Self { path, tree })
    }
    /// The bus name and the path, for the compositor.
    pub fn place(&self) -> Option<(String, String)> {
        Some((BUS.as_ref()?.inner().unique_name()?.to_string(), self.path.clone()))
    }
    pub fn show(&self, items: Vec<Option<Item>>) {
        let revision = {
            let mut t = self.tree.lock().unwrap();
            if t.items == items {
                return;
            }
            (t.items, t.revision) = (items, t.revision + 1);
            t.revision
        };
        if let Some(b) = &*BUS {
            let _ = b.emit_signal(None::<&str>, self.path.as_str(), FACE, "LayoutUpdated", &(revision, 0i32));
        }
    }
}
impl Drop for Menus {
    fn drop(&mut self) {
        if let Some(b) = &*BUS {
            let _ = b.object_server().remove::<Server, _>(self.path.as_str());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn numbers_stay_with_their_rows() {
        let row = |l: &str, c: Command| Some(Item { label: l.into(), command: Some(c), ..Item::default() });
        let menu = |sub: Vec<Option<Item>>| vec![Some(Item { label: "File".into(), sub, ..Item::default() })];
        let mut t = Tree { items: menu(vec![row("Open", Command::Open), None, row("Copy", Command::Copy)]), ..Tree::default() };
        let items = t.items.clone();
        t.nodes(&items, "", -1);
        let copy = t.names.iter().position(|n| n == "/File/Copy").unwrap() as i32 + 1;
        t.items = menu(vec![row("New", Command::NewWindow), row("Copy", Command::Copy)]);
        assert_eq!(Tree::find(&t.names, copy, &t.items, "").unwrap().command, Some(Command::Copy));
        t.items = menu(vec![row("New", Command::NewWindow)]);
        assert!(Tree::find(&t.names, copy, &t.items, "").is_none() && Tree::find(&t.names, 0, &t.items, "").is_none() && Tree::find(&t.names, 99, &t.items, "").is_none());
    }
}
