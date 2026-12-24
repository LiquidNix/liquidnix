//! Joining a Wi-Fi network through NetworkManager. The password goes from the window straight to it over the system bus: never through the arguments of a
//! program, which everybody on this computer can read. A new network is only kept once it has worked.
use super::dialog::{Answer, Kind, Message, Rule};
use std::{collections::HashMap, sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}}, time::{Duration, Instant}};
use zbus::{blocking::{Connection, Proxy}, interface, zvariant::{OwnedObjectPath, OwnedValue, Value}};

const NM: &str = "org.freedesktop.NetworkManager";
const AT: &str = "/org/freedesktop/NetworkManager";
type Settings = HashMap<String, HashMap<String, OwnedValue>>;

/// What an access point says about itself, NM80211ApSecurityFlags of both its WPA and its RSN part.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Safety {
    Open,
    /// "Enhanced Open": encrypted without a password
    Owe,
    Wep,
    /// The way it is called, and whether WPA3 is all it takes
    Personal(&'static str, bool),
    Enterprise,
}
pub fn safety(flags: u32, wpa: u32, rsn: u32) -> Safety {
    const PSK: u32 = 0x100;
    const SAE: u32 = 0x400;
    let all = wpa | rsn;
    // The order of windowDidLoad in CWJoinDialog_SL
    if all & (0x200 | 0x2000) != 0 {
        Safety::Enterprise
    } else if rsn & PSK != 0 && rsn & SAE != 0 {
        Safety::Personal("WPA2/WPA3", false)
    } else if rsn & SAE != 0 {
        Safety::Personal("WPA3", true)
    } else if rsn & PSK != 0 {
        Safety::Personal("WPA2", false)
    } else if wpa & PSK != 0 {
        Safety::Personal("WPA", false)
    } else if all & 0x800 != 0 {
        Safety::Owe
    } else if flags & 1 != 0 && all == 0 {
        Safety::Wep
    } else {
        Safety::Open
    }
}

/// NetworkManager asks whoever joins for a password that it lacks or that was wrong. This one never gives any, it only hears of it, and no other
/// program puts its own window over ours: the one that joins is asked first.
struct Agent(Arc<AtomicBool>);
#[interface(name = "org.freedesktop.NetworkManager.SecretAgent")]
impl Agent {
    fn get_secrets(&self, _connection: Settings, _path: OwnedObjectPath, _setting: String, _hints: Vec<String>, _flags: u32) -> zbus::fdo::Result<Settings> {
        self.0.store(true, Relaxed);
        Err(zbus::fdo::Error::Failed("the password was wrong".into()))
    }
    fn cancel_get_secrets(&self, _path: OwnedObjectPath, _setting: String) {}
    fn save_secrets(&self, _connection: Settings, _path: OwnedObjectPath) {}
    fn delete_secrets(&self, _connection: Settings, _path: OwnedObjectPath) {}
}

pub struct Wifi {
    bus: Connection,
    asked: Arc<AtomicBool>,
    ssid: String,
    device: OwnedObjectPath,
    point: OwnedObjectPath,
    pub safety: Safety,
    /// The connection that is kept for it.
    known: Option<OwnedObjectPath>,
}

pub enum Trouble {
    Password,
    /// The Mac's words for it
    Other(&'static str),
}

fn value<'a>(v: impl Into<Value<'a>>) -> OwnedValue {
    v.into().try_to_owned().expect("no file descriptors in it")
}

impl Wifi {
    /// Finds the network by its name, not by that of a connection: that can be anything.
    pub fn find(ssid: &str) -> zbus::Result<Option<Self>> {
        let bus = Connection::system()?;
        let proxy = |path: &OwnedObjectPath, what: &'static str| Proxy::new(&bus, NM, path.clone(), what);
        let root = Proxy::new(&bus, NM, AT, NM)?;
        let mut best: Option<(u8, OwnedObjectPath, OwnedObjectPath, Safety)> = None;
        for device in root.call::<_, _, Vec<OwnedObjectPath>>("GetDevices", &())? {
            if proxy(&device, "org.freedesktop.NetworkManager.Device")?.get_property::<u32>("DeviceType")? != 2 {
                continue;
            }
            for point in proxy(&device, "org.freedesktop.NetworkManager.Device.Wireless")?.call::<_, _, Vec<OwnedObjectPath>>("GetAllAccessPoints", &())? {
                let p = proxy(&point, "org.freedesktop.NetworkManager.AccessPoint")?;
                // One can go away between two questions
                let Ok(name) = p.get_property::<Vec<u8>>("Ssid") else { continue };
                if String::from_utf8_lossy(&name) != ssid {
                    continue;
                }
                let number = |k: &str| p.get_property::<u32>(k).unwrap_or(0);
                let strength = p.get_property::<u8>("Strength").unwrap_or(0);
                if best.as_ref().is_none_or(|b| b.0 < strength) {
                    best = Some((strength, device.clone(), point, safety(number("Flags"), number("WpaFlags"), number("RsnFlags"))));
                }
            }
        }
        let Some((_, device, point, safety)) = best else { return Ok(None) };
        // Only those that this card can use: one can be kept for another card, or for a name that this one no longer has. Of several the one that worked last
        let mut known: Option<(u64, OwnedObjectPath)> = None;
        for path in proxy(&device, "org.freedesktop.NetworkManager.Device")?.get_property::<Vec<OwnedObjectPath>>("AvailableConnections").unwrap_or_default() {
            let Ok(s) = proxy(&path, "org.freedesktop.NetworkManager.Settings.Connection")?.call::<_, _, Settings>("GetSettings", &()) else { continue };
            let name = s.get("802-11-wireless").and_then(|w| w.get("ssid")).and_then(|v| Vec::<u8>::try_from(v.try_clone().ok()?).ok());
            let last = s.get("connection").and_then(|c| c.get("timestamp")).and_then(|v| u64::try_from(v).ok()).unwrap_or(0);
            if name.is_some_and(|n| n == ssid.as_bytes()) && known.as_ref().is_none_or(|k| k.0 < last) {
                known = Some((last, path));
            }
        }
        let asked = Arc::new(AtomicBool::new(false));
        bus.object_server().at(format!("{AT}/SecretAgent"), Agent(asked.clone()))?;
        let agents = Proxy::new(&bus, NM, format!("{AT}/AgentManager"), "org.freedesktop.NetworkManager.AgentManager")?;
        if let Err(e) = agents.call::<_, _, ()>("Register", &("org.liquidnix.ask",)) {
            eprintln!("liquidnix-ask: {e}"); // it still joins, only the reason of a failure is less certain
        }
        drop(agents);
        drop(root);
        Ok(Some(Self { asked, ssid: ssid.into(), device, point, safety, known: known.map(|k| k.1), bus }))
    }
    pub fn known(&self) -> bool {
        self.known.is_some()
    }
    fn proxy(&self, path: &OwnedObjectPath, what: &'static str) -> zbus::Result<Proxy<'_>> {
        Proxy::new(&self.bus, NM, path.clone(), what)
    }

    fn secret(&self, password: &str) -> HashMap<String, OwnedValue> {
        let mut s = HashMap::new();
        let mut set = |k: &str, v: OwnedValue| _ = s.insert(k.to_string(), v);
        match self.safety {
            Safety::Personal(_, only) => {
                set("key-mgmt", value(if only { "sae" } else { "wpa-psk" }));
                set("psk", value(password));
            }
            Safety::Wep => {
                set("key-mgmt", value("none"));
                set("wep-key0", value(password));
                // A key has 5 or 13 letters or twice as many digits; everything else is a passphrase
                let key = matches!(password.len(), 5 | 13) || matches!(password.len(), 10 | 26) && password.bytes().all(|b| b.is_ascii_hexdigit());
                set("wep-key-type", value(if key { 1u32 } else { 2 }));
            }
            Safety::Owe => set("key-mgmt", value("owe")),
            Safety::Open | Safety::Enterprise => {}
        }
        s
    }

    /// Joins and waits for the end of it.
    pub fn join(&self, password: Option<&str>) -> Result<(), Trouble> {
        self.asked.store(false, Relaxed);
        self.try_join(password).unwrap_or_else(|e| {
            eprintln!("liquidnix-ask: {e}");
            Err(Trouble::Other("Connection failed."))
        })
    }
    fn try_join(&self, password: Option<&str>) -> zbus::Result<Result<(), Trouble>> {
        let root = Proxy::new(&self.bus, NM, AT, NM)?;
        let connection = "org.freedesktop.NetworkManager.Settings.Connection";
        let mut settings: Settings = HashMap::new();
        match (&self.known, password) {
            (Some(path), None) => {
                let active: OwnedObjectPath = root.call("ActivateConnection", &(path, &self.device, &self.point))?;
                return self.wait(&active);
            }
            // The password that is kept is old. The new one is tried with a copy, so that a wrong one changes nothing
            (Some(path), Some(_)) => {
                settings = self.proxy(path, connection)?.call("GetSettings", &())?;
                settings.entry("connection".into()).or_default().remove("uuid");
            }
            _ => {
                settings.insert("connection".into(), HashMap::from([("id".to_string(), value(self.ssid.as_str())), ("type".into(), value("802-11-wireless"))]));
                settings.insert("802-11-wireless".into(), HashMap::from([("ssid".to_string(), value(self.ssid.as_bytes().to_vec()))]));
            }
        }
        let secret = self.secret(password.unwrap_or_default());
        if !secret.is_empty() {
            settings.insert("802-11-wireless-security".into(), secret);
        }
        // "volatile": gone as soon as it isn't in use, so also if this program is ended in between
        let options = HashMap::from([("persist", Value::from("volatile"))]);
        let (made, active, _): (OwnedObjectPath, OwnedObjectPath, HashMap<String, OwnedValue>) =
            root.call("AddAndActivateConnection2", &(settings, &self.device, &self.point, options))?;
        let end = self.wait(&active)?;
        let one = self.proxy(&made, connection)?;
        let keep = |one: &Proxy<'_>, settings: Settings| one.call::<_, _, HashMap<String, OwnedValue>>("Update2", &(settings, 1u32, HashMap::<String, OwnedValue>::new())); // 1: on the disk
        match (&end, &self.known) {
            (Ok(()), None) => _ = keep(&one, Settings::new())?,
            (Ok(()), Some(path)) => {
                let known = self.proxy(path, connection)?;
                let mut settings: Settings = known.call("GetSettings", &())?;
                settings.insert("802-11-wireless-security".into(), self.secret(password.unwrap_or_default()));
                keep(&known, settings)?; // the copy goes when it isn't in use any more
            }
            (Err(_), _) => _ = one.call::<_, _, ()>("Delete", &()), // it may be gone already
        }
        Ok(end)
    }

    fn wait(&self, active: &OwnedObjectPath) -> zbus::Result<Result<(), Trouble>> {
        let (connection, device) = (self.proxy(active, "org.freedesktop.NetworkManager.Connection.Active")?, self.proxy(&self.device, "org.freedesktop.NetworkManager.Device")?);
        let (start, mut reason) = (Instant::now(), 0u32);
        // Fresh answers: the properties are asked for, not kept
        let ask = |p: &Proxy<'_>, name: &str| -> Option<OwnedValue> {
            let all = Proxy::new(&self.bus, NM, p.path().to_owned(), "org.freedesktop.DBus.Properties").ok()?;
            all.call::<_, _, OwnedValue>("Get", &(p.interface().as_str(), name)).ok()
        };
        loop {
            let state = ask(&connection, "State").and_then(|v| u32::try_from(v).ok());
            if state == Some(2) {
                return Ok(Ok(()));
            }
            if let Some((now, why)) = ask(&device, "StateReason").and_then(|v| <(u32, u32)>::try_from(v).ok())
                && matches!(now, 30 | 120)
                && why > 1
            {
                reason = why;
            }
            // 60: it waits for a password, which nobody will give
            let end = matches!(state, None | Some(3 | 4)) || self.asked.load(Relaxed) && start.elapsed() > Duration::from_secs(1);
            if end || start.elapsed() > Duration::from_secs(60) {
                let _: zbus::Result<()> = Proxy::new(&self.bus, NM, AT, NM)?.call("DeactivateConnection", &(active,));
                let secured = matches!(self.safety, Safety::Personal(..) | Safety::Wep);
                return Ok(Err(match reason {
                    _ if self.asked.load(Relaxed) => Trouble::Password,
                    7 if secured => Trouble::Password,
                    8 | 10 => Trouble::Other("Authentication failed."),
                    11 | 17 => Trouble::Other("Connection timeout."),
                    _ if !end => Trouble::Other("Connection timeout."),
                    _ => Trouble::Other("Connection failed."),
                }));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    pub fn question(&self) -> Option<Kind> {
        let (what, rule) = match self.safety {
            Safety::Personal(name, _) => (name, Rule::Personal),
            Safety::Wep => ("WEP", Rule::Any),
            _ => return None,
        };
        Some(Kind::Wifi { title: format!("The Wi-Fi network “{}” requires a {what} password.", self.ssid), rule })
    }
}

pub fn failed(ssid: &str) -> Kind {
    Kind::Failed { picture: "wifi", title: format!("The Wi-Fi network “{ssid}” could not be joined."), text: "Try moving closer to the wireless router.".into() }
}

/// Answers from the window, until it worked or was cancelled.
pub fn ask(wifi: &Wifi, answers: std::sync::mpsc::Receiver<Answer>, to: calloop::channel::Sender<Message>) {
    while let Ok(Answer::Yes { text, .. }) = answers.recv() {
        let _ = match wifi.join(Some(&text)) {
            Ok(()) => to.send(Message::Done),
            Err(Trouble::Password) => to.send(Message::Wrong("Invalid password.".into())),
            Err(Trouble::Other(t)) => to.send(Message::Wrong(t.into())),
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_network_is() {
        assert_eq!(safety(0, 0, 0), Safety::Open);
        assert_eq!(safety(1, 0, 0), Safety::Wep);
        assert_eq!(safety(1, 0, 0x188), Safety::Personal("WPA2", false));
        assert_eq!(safety(1, 0x144, 0), Safety::Personal("WPA", false));
        assert_eq!(safety(1, 0x144, 0x188), Safety::Personal("WPA2", false));
        assert_eq!(safety(1, 0, 0x588), Safety::Personal("WPA2/WPA3", false));
        assert_eq!(safety(1, 0, 0x488), Safety::Personal("WPA3", true));
        assert_eq!(safety(1, 0, 0x288), Safety::Enterprise);
        assert_eq!(safety(0, 0, 0x888), Safety::Owe);
    }
}
