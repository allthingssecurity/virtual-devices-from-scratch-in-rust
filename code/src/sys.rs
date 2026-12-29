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
    /// syscall(number, arguments...): any system call, by its number, for the
    /// calls glibc has no function for.
    pub fn syscall(number: i64, ...) -> i64;
    /// prctl(option, ...): settings of this process, such as "no new privileges".
    pub fn prctl(option: i32, ...) -> i32;
    /// open(path, flags, mode): open a file, with the flags exactly as given.
    /// (c_char is i8 on x86_64 and u8 on aarch64; std declares open too.)
    pub fn open(path: *const std::ffi::c_char, flags: i32, ...) -> i32;
    /// unlinkat(folder fd, path, flags): remove a name (a file, or with
    /// AT_REMOVEDIR an empty folder).
    pub fn unlinkat(dirfd: i32, path: *const u8, flags: i32) -> i32;
    /// mmap(address, length, protection, flags, fd, offset): map memory.
    pub fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, offset: i64) -> *mut u8;
    /// recv(socket, buffer, length, flags): read from a network connection.
    /// With MSG_WAITALL it waits until the whole length has come.
    pub fn recv(fd: i32, buf: *mut u8, len: usize, flags: i32) -> i64;
    /// munmap(address, length): give a mapping back.
    pub fn munmap(addr: *mut u8, len: usize) -> i32;
    /// The signal functions: make an empty set, add a signal, block the set
    /// in this thread (and the threads it starts), wait for one of them.
    pub fn sigemptyset(set: *mut SigSet) -> i32;
    pub fn sigaddset(set: *mut SigSet, signal: i32) -> i32;
    pub fn pthread_sigmask(how: i32, set: *const SigSet, old: *mut SigSet) -> i32;
    pub fn sigwait(set: *const SigSet, signal: *mut i32) -> i32;
    /// unshare(what): give this process its own copy of a namespace.
    pub fn unshare(flags: i32) -> i32;
    /// mount(source, target, type, flags, data): fit a filesystem at a folder.
    pub fn mount(source: *const u8, target: *const u8, kind: *const u8, flags: u64, data: *const u8) -> i32;
    /// The user and groups this process acts as.
    pub fn geteuid() -> u32;
    pub fn setgroups(size: usize, list: *const u32) -> i32;
    pub fn setresgid(real: u32, effective: u32, saved: u32) -> i32;
    pub fn setresuid(real: u32, effective: u32, saved: u32) -> i32;
}

/// glibc's sigset_t: 1024 bits, one for each possible signal.
#[repr(C)]
pub struct SigSet(pub [u64; 16]);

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

/// A path as C wants it: the bytes, then a zero byte at the end.
pub fn c_path(path: &std::path::Path) -> Vec<u8> {
    use std::os::unix::ffi::OsStrExt;
    let mut v = path.as_os_str().as_bytes().to_vec();
    v.push(0);
    v
}
