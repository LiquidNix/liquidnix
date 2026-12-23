//! Asks PAM whether a password is right. Nothing else in this program can say that it is.
pub use crate::secret::Secret;
use std::{ffi::{CStr, CString, c_char, c_int, c_void}, path::Path, ptr::null_mut};

#[repr(C)]
struct Message {
    style: c_int,
    text: *const c_char,
}
#[repr(C)]
struct Response {
    text: *mut c_char,
    code: c_int,
}
type Talk = unsafe extern "C" fn(c_int, *const *const Message, *mut *mut Response, *mut c_void) -> c_int;
#[repr(C)]
struct Conversation {
    talk: Talk,
    data: *mut c_void,
}
#[link(name = "pam")]
unsafe extern "C" {
    fn pam_start_confdir(service: *const c_char, user: *const c_char, talk: *const Conversation, folder: *const c_char, pam: *mut *mut c_void) -> c_int;
    fn pam_authenticate(pam: *mut c_void, flags: c_int) -> c_int;
    fn pam_setcred(pam: *mut c_void, flags: c_int) -> c_int;
    fn pam_end(pam: *mut c_void, status: c_int) -> c_int;
    fn calloc(n: usize, size: usize) -> *mut c_void;
    fn malloc(size: usize) -> *mut c_void;
}

struct Asked<'a> {
    user: &'a CStr,
    password: &'a Secret,
    said: Vec<String>,
}

unsafe extern "C" fn talk(count: c_int, messages: *const *const Message, answers: *mut *mut Response, data: *mut c_void) -> c_int {
    const FAILED: c_int = 19; // PAM_CONV_ERR
    if !(1..=32).contains(&count) {
        return FAILED;
    }
    // SAFETY: PAM gives `count` messages and back what was given to pam_start; it frees the answers, so they come from the C library.
    unsafe {
        let asked = &mut *data.cast::<Asked>();
        let list = calloc(count as usize, size_of::<Response>()).cast::<Response>();
        if list.is_null() {
            return FAILED;
        }
        let copy = |bytes: &[u8]| {
            let to = malloc(bytes.len() + 1).cast::<u8>();
            if !to.is_null() {
                to.copy_from_nonoverlapping(bytes.as_ptr(), bytes.len());
                to.add(bytes.len()).write(0);
            }
            to.cast::<c_char>()
        };
        for i in 0..count as usize {
            let message = &**messages.add(i);
            match message.style {
                1 => (*list.add(i)).text = copy(asked.password.bytes()), // PAM_PROMPT_ECHO_OFF
                2 => (*list.add(i)).text = copy(asked.user.to_bytes()), // PAM_PROMPT_ECHO_ON
                _ if !message.text.is_null() => asked.said.push(CStr::from_ptr(message.text).to_string_lossy().trim().to_string()),
                _ => {}
            }
        }
        *answers = list;
    }
    0
}

/// Where PAM's services are, the one to use, and who has to be asked.
#[derive(Clone)]
pub struct Door {
    folder: CString,
    service: CString,
    user: CString,
}

impl Door {
    /// The first of these services that exists: with none, nothing could ever unlock the screen again. `folder` is only different in tests.
    pub fn find(folder: &str, user: &str) -> Option<Self> {
        let service = ["liquidnix", "hyprlock", "swaylock", "login"].into_iter().find(|s| Path::new(folder).join(s).is_file())?;
        Some(Self { folder: CString::new(folder).ok()?, service: CString::new(service).ok()?, user: CString::new(user).ok()? })
    }
    /// Whether the password is right, and what PAM's modules said. Can take seconds after a wrong one: not for the main thread.
    pub fn open(&self, password: &Secret) -> (bool, String) {
        let mut asked = Asked { user: &self.user, password, said: vec![] };
        let conversation = Conversation { talk, data: (&raw mut asked).cast() };
        let mut pam = null_mut();
        // SAFETY: everything outlives pam_end.
        let status = unsafe {
            let status = pam_start_confdir(self.service.as_ptr(), self.user.as_ptr(), &conversation, self.folder.as_ptr(), &mut pam);
            if status != 0 || pam.is_null() {
                return (false, format!("PAM can't start ({status})"));
            }
            let status = pam_authenticate(pam, 0);
            if status == 0 {
                pam_setcred(pam, 0x10); // PAM_REFRESH_CRED: for tickets that ran out meanwhile. Whether it works does not matter here.
            }
            pam_end(pam, status);
            status
        };
        asked.said.retain(|t| !t.is_empty());
        (status == 0, asked.said.join(" "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn door(name: &str, rules: &str) -> Option<Door> {
        let folder = std::env::temp_dir().join(format!("liquidnix-pam-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        if !rules.is_empty() {
            std::fs::write(folder.join("liquidnix"), rules).unwrap();
        }
        Door::find(folder.to_str().unwrap(), "nobody")
    }
    #[test]
    fn only_success_opens() {
        let secret = Secret::new();
        assert!(door("permit", "auth required pam_permit.so\n").unwrap().open(&secret).0);
        assert!(!door("deny", "auth required pam_deny.so\n").unwrap().open(&secret).0);
        assert!(!door("broken", "auth required pam_there_is_no_such_module.so\n").unwrap().open(&secret).0);
        assert!(!door("ignored", "auth optional pam_there_is_no_such_module.so\n").unwrap().open(&secret).0);
        assert!(door("none", "").is_none());
    }
}
