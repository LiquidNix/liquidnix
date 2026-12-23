//! Pairing through BlueZ. The agent that answers its questions is on the same connection as the call to pair, so BlueZ asks this window and nobody else.
use super::{dialog::{Answer, Kind, Message}, show};
use calloop::channel::Sender;
use std::{error::Error, sync::{Arc, Condvar, Mutex, mpsc}, time::Duration};
use zbus::{DBusError, blocking::{Connection, Proxy, connection}, interface, zvariant::OwnedObjectPath};

const BLUEZ: &str = "org.bluez";
const AGENT: &str = "/org/liquidnix/ask/agent";

#[derive(Debug, DBusError)]
#[zbus(prefix = "org.bluez.Error")]
enum Refused {
    #[zbus(error)]
    ZBus(zbus::Error),
    Rejected(String),
    Canceled(String),
}

/// What BlueZ wants to know, and the way back.
enum Ask {
    /// With an answer that is waited for
    Question(Kind, mpsc::Sender<Option<String>>),
    /// Only shown
    Tell(Kind),
    Over,
}

struct Agent {
    name: String,
    to: mpsc::Sender<Ask>,
}
impl Agent {
    fn ask(&self, kind: Kind) -> Result<String, Refused> {
        let (back, answer) = mpsc::channel();
        let _ = self.to.send(Ask::Question(kind, back));
        answer.recv().ok().flatten().ok_or_else(|| Refused::Rejected("not wanted".into()))
    }
}
#[interface(name = "org.bluez.Agent1")]
impl Agent {
    fn release(&self) {}
    fn cancel(&self) {
        let _ = self.to.send(Ask::Over);
    }
    fn request_confirmation(&self, _device: OwnedObjectPath, passkey: u32) -> Result<(), Refused> {
        self.ask(Kind::Compare { device: self.name.clone(), code: Some(format!("{passkey:06}")) }).map(|_| ())
    }
    fn request_authorization(&self, _device: OwnedObjectPath) -> Result<(), Refused> {
        self.ask(Kind::Compare { device: self.name.clone(), code: None }).map(|_| ())
    }
    fn authorize_service(&self, _device: OwnedObjectPath, _uuid: String) -> Result<(), Refused> {
        Ok(()) // of the device that is being paired; no other one comes here
    }
    fn request_pin_code(&self, _device: OwnedObjectPath) -> Result<String, Refused> {
        self.ask(Kind::Enter { device: self.name.clone() })
    }
    fn request_passkey(&self, _device: OwnedObjectPath) -> Result<u32, Refused> {
        self.ask(Kind::Enter { device: self.name.clone() })?.trim().parse().map_err(|_| Refused::Rejected("not a number".into()))
    }
    fn display_pin_code(&self, _device: OwnedObjectPath, code: String) {
        let _ = self.to.send(Ask::Tell(Kind::Type { device: self.name.clone(), code }));
    }
    /// Again after every key; the number is the same.
    fn display_passkey(&self, _device: OwnedObjectPath, passkey: u32, _entered: u16) {
        let _ = self.to.send(Ask::Tell(Kind::Type { device: self.name.clone(), code: format!("{passkey:06}") }));
    }
}

fn find(bus: &Connection, address: &str) -> zbus::Result<Option<OwnedObjectPath>> {
    type All = std::collections::HashMap<OwnedObjectPath, std::collections::HashMap<String, std::collections::HashMap<String, zbus::zvariant::OwnedValue>>>;
    let all: All = Proxy::new(bus, BLUEZ, "/", "org.freedesktop.DBus.ObjectManager")?.call("GetManagedObjects", &())?;
    let is = |v: &zbus::zvariant::OwnedValue| <&str>::try_from(v).is_ok_and(|a| a.eq_ignore_ascii_case(address));
    Ok(all.into_iter().find(|(_, i)| i.get("org.bluez.Device1").and_then(|d| d.get("Address")).is_some_and(is)).map(|(p, _)| p))
}

/// The window that is open, if there is one, for the thread that hears of new questions.
#[derive(Default)]
struct Open {
    window: Mutex<Option<Sender<Message>>>,
    ready: Condvar,
}
impl Open {
    fn send(&self, m: Message) {
        let mut w = self.window.lock().unwrap();
        while w.is_none() {
            w = self.ready.wait(w).unwrap();
        }
        let _ = w.as_ref().unwrap().send(m);
    }
}

pub fn pair(address: &str) -> Result<(), Box<dyn Error>> {
    let system = Connection::system()?;
    let failed = |text: &str| Kind::Failed { picture: "bluetooth", title: "Connection to this device was unsuccessful.".into(), text: text.into() };
    let later = "Wait a few minutes, then try again.";
    let Some(path) = find(&system, address)? else { return show(failed(later), |answers, _| _ = answers.recv()) };
    let name: String = Proxy::new(&system, BLUEZ, path.clone(), "org.bluez.Device1")?.get_property("Alias").unwrap_or_else(|_| address.into());
    let (to, questions) = mpsc::channel();
    // A person may need longer than the 25 s that calls have otherwise
    let bus = connection::Builder::system()?.serve_at(AGENT, Agent { name, to: to.clone() })?.method_timeout(Duration::from_secs(120)).build()?;
    let agent = zbus::zvariant::ObjectPath::try_from(AGENT)?;
    Proxy::new(&bus, BLUEZ, "/org/bluez", "org.bluez.AgentManager1")?.call::<_, _, ()>("RegisterAgent", &(&agent, "KeyboardDisplay"))?;
    let (over, end) = mpsc::channel();
    let (calls, at) = (bus.clone(), path.clone());
    std::thread::spawn(move || {
        let done = connect(&calls, &at);
        let _ = over.send(done);
        let _ = to.send(Ask::Over);
    });
    // No window before there is something to ask
    let mut code = false;
    let result = loop {
        match questions.recv()? {
            Ask::Over => match end.recv_timeout(Duration::from_secs(120)) {
                Ok(r) => break r,
                Err(_) => return Ok(()),
            },
            first => {
                let kind = match &first {
                    Ask::Question(k, _) | Ask::Tell(k) => k.clone(),
                    Ask::Over => unreachable!(),
                };
                code = !matches!(kind, Kind::Compare { code: None, .. });
                let open = Arc::new(Open::default());
                let waiting: Arc<Mutex<Option<mpsc::Sender<Option<String>>>>> = Arc::default();
                let result = Arc::new(Mutex::new(None));
                let (o, w, r, stop, device) = (open.clone(), waiting.clone(), result.clone(), system.clone(), path.clone());
                std::thread::spawn(move || {
                    let mut ask = Some(first);
                    while let Some(a) = ask.take().or_else(|| questions.recv().ok()) {
                        match a {
                            Ask::Question(k, back) => {
                                *w.lock().unwrap() = Some(back);
                                o.send(Message::Show(k));
                            }
                            Ask::Tell(k) => o.send(Message::Show(k)),
                            Ask::Over => {
                                *r.lock().unwrap() = end.recv_timeout(Duration::from_secs(120)).ok();
                                return o.send(Message::Done);
                            }
                        }
                    }
                });
                let mine = result.clone();
                show(kind, move |answers, to| {
                    *open.window.lock().unwrap() = Some(to);
                    open.ready.notify_all();
                    while let Ok(a) = answers.recv() {
                        let back = waiting.lock().unwrap().take();
                        match (a, back) {
                            (Answer::Yes { text, .. }, Some(b)) => _ = b.send(Some(text)),
                            (Answer::No, Some(b)) => _ = b.send(None),
                            (Answer::No, None) => {
                                let _ = Proxy::new(&stop, BLUEZ, device.clone(), "org.bluez.Device1").and_then(|p| p.call::<_, _, ()>("CancelPairing", &()));
                            }
                            _ => {}
                        }
                    }
                })?;
                // Cancelled: the call to pair ends with an error that says nothing new. BlueZ has to hear the answer before this program goes
                let Some(r) = mine.lock().unwrap().take() else {
                    std::thread::sleep(Duration::from_millis(300));
                    return Ok(());
                };
                break r;
            }
        }
    };
    match result {
        Ok(()) => Ok(()),
        Err(e) => {
            eprintln!("liquidnix-ask: {e}");
            show(failed(if code { "The codes were not the same on both devices. Try it once more." } else { later }), |answers, _| _ = answers.recv())
        }
    }
}

fn connect(bus: &Connection, path: &OwnedObjectPath) -> zbus::Result<()> {
    let device = Proxy::new(bus, BLUEZ, path.clone(), "org.bluez.Device1")?;
    if !device.get_property::<bool>("Paired").unwrap_or(false) {
        device.call::<_, _, ()>("Pair", &())?;
    }
    // Then it may come back by itself
    device.set_property("Trusted", true).map_err(zbus::Error::from)?;
    // Some have nothing to connect to until they are used
    if let Err(e) = device.call::<_, _, ()>("Connect", &()) {
        eprintln!("liquidnix-ask: paired, but not connected: {e}");
    }
    Ok(())
}
