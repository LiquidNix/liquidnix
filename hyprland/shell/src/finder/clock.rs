//! Times in the user's language and time zone, through the C library.
use std::{ffi::{CString, c_char, c_int, c_long}, time::{SystemTime, UNIX_EPOCH}};

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Moment {
    pub sec: c_int,
    pub min: c_int,
    pub hour: c_int,
    pub day: c_int,
    pub month: c_int,
    pub year: c_int,
    pub weekday: c_int,
    pub yearday: c_int,
    pub summer: c_int,
    offset: c_long,
    zone: *const c_char,
}
unsafe extern "C" {
    fn localtime_r(time: *const i64, to: *mut Moment) -> *mut Moment;
    fn strftime(to: *mut c_char, most: usize, format: *const c_char, at: *const Moment) -> usize;
}

pub fn seconds(t: SystemTime) -> i64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i64,
        Err(e) => -(e.duration().as_secs() as i64),
    }
}

pub fn local(seconds: i64) -> Moment {
    // SAFETY: Moment is glibc's struct tm on 64-bit Linux, where all zeros is a valid value; localtime_r only writes to it.
    unsafe {
        let mut m = std::mem::zeroed();
        localtime_r(&seconds, &mut m);
        m
    }
}

pub fn format(at: &Moment, how: &str) -> String {
    let Ok(how) = CString::new(how) else { return String::new() };
    let mut out = [0u8; 200];
    // SAFETY: strftime writes at most the buffer's length.
    let n = unsafe { strftime(out.as_mut_ptr().cast(), out.len(), how.as_ptr(), at) };
    String::from_utf8_lossy(&out[..n]).into_owned()
}
