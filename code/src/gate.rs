//! The gatekeeper window (fanotify permission events). khidki asks the
//! kernel to stop every program that opens a file in a folder, and to ask
//! khidki first. The opening program waits; khidki looks at the file and
//! the program, and writes back "allow" or "deny". This needs root
//! (CAP_SYS_ADMIN), and root's own opens are asked about too.
use crate::sys::{check, context, fanotify_init, fanotify_mark, get, put};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::FromRawFd;

const FAN_CLOEXEC: u32 = 0x01;
const FAN_CLASS_CONTENT: u32 = 0x04; // a group that may answer permission events
const FAN_MARK_ADD: u32 = 0x01;
const FAN_OPEN_PERM: u64 = 0x0001_0000; // "may this file be opened?"
const FAN_EVENT_ON_CHILD: u64 = 0x0800_0000; // for the files in the folder
const FAN_ALLOW: u32 = 0x01;
const FAN_DENY: u32 = 0x02;
const AT_FDCWD: i32 = -100; // "the path is from the current folder"

/// The rule: files whose names end in .key may not be opened.
fn allowed(path: &std::path::Path) -> bool {
    !path.to_string_lossy().ends_with(".key")
}

/// The name of the program with process id `pid`, from /proc.
pub fn program(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default().trim().to_string()
}

/// Answer one event (struct fanotify_event_metadata: length, version,
/// (unused), header length, mask (8 bytes), a file descriptor for the
/// file, the pid). The answer, struct fanotify_response, names the event
/// by its fd. Returns the event's length.
fn answer(group: &mut File, event: &[u8]) -> io::Result<usize> {
    let len = u32::from_ne_bytes(get(event, 0)) as usize;
    let file_fd = i32::from_ne_bytes(get(event, 16));
    let pid = u32::from_ne_bytes(get(event, 20));
    let file = unsafe { File::from_raw_fd(file_fd) }; // closed when we return
    let path = std::fs::read_link(format!("/proc/self/fd/{file_fd}"))?;
    let yes = allowed(&path);
    let word = if yes { "ALLOW" } else { "DENY" };
    println!("khidki: {word} open of {} by {}", path.display(), program(pid));
    let mut answer = [0u8; 8];
    put(&mut answer, 0, file_fd.to_ne_bytes());
    put(&mut answer, 4, (if yes { FAN_ALLOW } else { FAN_DENY }).to_ne_bytes());
    group.write_all(&answer)?;
    drop(file);
    Ok(len)
}

/// `khidki gate FOLDER`: answer every open of a file in FOLDER.
pub fn gate(folder: &str) -> io::Result<()> {
    let fd = unsafe {
        check(fanotify_init(FAN_CLASS_CONTENT | FAN_CLOEXEC, 0)).map_err(context("fanotify_init"))?
    };
    let path = format!("{folder}\0");
    let mask = FAN_OPEN_PERM | FAN_EVENT_ON_CHILD;
    unsafe {
        check(fanotify_mark(fd, FAN_MARK_ADD, mask, AT_FDCWD, path.as_ptr())).map_err(context(folder))?
    };
    println!("khidki: READY asked before any file in {folder} opens");
    let mut group = unsafe { File::from_raw_fd(fd) };
    let mut buf = [0u8; 4096];
    loop {
        let n = group.read(&mut buf)?; // one or more events, each at least 24 bytes
        let mut at = 0;
        while at < n {
            at += answer(&mut group, &buf[at..n])?;
        }
    }
}
