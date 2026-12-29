//! The keyboard window (uinput). khidki describes a keyboard to the kernel
//! through /dev/uinput, and the kernel makes a new input device, as if a
//! keyboard had been plugged in. Every key khidki presses is a small record
//! written to /dev/uinput; every program that reads the new device's event
//! file, /dev/input/eventN, gets the same records.
use crate::sys::{check, context, get, ioctl, put};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;
use std::time::Duration;

// ioctl numbers, from linux/uinput.h and linux/input.h.
const UI_SET_EVBIT: u64 = 0x4004_5564; // this device sends events of a type
const UI_SET_KEYBIT: u64 = 0x4004_5565; // ... and has this key
const UI_DEV_SETUP: u64 = 0x405c_5503; // its name and numbers (struct uinput_setup)
const UI_DEV_CREATE: u64 = 0x5501; // make the device now
const UI_DEV_DESTROY: u64 = 0x5502; // take it away again
const EVIOCGRAB: u64 = 0x4004_4590; // a reader asks: give these events to me only

const EV_SYN: u16 = 0; // type 0: "end of this group of records"
const EV_KEY: u16 = 1; // type 1: a key went down (value 1) or up (value 0)

/// The keyboard's name, as `evtest` and /sys show it.
pub const NAME: &str = "khidki keyboard";

/// The Linux key code (from input-event-codes.h) for a character. Codes
/// name places on a US keyboard, row by row, not letters.
fn key_code(c: char) -> Option<u16> {
    let rows = [("qwertyuiop", 16), ("asdfghjkl", 30), ("zxcvbnm", 44)];
    for (row, first) in rows {
        if let Some(i) = row.find(c) {
            return Some(first + i as u16);
        }
    }
    match c {
        ' ' => Some(57),
        '\n' => Some(28),
        _ => None,
    }
}

/// The name of a key code, for the printout: `h`, `space`, `enter`.
fn key_name(code: u16) -> String {
    match code {
        57 => "space".to_string(),
        28 => "enter".to_string(),
        _ => ('a'..='z').find(|&c| key_code(c) == Some(code)).map_or("?".to_string(), String::from),
    }
}

/// One input event (struct input_event, 24 bytes): the time (16 bytes,
/// which the kernel fills in), then type, code and value.
fn record(kind: u16, code: u16, value: i32) -> [u8; 24] {
    let mut r = [0u8; 24];
    put(&mut r, 16, kind.to_ne_bytes());
    put(&mut r, 18, code.to_ne_bytes());
    put(&mut r, 20, value.to_ne_bytes());
    r
}

/// Tell the kernel what our keyboard is: which keys it has, and its name.
/// Then the kernel makes the device.
fn make_keyboard(ui: &File) -> io::Result<()> {
    let fd = ui.as_raw_fd();
    unsafe { check(ioctl(fd, UI_SET_EVBIT, EV_KEY as i32))? };
    for c in ('a'..='z').chain([' ', '\n']) {
        unsafe { check(ioctl(fd, UI_SET_KEYBIT, key_code(c).unwrap() as i32))? };
    }
    // struct uinput_setup: bus, vendor, product, version (2 bytes each),
    // then the name (80 bytes), then a number we leave at 0.
    let mut setup = [0u8; 92];
    put(&mut setup, 0, 0x06u16.to_ne_bytes()); // BUS_VIRTUAL: no real wire
    setup[8..8 + NAME.len()].copy_from_slice(NAME.as_bytes());
    unsafe {
        check(ioctl(fd, UI_DEV_SETUP, setup.as_ptr()))?;
        check(ioctl(fd, UI_DEV_CREATE))?;
    }
    Ok(())
}

/// The event file of the khidki keyboard: the kernel names it eventN, with
/// a number of its own choice, and /sys tells which one is ours.
pub fn event_file() -> io::Result<String> {
    let mut names: Vec<String> = std::fs::read_dir("/sys/class/input")?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.starts_with("event"))
        .collect();
    names.sort();
    for n in names {
        let name = std::fs::read_to_string(format!("/sys/class/input/{n}/device/name")).unwrap_or_default();
        if name.trim() == NAME {
            return Ok(format!("/dev/input/{n}"));
        }
    }
    Err(io::Error::new(io::ErrorKind::NotFound, "there is no khidki keyboard (start khidki keys first)"))
}

/// `khidki keys TEXT`: make a keyboard, type TEXT and Enter on it, and
/// take the keyboard away again.
pub fn keys(text: &str) -> io::Result<()> {
    let mut ui = OpenOptions::new().write(true).open("/dev/uinput").map_err(context("/dev/uinput"))?;
    make_keyboard(&ui)?;
    println!("khidki: READY {NAME:?} is {}", event_file()?);
    std::thread::sleep(Duration::from_secs(1)); // time for a reader to open it
    for c in text.chars().chain(['\n']) {
        let code = key_code(c).ok_or_else(|| io::Error::other(format!("no key for {c:?}")))?;
        for value in [1, 0] {
            // down, then up; each followed by "end of this group"
            ui.write_all(&record(EV_KEY, code, value))?;
            ui.write_all(&record(EV_SYN, 0, 0))?;
            std::thread::sleep(Duration::from_millis(20));
        }
        println!("khidki: KEY {} down, up", key_name(code));
    }
    std::thread::sleep(Duration::from_millis(500)); // time for readers to read the last records
    unsafe { check(ioctl(ui.as_raw_fd(), UI_DEV_DESTROY))? };
    println!("khidki: GONE the keyboard is unplugged");
    Ok(())
}

/// The character a key types: a letter, a space or a new line.
fn letter(code: u16) -> char {
    match code {
        28 => '\n',
        57 => ' ',
        _ => key_name(code).chars().next().unwrap_or('?'),
    }
}

/// `khidki listen`: read the khidki keyboard's event file, print each
/// record as it comes, and stop after Enter.
pub fn listen() -> io::Result<()> {
    let path = event_file()?;
    let mut dev = File::open(&path).map_err(context(&path))?;
    unsafe { check(ioctl(dev.as_raw_fd(), EVIOCGRAB, 1))? }; // keep the keys from the console
    println!("listen: reading {path}");
    let mut text = String::new();
    let mut r = [0u8; 24];
    while dev.read_exact(&mut r).is_ok() {
        let kind = u16::from_ne_bytes(get(&r, 16));
        let code = u16::from_ne_bytes(get(&r, 18));
        let value = i32::from_ne_bytes(get(&r, 20));
        if kind == EV_KEY {
            let what = if value == 1 { "down" } else { "up" };
            println!("listen: type 1 (key) code {code} ({}) value {value} ({what})", key_name(code));
            if value == 1 {
                text.push(letter(code));
            }
            if code == 28 && value == 0 {
                break;
            }
        } else {
            println!("listen: type {kind} (end of group) code {code} value {value}");
        }
    }
    println!("listen: the keys spell {text:?}");
    Ok(())
}
