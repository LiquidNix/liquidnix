//! An encrypted disk: UDisks opens it with the password and mounts what is in it. The password can be kept in the keyring, under the name GNOME uses.
use super::{dialog::{Answer, Kind, Message}, show};
use std::{collections::HashMap, error::Error};
use zbus::{blocking::{Connection, Proxy}, zvariant::{ObjectPath, OwnedObjectPath, OwnedValue, Value}};

const UDISKS: &str = "org.freedesktop.UDisks2";
type Options<'a> = HashMap<&'a str, Value<'a>>;

fn open(bus: &Connection, path: &OwnedObjectPath, password: &str) -> zbus::Result<()> {
    let clear: OwnedObjectPath = Proxy::new(bus, UDISKS, path.clone(), "org.freedesktop.UDisks2.Encrypted")?.call("Unlock", &(password, Options::new()))?;
    // Sometimes it says that it is open before what is in it can be used
    for left in (0..30).rev() {
        match Proxy::new(bus, UDISKS, clear.clone(), "org.freedesktop.UDisks2.Filesystem")?.call::<_, _, String>("Mount", &(Options::new(),)) {
            Err(zbus::Error::MethodError(name, ..)) if left > 0 && name.as_str().starts_with("org.freedesktop.DBus.Error.Unknown") => std::thread::sleep(std::time::Duration::from_millis(100)),
            // It is open: what can't be mounted (no file system, or one that Linux doesn't know) isn't the password's fault
            Err(e) if !e.to_string().contains("AlreadyMounted") => {
                eprintln!("liquidnix-ask: {e}");
                break;
            }
            _ => break,
        }
    }
    Ok(())
}

pub fn unlock(device: &str) -> Result<(), Box<dyn Error>> {
    let bus = Connection::system()?;
    let path = OwnedObjectPath::try_from(device.to_string())?;
    let block = Proxy::new(&bus, UDISKS, path.clone(), "org.freedesktop.UDisks2.Block")?;
    let uuid: String = block.get_property("IdUUID").unwrap_or_default();
    let name = [block.get_property::<String>("HintName"), block.get_property::<String>("IdLabel")].into_iter().flatten().find(|n| !n.is_empty()).unwrap_or_default();
    drop(block);
    if let Some(kept) = kept(&uuid).ok().flatten()
        && open(&bus, &path, &kept).is_ok()
    {
        return Ok(());
    }
    show(Kind::Disk { name }, move |answers, to| {
        // It was taken out, or somebody else opened it
        let (there, at, gone) = (bus.clone(), path.clone(), to.clone());
        std::thread::spawn(move || {
            let closed = || -> zbus::Result<bool> {
                let p = Proxy::new(&there, UDISKS, at.clone(), "org.freedesktop.DBus.Properties")?;
                let inside: OwnedValue = p.call("Get", &("org.freedesktop.UDisks2.Encrypted", "CleartextDevice"))?;
                Ok(<&ObjectPath>::try_from(&inside).is_ok_and(|i| i.as_str() == "/"))
            };
            while closed().unwrap_or(false) {
                std::thread::sleep(std::time::Duration::from_millis(500));
            }
            // While our own answer is on its way it says so itself
            std::thread::sleep(std::time::Duration::from_secs(3));
            let _ = gone.send(Message::Done);
        });
        while let Ok(Answer::Yes { text, keep }) = answers.recv() {
            let _ = match open(&bus, &path, &text) {
                Ok(()) => {
                    if keep && let Err(e) = remember(&uuid, &text) {
                        eprintln!("liquidnix-ask: the password isn't kept: {e}");
                    }
                    to.send(Message::Done)
                }
                Err(e) => {
                    eprintln!("liquidnix-ask: {e}");
                    to.send(Message::Wrong(String::new()))
                }
            };
        }
    })
}

// The Secret Service (gnome-keyring, KWallet)

const SECRETS: &str = "org.freedesktop.secrets";
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

fn session() -> zbus::Result<(Connection, OwnedObjectPath)> {
    let bus = Connection::session()?;
    let (_, session): (OwnedValue, OwnedObjectPath) = Proxy::new(&bus, SECRETS, "/org/freedesktop/secrets", "org.freedesktop.Secret.Service")?.call("OpenSession", &("plain", Value::from("")))?;
    Ok((bus, session))
}
fn kept(uuid: &str) -> zbus::Result<Option<String>> {
    if uuid.is_empty() {
        return Ok(None);
    }
    let (bus, session) = session()?;
    let service = Proxy::new(&bus, SECRETS, "/org/freedesktop/secrets", "org.freedesktop.Secret.Service")?;
    let (open, _): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) = service.call("SearchItems", &(HashMap::from([("gvfs-luks-uuid", uuid)]),))?;
    let Some(item) = open.first() else { return Ok(None) }; // a locked keyring isn't opened for this
    let (_, _, secret, _): Secret = Proxy::new(&bus, SECRETS, item.clone(), "org.freedesktop.Secret.Item")?.call("GetSecret", &(session,))?;
    Ok(String::from_utf8(secret).ok())
}
fn remember(uuid: &str, password: &str) -> zbus::Result<()> {
    let (bus, session) = session()?;
    let properties = HashMap::from([
        ("org.freedesktop.Secret.Item.Label", Value::from(format!("Encryption passphrase for {uuid}"))),
        ("org.freedesktop.Secret.Item.Attributes", Value::from(HashMap::from([("gvfs-luks-uuid", uuid), ("xdg:schema", "org.gnome.GVfs.Luks.Password")]))),
    ]);
    let secret = (session, Vec::<u8>::new(), password.as_bytes().to_vec(), "text/plain");
    let collection = ObjectPath::try_from("/org/freedesktop/secrets/aliases/default")?;
    let (_, prompt): (OwnedObjectPath, OwnedObjectPath) = Proxy::new(&bus, SECRETS, collection, "org.freedesktop.Secret.Collection")?.call("CreateItem", &(properties, secret, true))?;
    if prompt.as_str() != "/" {
        return Err(zbus::Error::Failure("the keyring is locked".into()));
    }
    Ok(())
}
