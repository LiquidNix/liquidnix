//! The compositor's keyboard layout through the system's libxkbcommon.
use std::ffi::{CString, c_char, c_int, c_void};

unsafe extern "C" {
    fn xkb_context_new(flags: c_int) -> *mut c_void;
    fn xkb_context_unref(context: *mut c_void);
    fn xkb_keymap_new_from_string(context: *mut c_void, text: *const c_char, format: c_int, flags: c_int) -> *mut c_void;
    fn xkb_keymap_unref(keymap: *mut c_void);
    fn xkb_keymap_key_repeats(keymap: *mut c_void, key: u32) -> c_int;
    fn xkb_state_new(keymap: *mut c_void) -> *mut c_void;
    fn xkb_state_unref(state: *mut c_void);
    fn xkb_state_update_mask(state: *mut c_void, depressed: u32, latched: u32, locked: u32, a: u32, b: u32, group: u32) -> c_int;
    fn xkb_state_key_get_one_sym(state: *mut c_void, key: u32) -> u32;
    fn xkb_compose_table_new_from_locale(context: *mut c_void, locale: *const c_char, flags: c_int) -> *mut c_void;
    fn xkb_compose_table_unref(table: *mut c_void);
    fn xkb_compose_state_new(table: *mut c_void, flags: c_int) -> *mut c_void;
    fn xkb_compose_state_unref(state: *mut c_void);
    fn xkb_compose_state_reset(state: *mut c_void);
    fn xkb_compose_state_feed(state: *mut c_void, symbol: u32) -> c_int;
    fn xkb_compose_state_get_status(state: *mut c_void) -> c_int;
    fn xkb_compose_state_get_utf8(state: *mut c_void, buffer: *mut c_char, size: usize) -> c_int;
    fn xkb_state_key_get_layout(state: *mut c_void, key: u32) -> u32;
    fn xkb_keymap_key_get_syms_by_level(keymap: *mut c_void, key: u32, layout: u32, level: u32, symbols: *mut *const u32) -> c_int;
    fn xkb_keysym_to_utf32(symbol: u32) -> u32;
    fn xkb_keysym_get_name(symbol: u32, buffer: *mut c_char, size: usize) -> c_int;
    fn xkb_state_key_get_utf8(state: *mut c_void, key: u32, buffer: *mut c_char, size: usize) -> c_int;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Key {
    Escape,
    Return,
    Backspace,
    #[allow(dead_code)] // for text fields
    Delete,
    Tab,
    BackTab,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Text(String),
    Other,
}

pub struct Keys {
    keymap: *mut c_void,
    state: *mut c_void,
    /// Dead keys and the Compose key; null where the locale has none.
    compose: *mut c_void,
    /// Any of Ctrl, Alt or Super is down.
    pub command: bool,
    /// Which modifiers are down: 1 Shift, 4 Control, 8 Alt, 64 Super.
    #[allow(dead_code)]
    pub down: u32,
}

const CTRL_ALT_SUPER: u32 = 4 | 8 | 64; // Control, Mod1 and Mod4 are always the real modifiers 2, 3 and 6

impl Keys {
    pub fn new(keymap: &str) -> Option<Self> {
        let text = CString::new(keymap.trim_end_matches('\0')).ok()?;
        // SAFETY: plain calls into libxkbcommon; failures return null and are handled.
        unsafe {
            let context = xkb_context_new(0);
            if context.is_null() {
                return None;
            }
            let keymap = xkb_keymap_new_from_string(context, text.as_ptr(), 1, 0);
            if keymap.is_null() {
                xkb_context_unref(context);
                return None;
            }
            let locale = ["LC_ALL", "LC_CTYPE", "LANG"].iter().filter_map(|v| std::env::var(v).ok()).find(|v| !v.is_empty()).unwrap_or("C".into());
            let table = CString::new(locale).map_or(std::ptr::null_mut(), |l| xkb_compose_table_new_from_locale(context, l.as_ptr(), 0));
            let compose = if table.is_null() { table } else { xkb_compose_state_new(table, 0) };
            if !table.is_null() {
                xkb_compose_table_unref(table); // the state keeps it
            }
            xkb_context_unref(context); // the keymap keeps it
            Some(Self { keymap, state: xkb_state_new(keymap), compose, command: false, down: 0 })
        }
    }
    pub fn modifiers(&mut self, depressed: u32, latched: u32, locked: u32, group: u32) {
        // SAFETY: the state lives as long as self.
        unsafe { xkb_state_update_mask(self.state, depressed, latched, locked, 0, 0, group) };
        self.command = depressed & CTRL_ALT_SUPER != 0;
        self.down = depressed;
    }
    pub fn repeats(&self, key: u32) -> bool {
        // SAFETY: as above.
        unsafe { xkb_keymap_key_repeats(self.keymap, key + 8) != 0 }
    }
    pub fn key(&self, key: u32) -> Key {
        self.read(key, self.command)
    }
    /// A key that was pressed now: like `key`, with dead keys and Compose. Call it once for every press.
    pub fn press(&mut self, key: u32) -> Key {
        let plain = self.key(key);
        if self.compose.is_null() || self.command {
            return plain;
        }
        // SAFETY: as above.
        unsafe {
            xkb_compose_state_feed(self.compose, xkb_state_key_get_one_sym(self.state, key + 8));
            match xkb_compose_state_get_status(self.compose) {
                1 => Key::Other, // more to come
                2 => {
                    let mut buffer = [0u8; 64];
                    let length = xkb_compose_state_get_utf8(self.compose, buffer.as_mut_ptr().cast(), buffer.len());
                    xkb_compose_state_reset(self.compose);
                    Key::Text(String::from_utf8_lossy(&buffer[..(length.max(0) as usize).min(63)]).to_string())
                }
                3 => {
                    xkb_compose_state_reset(self.compose);
                    Key::Other // nothing has this name: X11 drops both keys, too
                }
                _ => plain,
            }
        }
    }
    /// The key's name for a binding of Hyprland: what it writes without Shift, or its place for the digits and the key left of 1. Nothing for a modifier.
    #[allow(dead_code)] // for the Settings app
    pub fn name(&self, key: u32) -> Option<String> {
        if matches!(key + 8, 10..=19 | 49) {
            return Some(format!("code:{}", key + 8));
        }
        let mut symbols = std::ptr::null();
        let mut buffer = [0u8; 64];
        // SAFETY: as above; the symbols belong to the keymap.
        let length = unsafe {
            let layout = xkb_state_key_get_layout(self.state, key + 8);
            if xkb_keymap_key_get_syms_by_level(self.keymap, key + 8, layout, 0, &mut symbols) < 1 || (0xffe1..=0xffee).contains(&*symbols) || matches!(*symbols, 0xff7e | 0xff7f | 0xfe03) {
                return None;
            }
            xkb_keysym_get_name(*symbols, buffer.as_mut_ptr().cast(), buffer.len())
        };
        let name = String::from_utf8_lossy(&buffer[..(length.max(0) as usize).min(63)]).to_string();
        Some(match name.as_str() {
            "" => return None,
            "space" => "SPACE".into(),
            n if n.len() == 1 => n.to_uppercase(),
            _ => name,
        })
    }
    /// As if Ctrl, Alt and Super were not down.
    pub fn plain(&self, key: u32) -> Key {
        self.read(key, false)
    }
    fn read(&self, key: u32, command: bool) -> Key {
        let mut buffer = [0u8; 64];
        // SAFETY: as above; the buffer's size is given.
        let (symbol, length) = unsafe { (xkb_state_key_get_one_sym(self.state, key + 8), xkb_state_key_get_utf8(self.state, key + 8, buffer.as_mut_ptr().cast(), buffer.len())) };
        match symbol {
            0xff1b => Key::Escape,
            0xff0d | 0xff8d => Key::Return,
            0xff08 => Key::Backspace,
            0xffff | 0xff9f => Key::Delete,
            0xff09 => Key::Tab,
            0xfe20 => Key::BackTab,
            0xff52 => Key::Up,
            0xff54 => Key::Down,
            0xff51 => Key::Left,
            0xff53 => Key::Right,
            0xff50 | 0xff55 => Key::Home,
            0xff57 | 0xff56 => Key::End,
            _ => {
                let mut text = String::from_utf8_lossy(&buffer[..(length.max(0) as usize).min(63)]).to_string();
                if text.chars().any(char::is_control) {
                    // Control turns letters into codes: the letter is what the symbol stands for
                    // SAFETY: only looks up a number.
                    text = char::from_u32(unsafe { xkb_keysym_to_utf32(symbol) }).filter(|c| *c != '\0').map(String::from).unwrap_or_default();
                }
                if text.is_empty() || text.chars().any(char::is_control) || command { Key::Other } else { Key::Text(text) }
            }
        }
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // SAFETY: both were created in new.
        unsafe {
            xkb_state_unref(self.state);
            if !self.compose.is_null() {
                xkb_compose_state_unref(self.compose);
            }
            xkb_keymap_unref(self.keymap);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_for_bindings() {
        let map = r#"xkb_keymap { xkb_keycodes { include "evdev" }; xkb_types { include "complete" }; xkb_compat { include "complete" }; xkb_symbols { include "pc+be+inet(evdev)" }; };"#;
        let mut keys = Keys::new(map).unwrap();
        keys.modifiers(1, 0, 0, 0); // Shift changes nothing
        let name = |k| keys.name(k).unwrap_or_default();
        assert_eq!([16, 4, 57, 105, 41, 28, 63].map(name), ["A", "code:12", "SPACE", "Left", "code:49", "Return", "F5"]);
        assert_eq!([42, 29, 56, 125, 100, 69].map(name), [""; 6]);
    }
    #[test]
    fn dead_keys_make_one_letter() {
        // SAFETY: no other thread of this test reads these.
        unsafe { std::env::set_var("LC_ALL", "en_US.UTF-8") };
        let map = r#"xkb_keymap { xkb_keycodes { include "evdev" }; xkb_types { include "complete" }; xkb_compat { include "complete" }; xkb_symbols { include "pc+be+inet(evdev)" }; };"#;
        let mut keys = Keys::new(map).unwrap();
        assert_eq!((keys.press(26), keys.press(18)), (Key::Other, Key::Text("ê".into()))); // the key right of P, then E
        assert_eq!(keys.press(18), Key::Text("e".into()));
        assert_eq!((keys.press(26), keys.press(14)), (Key::Other, Key::Other)); // a dead key and Backspace
        assert_eq!(keys.press(14), Key::Backspace);
    }
}
