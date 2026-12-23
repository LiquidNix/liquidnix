//! Talks to greetd (greetd-ipc(7)): a length as a u32 of this computer, then JSON. greetd asks PAM; this program only carries questions and answers.
use crate::secret::Secret;
use serde_json::{Value, json};
use std::{io::{self, Read, Write}, os::unix::net::UnixStream, sync::mpsc::{Receiver, Sender, channel}, thread};

/// What greetd, and through it PAM, wants.
#[derive(Clone, Debug, PartialEq)]
pub enum Said {
    /// A question; `hidden`: what is typed must not be shown.
    Ask { hidden: bool, text: String },
    /// Only words. They are answered already.
    Tell { error: bool, text: String },
    /// Everything was right. Nothing runs yet.
    Right,
    /// `wrong`: PAM said no. Otherwise something broke, and `text` says what.
    No { wrong: bool, text: String },
    /// The session starts as soon as this program has ended.
    Starts,
}
pub enum Do {
    /// Begins for a user; whatever was going on before ends.
    Begin(String),
    Answer(Secret),
    Start { command: String, env: Vec<String> },
}

/// `{"type":"post_auth_message_response","response":"…"}`, without a copy of the password that stays behind.
fn answer(secret: &Secret) -> Secret {
    let mut out = Secret::with_room(secret.bytes().len() * 6 + 80);
    out.push(r#"{"type":"post_auth_message_response","response":""#);
    let text = std::str::from_utf8(secret.bytes()).unwrap_or_default();
    let mut one = [0u8; 4];
    for c in text.chars() {
        match c {
            '"' => out.push("\\\""),
            '\\' => out.push("\\\\"),
            c if (c as u32) < 32 => {
                const HEX: [&str; 16] = ["0", "1", "2", "3", "4", "5", "6", "7", "8", "9", "a", "b", "c", "d", "e", "f"];
                out.push("\\u00");
                out.push(HEX[c as usize >> 4]);
                out.push(HEX[c as usize & 15]);
            }
            c => out.push(c.encode_utf8(&mut one)),
        }
    }
    one.fill(0);
    out.push("\"}");
    out
}

pub const OLD: &str = "This password has expired. Press Control-Alt-F3 and log in there to choose a new one.";

struct Line(UnixStream);
impl Line {
    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.0.write_all(&(bytes.len() as u32).to_ne_bytes())?;
        self.0.write_all(bytes)
    }
    fn hear(&mut self) -> io::Result<Value> {
        let mut size = [0; 4];
        self.0.read_exact(&mut size)?;
        let size = u32::from_ne_bytes(size) as usize;
        if size > 1 << 20 {
            return Err(io::Error::other("greetd's answer is too long"));
        }
        let mut text = vec![0; size];
        self.0.read_exact(&mut text)?;
        Ok(serde_json::from_slice(&text)?)
    }
    fn ask(&mut self, what: &Value) -> io::Result<Value> {
        self.send(what.to_string().as_bytes())?;
        self.hear()
    }
}

/// `count`: how many times something was begun. An answer to an older one is of no interest any more.
pub type Tell = Box<dyn Fn(u32, Said) + Send>;

/// Runs beside the drawing. PAM can take seconds for an answer, or wait for a finger.
pub fn start(path: String, tell: Tell) -> Sender<Do> {
    let (sender, receiver) = channel();
    thread::spawn(move || {
        let mut count = 0;
        // A broken line is not the end: greetd keeps listening
        loop {
            let e = match talk(&path, &receiver, &mut count, &tell) {
                Ok(()) => return,
                Err(e) => e,
            };
            tell(count, Said::No { wrong: false, text: format!("The login service can’t be reached ({e}).") });
        }
    });
    sender
}

fn talk(path: &str, orders: &Receiver<Do>, count: &mut u32, tell: &Tell) -> io::Result<()> {
    let mut line: Option<Line> = None;
    let mut open = false; // greetd has something going on that must be ended before the next
    loop {
        let Ok(order) = orders.recv() else { return Ok(()) };
        if matches!(order, Do::Begin(_)) {
            *count += 1;
        }
        if line.is_none() {
            line = Some(Line(UnixStream::connect(path)?));
        }
        let l = line.as_mut().unwrap();
        let mut heard = match order {
            Do::Begin(user) => {
                // Also at the very first: a greeter that died may have left something
                if open || *count == 1 {
                    l.ask(&json!({"type": "cancel_session"}))?;
                }
                open = true;
                l.ask(&json!({"type": "create_session", "username": user}))?
            }
            Do::Answer(secret) => {
                let words = answer(&secret);
                drop(secret);
                l.send(words.bytes())?;
                drop(words);
                l.hear()?
            }
            Do::Start { command, env } => {
                let heard = l.ask(&json!({"type": "start_session", "cmd": [command], "env": env}))?;
                if heard["type"] == "success" {
                    tell(*count, Said::Starts);
                    continue;
                }
                heard
            }
        };
        loop {
            let text = |key: &str| heard[key].as_str().unwrap_or_default().trim().to_string();
            match heard["type"].as_str() {
                Some("success") => tell(*count, Said::Right),
                Some("error") => {
                    // greetd 0.10 can't ask for a new password; a text console can
                    let old = text("description").contains("NEW_AUTHTOK_REQD");
                    let wrong = heard["error_type"] == "auth_error" && !old;
                    let text = if wrong { String::new() } else if old { OLD.into() } else { text("description") };
                    l.ask(&json!({"type": "cancel_session"}))?;
                    open = false;
                    tell(*count, Said::No { wrong, text });
                }
                Some("auth_message") => {
                    let words = text("auth_message");
                    match heard["auth_message_type"].as_str() {
                        Some(kind @ ("secret" | "visible")) => tell(*count, Said::Ask { hidden: kind == "secret", text: words }),
                        kind => {
                            tell(*count, Said::Tell { error: kind == Some("error"), text: words });
                            heard = l.ask(&json!({"type": "post_auth_message_response", "response": null}))?;
                            continue;
                        }
                    }
                }
                _ => return Err(io::Error::other("greetd said something unknown")),
            }
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::net::UnixListener;

    fn secret(text: &str) -> Secret {
        let mut s = Secret::new();
        s.push(text);
        s
    }
    #[test]
    fn passwords_become_json() {
        for text in ["", "simple", "a\"b\\c", "é€😀", "tab\tend\u{1}"] {
            let v: Value = serde_json::from_slice(answer(&secret(text)).bytes()).unwrap();
            assert_eq!(v, json!({"type": "post_auth_message_response", "response": text}));
        }
        // Even the longest, all of it escaped
        let long = "\u{1}".repeat(511);
        let v: Value = serde_json::from_slice(answer(&secret(&long)).bytes()).unwrap();
        assert_eq!(v["response"].as_str().unwrap(), long);
    }
    #[test]
    fn a_whole_login() {
        let path = std::env::temp_dir().join(format!("liquidnix-greetd-{}", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let listener = UnixListener::bind(&path).unwrap();
        let server = thread::spawn(move || {
            let mut l = Line(listener.accept().unwrap().0);
            let mut heard = vec![];
            for reply in [
                json!({"type": "success"}),
                json!({"type": "auth_message", "auth_message_type": "info", "auth_message": "Hello"}),
                json!({"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "}),
                json!({"type": "error", "error_type": "auth_error", "description": "AUTH_ERR"}),
                json!({"type": "success"}),
                json!({"type": "auth_message", "auth_message_type": "secret", "auth_message": "Password: "}),
                json!({"type": "success"}),
                json!({"type": "success"}),
            ] {
                heard.push(l.hear().unwrap());
                l.send(reply.to_string().as_bytes()).unwrap();
            }
            heard.iter().map(|h| h["type"].as_str().unwrap().to_string()).collect::<Vec<_>>()
        });
        let (sender, said) = channel();
        let orders = start(path.to_str().unwrap().into(), Box::new(move |n, s| sender.send((n, s)).unwrap()));
        let ask = Said::Ask { hidden: true, text: "Password:".into() };
        orders.send(Do::Begin("ann".into())).unwrap();
        assert_eq!(said.recv().unwrap(), (1, Said::Tell { error: false, text: "Hello".into() }));
        assert_eq!(said.recv().unwrap(), (1, ask.clone()));
        orders.send(Do::Answer(secret("no"))).unwrap();
        assert_eq!(said.recv().unwrap(), (1, Said::No { wrong: true, text: String::new() }));
        orders.send(Do::Begin("ann".into())).unwrap();
        assert_eq!(said.recv().unwrap(), (2, ask));
        orders.send(Do::Answer(secret("yes"))).unwrap();
        assert_eq!(said.recv().unwrap(), (2, Said::Right));
        orders.send(Do::Start { command: "Hyprland".into(), env: vec![] }).unwrap();
        assert_eq!(said.recv().unwrap(), (2, Said::Starts));
        let done = server.join().unwrap();
        assert_eq!(done, ["cancel_session", "create_session", "post_auth_message_response", "post_auth_message_response", "cancel_session", "create_session", "post_auth_message_response", "start_session"]);
        std::fs::remove_file(path).unwrap();
    }
}
