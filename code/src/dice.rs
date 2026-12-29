//! The device window (CUSE). khidki opens /dev/cuse and asks for a new
//! character device, /dev/dice or /dev/upper. From then on every open,
//! read and write of that device file is a request from the kernel to
//! khidki: a header with a ticket number, then the details. khidki writes
//! a reply with the same ticket number, and the kernel hands the answer to
//! the program that asked. The messages are FUSE's (linux/fuse.h).
use crate::sys::{context, get};
use std::collections::HashMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};

// The kinds of request (opcodes) that a device gets.
const OPEN: u32 = 14;
const READ: u32 = 15;
const WRITE: u32 = 16;
const RELEASE: u32 = 18;
const FLUSH: u32 = 25;
const IOCTL: u32 = 39;
const CUSE_INIT: u32 = 4096; // the first request: "who are you?"

// Error numbers, sent back as minus the number.
const EINVAL: i32 = 22;
const ENOTTY: i32 = 25; // "not that kind of device", the answer to an ioctl
const ENOSYS: i32 = 38; // "I do not know this request"

/// What a device made by khidki has to know: its name, what one reader
/// gets, and what to do with what is written to it.
pub trait Device {
    fn name(&self) -> &str;
    fn contents(&mut self) -> Vec<u8>;
    fn write(&mut self, data: &[u8]) -> Result<String, i32>;
}

/// /dev/dice: each reader gets one roll of the die. The rolls come from a
/// fixed seed, so they are the same every time khidki starts.
pub struct Dice {
    seed: u64,
    sides: u64,
}

impl Dice {
    pub fn new() -> Dice {
        Dice { seed: 2024, sides: 6 }
    }

    /// The next number from a small random-looking sequence (xorshift).
    fn next(&mut self) -> u64 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 7;
        self.seed ^= self.seed << 17;
        self.seed
    }
}

impl Device for Dice {
    fn name(&self) -> &str {
        "dice"
    }
    fn contents(&mut self) -> Vec<u8> {
        format!("{}\n", 1 + self.next() % self.sides).into_bytes()
    }
    /// Writing a number changes the number of sides.
    fn write(&mut self, data: &[u8]) -> Result<String, i32> {
        match String::from_utf8_lossy(data).trim().parse::<u64>() {
            Ok(n) if n > 0 => {
                self.sides = n;
                Ok(format!("the die now has {n} sides"))
            }
            _ => Err(EINVAL),
        }
    }
}

/// /dev/upper: gives back what was last written to it, in capitals.
#[derive(Default)]
pub struct Upper {
    text: Vec<u8>,
}

impl Device for Upper {
    fn name(&self) -> &str {
        "upper"
    }
    fn contents(&mut self) -> Vec<u8> {
        self.text.to_ascii_uppercase()
    }
    fn write(&mut self, data: &[u8]) -> Result<String, i32> {
        self.text = data.to_vec();
        Ok("kept".to_string())
    }
}

/// One open of the device: what its reader gets, and how much of it has
/// been read. The kernel asks for position 0 every time, so khidki has to
/// remember the position itself.
struct Opened {
    contents: Option<Vec<u8>>,
    at: usize,
}

/// Send a reply: a 16-byte header (length, error, the ticket), then the answer.
fn reply(dev: &mut File, ticket: u64, error: i32, answer: &[u8]) -> io::Result<()> {
    let mut out = Vec::new();
    out.extend_from_slice(&(16 + answer.len() as u32).to_ne_bytes());
    out.extend_from_slice(&(-error).to_ne_bytes());
    out.extend_from_slice(&ticket.to_ne_bytes());
    out.extend_from_slice(answer);
    dev.write_all(&out)
}

/// The answer to CUSE_INIT (struct cuse_init_out, 72 bytes): the protocol
/// version we speak, the biggest read and write, and "pick any device
/// number"; then the device's name as a string.
fn init_answer(name: &str) -> Vec<u8> {
    let mut out = Vec::new();
    for v in [7u32, 45, 0, 0, 4096, 4096, 0, 0] {
        // major, minor, unused, flags, max_read, max_write, dev_major, dev_minor
        out.extend_from_slice(&v.to_ne_bytes());
    }
    out.extend_from_slice(&[0u8; 40]); // room for later versions
    out.extend_from_slice(format!("DEVNAME={name}\0").as_bytes());
    out
}

/// A device being served: /dev/cuse, the device, and every open of it.
struct Server<'a> {
    dev: File,
    device: &'a mut dyn Device,
    opened: HashMap<u64, Opened>,
    next_handle: u64,
}

impl Server<'_> {
    /// CUSE_INIT (struct cuse_init_in: major, minor, ...): the kernel's
    /// first request. The answer makes the device file.
    fn init(&mut self, ticket: u64, body: &[u8]) -> io::Result<()> {
        let (major, minor) = (u32::from_ne_bytes(get(body, 0)), u32::from_ne_bytes(get(body, 4)));
        println!("khidki: INIT ticket {ticket}, the kernel speaks version {major}.{minor}");
        reply(&mut self.dev, ticket, 0, &init_answer(self.device.name()))?;
        println!("khidki: READY /dev/{}", self.device.name());
        Ok(())
    }

    /// OPEN: a new handle with its own position; struct fuse_open_out is
    /// the handle, flags, and a number we leave at 0.
    fn open(&mut self, ticket: u64) -> io::Result<()> {
        let handle = self.next_handle;
        self.next_handle += 1;
        self.opened.insert(handle, Opened { contents: None, at: 0 });
        println!("khidki: OPEN ticket {ticket}, handle {handle}");
        let answer = [handle.to_ne_bytes(), [0u8; 8]].concat();
        reply(&mut self.dev, ticket, 0, &answer)
    }

    /// READ (struct fuse_read_in: handle, position, always 0 here, size):
    /// the next part of this open's contents.
    fn read(&mut self, ticket: u64, body: &[u8]) -> io::Result<()> {
        let (handle, size) = (u64::from_ne_bytes(get(body, 0)), u32::from_ne_bytes(get(body, 16)));
        let o = self.opened.get_mut(&handle).expect("a handle from OPEN");
        let contents = o.contents.get_or_insert_with(|| self.device.contents());
        let part = &contents[o.at..(o.at + size as usize).min(contents.len())];
        o.at += part.len();
        let what = if part.is_empty() {
            "end of file".to_string()
        } else {
            format!("{:?}", String::from_utf8_lossy(part))
        };
        println!("khidki: READ {size} bytes, ticket {ticket}, handle {handle}: {what}");
        reply(&mut self.dev, ticket, 0, part)
    }

    /// WRITE (struct fuse_write_in, 40 bytes: handle, position, size, ...;
    /// then the data). The answer is how many bytes were taken.
    fn write(&mut self, ticket: u64, body: &[u8]) -> io::Result<()> {
        let size = u32::from_ne_bytes(get(body, 16));
        let data = &body[40..40 + size as usize];
        let result = self.device.write(data);
        let what = result.clone().unwrap_or_else(|_| "refused".to_string());
        println!("khidki: WRITE {size} bytes, ticket {ticket}: {:?}, {what}", String::from_utf8_lossy(data));
        match result {
            Ok(_) => reply(&mut self.dev, ticket, 0, &[&size.to_ne_bytes()[..], &[0u8; 4]].concat()),
            Err(error) => reply(&mut self.dev, ticket, error, &[]),
        }
    }

    /// IOCTL (struct fuse_ioctl_in: handle, flags, request, ...): our
    /// devices have none, so every request gets ENOTTY.
    fn ioctl(&mut self, ticket: u64, body: &[u8]) -> io::Result<()> {
        let request = u32::from_ne_bytes(get(body, 12));
        println!("khidki: IOCTL ticket {ticket}, request {request} ({request:#x}): not this kind of device");
        reply(&mut self.dev, ticket, ENOTTY, &[])
    }

    /// RELEASE: the last close of an open; forget its position.
    fn release(&mut self, ticket: u64, body: &[u8]) -> io::Result<()> {
        let handle = u64::from_ne_bytes(get(body, 0));
        self.opened.remove(&handle);
        println!("khidki: RELEASE ticket {ticket}, handle {handle}");
        reply(&mut self.dev, ticket, 0, &[])
    }
}

/// `khidki dice`, `khidki upper`: make the device, then answer its
/// requests one by one, until khidki is stopped.
pub fn serve(device: &mut dyn Device) -> io::Result<()> {
    let dev = OpenOptions::new().read(true).write(true).open("/dev/cuse").map_err(context("/dev/cuse"))?;
    let mut s = Server { dev, device, opened: HashMap::new(), next_handle: 1 };
    let mut buf = vec![0u8; 8192];
    loop {
        let n = s.dev.read(&mut buf)?; // one read is one whole request
        // The 40-byte header: length, opcode, ticket (unique), node, uid, gid, pid.
        let (opcode, ticket) = (u32::from_ne_bytes(get(&buf, 4)), u64::from_ne_bytes(get(&buf, 8)));
        let body = &buf[40..n];
        match opcode {
            CUSE_INIT => s.init(ticket, body)?,
            OPEN => s.open(ticket)?,
            READ => s.read(ticket, body)?,
            WRITE => s.write(ticket, body)?,
            RELEASE => s.release(ticket, body)?,
            FLUSH => reply(&mut s.dev, ticket, 0, &[])?,
            IOCTL => s.ioctl(ticket, body)?,
            other => {
                println!("khidki: request {other} not known, ticket {ticket}");
                reply(&mut s.dev, ticket, ENOSYS, &[])?;
            }
        }
    }
}
