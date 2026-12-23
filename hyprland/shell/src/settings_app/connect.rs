//! Sound, Wi-Fi, Bluetooth and the network, as their programs have them: `pactl`, `nmcli` and BlueZ. Passwords are never here: networks and devices that
//! need one are for liquidnix-ask.
use crate::apps;
use std::{collections::HashMap, process::{Command, Stdio}};
use zbus::{blocking::{Connection, Proxy}, zvariant::{OwnedObjectPath, OwnedValue}};

/// An output or an input.
#[derive(Clone, Debug, PartialEq)]
pub struct Port {
    pub id: String,
    pub title: String,
    /// "Bluetooth", "USB": what the Mac's second column says.
    pub kind: &'static str,
    pub chosen: bool,
    /// From 0 to 1.
    pub level: f64,
    pub muted: bool,
    /// From -1, only on the left, to 1. None: there is one channel, or more than two.
    pub balance: Option<f64>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sound {
    pub outputs: Vec<Port>,
    pub inputs: Vec<Port>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    pub ssid: String,
    pub used: bool,
    /// In percent, of its nearest access point.
    pub signal: u32,
    pub secure: bool,
    /// The connection that is kept for it, and whether it is joined by itself.
    pub known: Option<(String, bool)>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Wifi {
    pub on: bool,
    pub near: Vec<Network>,
    /// Those that are kept but not in reach.
    pub away: Vec<Network>,
}
#[derive(Clone, Debug, PartialEq)]
pub struct Gadget {
    pub path: String,
    pub address: String,
    pub name: String,
    /// BlueZ's icon for its kind, such as "input-mouse".
    pub icon: String,
    pub paired: bool,
    pub connected: bool,
    pub battery: Option<u8>,
}
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bluetooth {
    pub on: bool,
    /// What others see it as.
    pub name: String,
    pub gadgets: Vec<Gadget>,
}
/// A network card with what it has now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Link {
    pub device: String,
    /// "ethernet", "wifi", "wireguard", "vpn"
    pub kind: String,
    pub connected: bool,
    /// The connection's name and id.
    pub name: String,
    pub id: String,
    pub hardware: String,
    pub mtu: String,
    pub addresses: Vec<String>,
    pub router: String,
    pub dns: Vec<String>,
    pub addresses6: Vec<String>,
    pub router6: String,
    /// "auto", "manual", "disabled"
    pub method: String,
}

/// What a program says, if it went well.
fn said(program: &str, args: &[&str]) -> Option<String> {
    let out = Command::new(program).args(args).env("LC_ALL", "C.UTF-8").stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    out.status.success().then(|| String::from_utf8_lossy(&out.stdout).to_string())
}
/// Does something with a program, or gives what it complains about.
pub fn run(program: &str, args: &[&str]) -> Result<(), String> {
    let out = Command::new(program).args(args).stdin(Stdio::null()).output().map_err(|e| format!("{program}: {e}"))?;
    if out.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&out.stderr).trim().to_string();
    Err(if text.is_empty() { format!("{program} could not do this.") } else { text.trim_start_matches("Error: ").into() })
}

// ---- sound ----

pub fn sound() -> Option<Sound> {
    let list = |what: &str, default: &str| -> Option<Vec<Port>> {
        let chosen = said("pactl", &[default]).unwrap_or_default();
        Some(ports(&said("pactl", &["-f", "json", "list", what])?, chosen.trim()))
    };
    Some(Sound { outputs: list("sinks", "get-default-sink")?, inputs: list("sources", "get-default-source").unwrap_or_default() })
}
fn ports(json: &str, chosen: &str) -> Vec<Port> {
    let all: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    all.as_array().into_iter().flatten().filter_map(|d| {
        let more = &d["properties"];
        // What an output plays can be recorded, too, but nobody speaks into that
        if more["device.class"] == "monitor" {
            return None;
        }
        let id = d["name"].as_str()?.to_string();
        let port = d["active_port"].as_str().and_then(|a| d["ports"].as_array()?.iter().find(|p| p["name"] == a)?["type"].as_str()).unwrap_or_default();
        let kind = match (more["device.bus"].as_str().unwrap_or_default(), port) {
            ("bluetooth", _) => "Bluetooth",
            ("usb", _) => "USB",
            (_, "HDMI") => "HDMI",
            (_, "Headphones" | "Headset") => "Headphone port",
            ("pci", _) => "Built-in",
            _ if id.starts_with("bluez") => "Bluetooth",
            _ => "Virtual",
        };
        let volumes: Vec<f64> = d["volume"].as_object().into_iter().flat_map(|v| v.values()).filter_map(|v| Some(v["value"].as_f64()? / 65536.)).collect();
        let title = more["device.description"].as_str().filter(|_| kind != "Built-in" && kind != "HDMI").or(d["description"].as_str()).unwrap_or(&id).to_string();
        Some(Port { chosen: id == chosen, title, kind, level: volumes.iter().copied().fold(0., f64::max), muted: d["mute"] == true, balance: (volumes.len() == 2).then(|| d["balance"].as_f64().unwrap_or(0.)), id })
    }).collect()
}
/// One percentage for each channel, or one for all of them.
pub fn volumes(level: f64, balance: Option<f64>) -> Vec<String> {
    let percent = |v: f64| format!("{}%", (v * 100.).round());
    match balance {
        Some(b) if b != 0. => vec![percent(level * (1. - b).min(1.)), percent(level * (1. + b).min(1.))],
        _ => vec![percent(level)],
    }
}

// ---- Wi-Fi ----

/// None: there is no such card, or NetworkManager isn't used.
pub fn wifi() -> Option<Wifi> {
    said("nmcli", &["-t", "-f", "TYPE", "device"])?.lines().find(|l| *l == "wifi")?;
    let on = said("nmcli", &["radio", "wifi"])?.trim() == "enabled";
    let kept = kept();
    let list = if on { said("nmcli", &["-t", "-f", "IN-USE,SSID,SIGNAL,SECURITY", "device", "wifi", "list", "--rescan", "no"]).unwrap_or_default() } else { String::new() };
    let near = near(&list, &kept);
    let away = kept.iter().filter(|(ssid, _)| !near.iter().any(|n| n.ssid == **ssid)).map(|(ssid, k)| Network { ssid: ssid.clone(), used: false, signal: 0, secure: false, known: Some(k.clone()) });
    let mut away: Vec<_> = away.collect();
    away.sort_by_key(|n| n.ssid.to_lowercase());
    Some(Wifi { on, near, away })
}
/// By their network's name: the id of the connection, and whether it joins by itself.
fn kept() -> HashMap<String, (String, bool)> {
    let all = said("nmcli", &["-t", "-f", "UUID,TYPE,AUTOCONNECT", "connection", "show"]).unwrap_or_default();
    all.lines().filter_map(|l| {
        let f = fields(l);
        let [id, kind, by_itself] = f.as_slice() else { return None };
        if kind != "802-11-wireless" {
            return None;
        }
        let ssid = said("nmcli", &["-g", "802-11-wireless.ssid", "connection", "show", id])?;
        Some((fields(ssid.trim_end_matches('\n')).join(":"), (id.clone(), by_itself == "yes")))
    }).collect()
}
/// The one in use first, the others by name.
fn near(list: &str, kept: &HashMap<String, (String, bool)>) -> Vec<Network> {
    let mut all: Vec<Network> = vec![];
    for line in list.lines() {
        let f = fields(line);
        let (Some(used), Some(ssid)) = (f.first(), f.get(1).filter(|s| !s.is_empty())) else { continue };
        let (used, signal) = (used == "*", f.get(2).and_then(|s| s.parse().ok()).unwrap_or(0));
        match all.iter_mut().find(|n| n.ssid == *ssid) {
            Some(n) => (n.used, n.signal) = (n.used | used, n.signal.max(signal)),
            None => all.push(Network { ssid: ssid.clone(), used, signal, secure: f.get(3).is_some_and(|s| !s.is_empty() && s != "--"), known: kept.get(ssid).cloned() }),
        }
    }
    all.sort_by_key(|n| (!n.used, n.ssid.to_lowercase()));
    all
}
/// `nmcli -t` puts a backslash before a colon and a backslash.
fn fields(line: &str) -> Vec<String> {
    let (mut all, mut chars) = (vec![String::new()], line.chars());
    while let Some(c) = chars.next() {
        match c {
            ':' => all.push(String::new()),
            '\\' => all.last_mut().unwrap().extend(chars.next()),
            c => all.last_mut().unwrap().push(c),
        }
    }
    all
}

// ---- cards ----

pub fn links() -> Option<Vec<Link>> {
    let mut all = cards(&said("nmcli", &["-t", "-f", "GENERAL,IP4,IP6", "device", "show"])?);
    for l in all.iter_mut().filter(|l| !l.id.is_empty()) {
        l.method = said("nmcli", &["-g", "ipv4.method", "connection", "show", &l.id]).unwrap_or_default().trim().into();
    }
    Some(all)
}
fn cards(text: &str) -> Vec<Link> {
    let mut all: Vec<Link> = vec![];
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else { continue };
        let value = fields(value).join(":");
        if key == "GENERAL.DEVICE" {
            all.push(Link { device: value, ..Default::default() });
            continue;
        }
        let Some(l) = all.last_mut() else { continue };
        match key.split('[').next().unwrap_or(key) {
            "GENERAL.TYPE" => l.kind = value,
            "GENERAL.STATE" => l.connected = value.starts_with("100"),
            "GENERAL.CONNECTION" => l.name = value,
            "GENERAL.CON-UUID" => l.id = value,
            "GENERAL.HWADDR" => l.hardware = value,
            "GENERAL.MTU" => l.mtu = value,
            "IP4.ADDRESS" => l.addresses.push(value),
            "IP4.GATEWAY" => l.router = value,
            "IP4.DNS" => l.dns.push(value),
            "IP6.ADDRESS" => l.addresses6.push(value),
            "IP6.GATEWAY" => l.router6 = value,
            _ => {}
        }
    }
    // What programs make for themselves isn't a service that somebody would set up
    all.retain(|l| matches!(l.kind.as_str(), "wifi" | "ethernet" | "wireguard" | "vpn" | "gsm" | "bt"));
    all.sort_by_key(|l| !l.connected);
    all
}
/// "255.255.255.0" for 24.
pub fn mask(bits: u32) -> String {
    let all = u32::MAX.checked_shl(32 - bits.min(32)).unwrap_or(0);
    all.to_be_bytes().map(|b| b.to_string()).join(".")
}

/// One of the things that can be set for a card.
#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Method(&'static str),
    Ip(String),
    Mask(String),
    Router(String),
    Dns(String),
}
/// What nmcli has to change for it, or what is wrong with it.
fn changes(l: &Link, field: Field) -> Result<Vec<String>, String> {
    use std::net::{IpAddr, Ipv4Addr};
    let four = |t: &str, what: &str| t.trim().parse::<Ipv4Addr>().map_err(|_| format!("“{}” is not a valid {what}.", t.trim()));
    let (ip, bits) = l.addresses.first().and_then(|a| a.split_once('/')).unwrap_or(("", "24"));
    let pairs: Vec<(&str, String)> = match field {
        // By hand it starts with what is there now: a card without an address would be refused
        Field::Method("manual") if ip.is_empty() => return Err("Connect to the network first. Its address is then where you start.".into()),
        Field::Method("manual") => vec![("ipv4.addresses", format!("{ip}/{bits}")), ("ipv4.gateway", l.router.clone()), ("ipv4.dns", l.dns.join(" ")), ("ipv4.method", "manual".into())],
        Field::Method(m) => vec![("ipv4.method", m.into()), ("ipv4.addresses", String::new()), ("ipv4.gateway", String::new()), ("ipv4.dns", String::new())],
        Field::Ip(t) => vec![("ipv4.addresses", format!("{}/{bits}", four(&t, "IP address")?))],
        Field::Mask(t) => {
            let m = u32::from(four(&t, "subnet mask")?);
            if m == 0 || m.count_ones() != m.leading_ones() {
                return Err(format!("“{}” is not a valid subnet mask.", t.trim()));
            }
            vec![("ipv4.addresses", format!("{ip}/{}", m.leading_ones()))]
        }
        Field::Router(t) if t.trim().is_empty() => vec![("ipv4.gateway", String::new())],
        Field::Router(t) => vec![("ipv4.gateway", four(&t, "router address")?.to_string())],
        Field::Dns(t) => {
            let all: Vec<IpAddr> = t.split([',', ' ']).filter(|w| !w.is_empty()).map(|w| w.parse().map_err(|_| format!("“{w}” is not a valid address of a server."))).collect::<Result<_, _>>()?;
            let list = |six: bool| all.iter().filter(|a| a.is_ipv6() == six).map(IpAddr::to_string).collect::<Vec<_>>().join(" ");
            let own = if all.is_empty() { "no" } else { "yes" };
            vec![("ipv4.dns", list(false)), ("ipv4.ignore-auto-dns", own.into()), ("ipv6.dns", list(true)), ("ipv6.ignore-auto-dns", own.into())]
        }
    };
    Ok(pairs.into_iter().flat_map(|(k, v)| [k.to_string(), v]).collect())
}
/// Keeps it for the connection, and uses it at once if that is open.
pub fn configure(l: &Link, field: Field) -> Result<(), String> {
    let all = changes(l, field)?;
    run("nmcli", &["connection", "modify", "uuid", &l.id].into_iter().chain(all.iter().map(String::as_str)).collect::<Vec<_>>())?;
    if l.connected { run("nmcli", &["device", "reapply", &l.device]) } else { Ok(()) }
}

// ---- Bluetooth ----

const BLUEZ: &str = "org.bluez";
type Objects = HashMap<OwnedObjectPath, HashMap<String, HashMap<String, OwnedValue>>>;

pub fn bluetooth() -> Option<Bluetooth> {
    let bus = Connection::system().ok()?;
    let all: Objects = Proxy::new(&bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager").ok()?.call("GetManagedObjects", &()).ok()?;
    let word = |d: &HashMap<String, OwnedValue>, k: &str| d.get(k).and_then(|v| v.downcast_ref::<String>().ok()).unwrap_or_default();
    let yes = |d: &HashMap<String, OwnedValue>, k: &str| d.get(k).is_some_and(|v| v.downcast_ref::<bool>().unwrap_or(false));
    let own = all.values().find_map(|i| i.get("org.bluez.Adapter1"))?;
    let mut gadgets: Vec<Gadget> = all.iter().filter_map(|(path, i)| {
        let d = i.get("org.bluez.Device1")?;
        let g = Gadget {
            path: path.to_string(), address: word(d, "Address"), name: word(d, "Alias"), icon: word(d, "Icon"), paired: yes(d, "Paired"), connected: yes(d, "Connected"),
            battery: i.get("org.bluez.Battery1").and_then(|b| b.get("Percentage")?.downcast_ref::<u8>().ok()),
        };
        // One without a name is called by its address
        (g.paired || g.name.replace('-', ":") != g.address).then_some(g)
    }).collect();
    gadgets.sort_by_key(|g| (!g.connected, g.name.to_lowercase(), g.address.clone()));
    Some(Bluetooth { on: yes(own, "Powered"), name: word(own, "Alias"), gadgets })
}
fn adapter(bus: &Connection) -> Result<Proxy<'static>, String> {
    let all: Objects = Proxy::new(bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager").and_then(|p| p.call("GetManagedObjects", &())).map_err(|e| e.to_string())?;
    let path = all.into_iter().find(|(_, i)| i.contains_key("org.bluez.Adapter1")).ok_or("There is no Bluetooth here.")?.0;
    Proxy::new(bus, BLUEZ, path, "org.bluez.Adapter1").map_err(|e| e.to_string())
}
pub fn bluetooth_on(on: bool) -> Result<(), String> {
    adapter(&Connection::system().map_err(|e| e.to_string())?)?.set_property("Powered", on).map_err(|e| e.to_string())
}
pub fn disconnect(path: &str) -> Result<(), String> {
    let bus = Connection::system().map_err(|e| e.to_string())?;
    Proxy::new(&bus, BLUEZ, path, "org.bluez.Device1").and_then(|p| p.call::<_, _, ()>("Disconnect", &())).map_err(|e| e.to_string())
}
pub fn forget(path: &str) -> Result<(), String> {
    let bus = Connection::system().map_err(|e| e.to_string())?;
    let path = zbus::zvariant::ObjectPath::try_from(path).map_err(|e| e.to_string())?;
    adapter(&bus)?.call::<_, _, ()>("RemoveDevice", &(path,)).map_err(|e| e.to_string())
}

/// As long as this lives the computer looks for devices and can be found by them, as the Mac does while its page is open. BlueZ stops looking by itself when
/// the program is gone, and it can't be found any more after its own three minutes.
pub struct Looking {
    bus: Connection,
    /// It could already be found.
    before: bool,
}
impl Looking {
    pub fn new() -> Option<Self> {
        let bus = Connection::system().ok()?;
        let a = adapter(&bus).ok()?;
        if !a.get_property::<bool>("Powered").ok()? {
            return None;
        }
        let before = a.get_property("Discoverable").unwrap_or(false);
        let _ = a.call::<_, _, ()>("StartDiscovery", &());
        let _ = a.set_property("Discoverable", true);
        Some(Self { bus, before })
    }
}
impl Drop for Looking {
    fn drop(&mut self) {
        if let Ok(a) = adapter(&self.bus) {
            let _ = a.call::<_, _, ()>("StopDiscovery", &());
            if !self.before {
                let _ = a.set_property("Discoverable", false);
            }
        }
    }
}

/// liquidnix-ask, which has the windows for passwords and codes.
pub fn ask(what: &str, whom: &str) {
    let own = Some(crate::apps::program().with_file_name("liquidnix-ask")).filter(|p| p.is_file()).unwrap_or("liquidnix-ask".into());
    apps::spawn(&format!("{} {what} {}", apps::shell_quote(&own.to_string_lossy()), apps::shell_quote(whom)));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn networks_with_colons() {
        let kept = HashMap::from([("a:b".to_string(), ("1".to_string(), true))]);
        let all = near("*:a\\:b:40:WPA2\n:Cafe:80:\n:Cafe:90:\n::10:WPA2\n:Zoo:20:WPA3", &kept);
        assert_eq!(all.iter().map(|n| (n.ssid.as_str(), n.used, n.signal, n.secure)).collect::<Vec<_>>(), [("a:b", true, 40, true), ("Cafe", false, 90, false), ("Zoo", false, 20, true)]);
        assert_eq!(all[0].known, Some(("1".into(), true)));
    }
    #[test]
    fn a_card() {
        let all = cards("GENERAL.DEVICE:lo\nGENERAL.TYPE:loopback\n\nGENERAL.DEVICE:eth0\nGENERAL.TYPE:ethernet\nGENERAL.STATE:100 (connected)\nGENERAL.HWADDR:00\\:11\nIP4.ADDRESS[1]:10.0.0.2/24\nIP4.DNS[1]:1.1.1.1\nIP4.DNS[2]:9.9.9.9");
        assert_eq!(all.len(), 1);
        assert_eq!((all[0].hardware.as_str(), all[0].connected, all[0].dns.len()), ("00:11", true, 2));
        assert_eq!((mask(24), mask(0), mask(32)), ("255.255.255.0".into(), "0.0.0.0".into(), "255.255.255.255".into()));
    }
    #[test]
    fn addresses() {
        let l = Link { addresses: vec!["10.0.0.2/24".into()], router: "10.0.0.1".into(), dns: vec!["1.1.1.1".into()], ..Default::default() };
        assert_eq!(changes(&l, Field::Mask("255.255.0.0".into())).unwrap(), ["ipv4.addresses", "10.0.0.2/16"]);
        assert!(changes(&l, Field::Mask("255.0.255.0".into())).is_err() && changes(&l, Field::Ip("10.0.0".into())).is_err() && changes(&l, Field::Dns("1.1.1.1, x".into())).is_err());
        assert_eq!(changes(&l, Field::Dns("9.9.9.9, 2620:fe::fe".into())).unwrap()[..6], ["ipv4.dns", "9.9.9.9", "ipv4.ignore-auto-dns", "yes", "ipv6.dns", "2620:fe::fe"]);
        assert_eq!(changes(&l, Field::Method("manual")).unwrap()[1], "10.0.0.2/24");
        assert!(changes(&Link::default(), Field::Method("manual")).is_err());
    }
    #[test]
    fn both_sides() {
        assert_eq!(volumes(0.5, Some(0.)), ["50%"]);
        assert_eq!(volumes(0.5, Some(-0.5)), ["50%", "25%"]);
        assert_eq!(volumes(0.8, Some(1.)), ["0%", "80%"]);
        assert_eq!(volumes(0.8, None), ["80%"]);
    }
}
