//! A program that tries to fool the referee (chapter 6): it changes the
//! path it asks to open, again and again, while the referee is checking it.
use crate::sys::open;
use std::fs::File;
use std::io::{self, Read};
use std::os::fd::FromRawFd;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

/// The path that `race` keeps changing, while the kernel and the referee
/// read it. Atomic bytes, because two threads use them at once.
static RACE_PATH: [AtomicU8; 256] = [const { AtomicU8::new(0) }; 256];

/// Write `text` and a zero byte into RACE_PATH.
fn set_race_path(text: &[u8]) {
    for (i, &b) in text.iter().chain(&[0]).enumerate() {
        RACE_PATH[i].store(b, Ordering::Relaxed);
    }
}

/// One try: open the path RACE_PATH holds right now. Was it the private file?
fn one_try() -> io::Result<bool> {
    let fd = unsafe { open(RACE_PATH.as_ptr().cast(), 0) }; // O_RDONLY
    if fd < 0 {
        return Ok(false);
    }
    let mut text = String::new();
    unsafe { File::from_raw_fd(fd) }.read_to_string(&mut text)?;
    Ok(text.starts_with("private"))
}

/// `khidki race`: try to read ~/private.txt under the referee by changing
/// the path between the check and the open: one thread switches it
/// between ~/agent/notes.txt and ~/private.txt, again and again; the
/// other opens it 2000 times.
pub fn race() -> io::Result<()> {
    let home = std::env::var("HOME").unwrap_or_default();
    let (allowed, private) = (format!("{home}/agent/notes.txt"), format!("{home}/private.txt"));
    set_race_path(allowed.as_bytes());
    let done = Arc::new(AtomicBool::new(false));
    let stop = done.clone();
    let switcher = std::thread::spawn(move || {
        while !stop.load(Ordering::Relaxed) {
            set_race_path(private.as_bytes());
            set_race_path(allowed.as_bytes());
        }
    });
    let mut got = false;
    for _ in 0..2000 {
        got = one_try()?;
        if got {
            break;
        }
    }
    done.store(true, Ordering::Relaxed);
    switcher.join().unwrap();
    match got {
        true => println!("race: read ~/private.txt"),
        false => println!("race: 2000 tries, ~/private.txt never opened"),
    }
    Ok(())
}
