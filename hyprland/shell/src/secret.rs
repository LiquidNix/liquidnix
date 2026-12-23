//! A password while it is typed, for the lock and the login screen.

/// A password being typed. Its memory never moves, so no copies stay behind, and it is overwritten when it is no longer needed.
pub struct Secret(Vec<u8>);
const MOST: usize = 512; // PAM_MAX_RESP_SIZE, with the 0 at the end

impl Secret {
    pub fn new() -> Self {
        Self::with_room(MOST)
    }
    /// For at most this many bytes, one of them unused.
    pub fn with_room(most: usize) -> Self {
        Self(Vec::with_capacity(most))
    }
    pub fn push(&mut self, text: &str) {
        if self.0.len() + text.len() < self.0.capacity() {
            self.0.extend_from_slice(text.as_bytes());
        }
    }
    pub fn pop(&mut self) {
        while let Some(last) = self.0.pop() {
            // SAFETY: the byte behind the end was just in use, within the capacity.
            unsafe { self.0.as_mut_ptr().add(self.0.len()).write_volatile(0) };
            if last & 0xc0 != 0x80 {
                break; // the first byte of the character
            }
        }
    }
    pub fn clear(&mut self) {
        for b in self.0.iter_mut() {
            // SAFETY: a reference to a byte.
            unsafe { std::ptr::write_volatile(b, 0) };
        }
        self.0.clear();
    }
    pub fn bytes(&self) -> &[u8] {
        &self.0
    }
    pub fn characters(&self) -> usize {
        self.0.iter().filter(|b| **b & 0xc0 != 0x80).count()
    }
}
impl Drop for Secret {
    fn drop(&mut self) {
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_secret_forgets() {
        let mut s = Secret::new();
        s.push("a€b");
        assert_eq!(s.characters(), 3);
        s.pop();
        s.pop();
        assert_eq!((s.0.as_slice(), s.characters()), (&b"a"[..], 1));
        let at = s.0.as_ptr();
        s.push(&"x".repeat(MOST));
        assert_eq!(s.characters(), 1);
        s.clear();
        // SAFETY: still within the capacity, written before.
        assert_eq!((s.0.as_ptr(), unsafe { std::slice::from_raw_parts(at, 5) }), (at, &[0; 5][..]));
    }
}
