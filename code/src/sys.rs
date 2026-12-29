//! The few things khidki asks of the C library (glibc) directly, because
//! Rust's standard library has no word for them. Each function below is a
//! thin wrapper that glibc puts around the kernel's system call of the
//! same name; `man 2 NAME` describes it.
use std::io;

unsafe extern "C" {
    /// ioctl(fd, request, argument): a numbered request on an open file.
    /// The number says what is asked, the argument points at the details.
    pub fn ioctl(fd: i32, request: u64, ...) -> i32;
    /// fanotify_init(flags, flags for the files it hands us): a new fanotify group.
    pub fn fanotify_init(flags: u32, event_f_flags: u32) -> i32;
    /// fanotify_mark(group, flags, which events, folder fd, path): watch a path.
    pub fn fanotify_mark(fd: i32, flags: u32, mask: u64, dirfd: i32, path: *const u8) -> i32;
}

/// A C function's answer as a Rust result: a negative number means
/// "failed", and errno (read by last_os_error) says why.
pub fn check<T: Into<i64> + Copy>(r: T) -> io::Result<T> {
    if r.into() < 0 { Err(io::Error::last_os_error()) } else { Ok(r) }
}

/// The same error, with the name of what failed in front of it.
pub fn context(what: &str) -> impl Fn(io::Error) -> io::Error + '_ {
    move |e| io::Error::new(e.kind(), format!("{what}: {e}"))
}

/// N bytes of `b` from position `at`, to turn into a number:
/// `u32::from_ne_bytes(get(&b, 4))`.
pub fn get<const N: usize>(b: &[u8], at: usize) -> [u8; N] {
    b[at..at + N].try_into().unwrap()
}

/// Write `bytes` into `b` at position `at`: `put(&mut b, 4, 7u32.to_ne_bytes())`.
pub fn put<const N: usize>(b: &mut [u8], at: usize, bytes: [u8; N]) {
    b[at..at + N].copy_from_slice(&bytes);
}
