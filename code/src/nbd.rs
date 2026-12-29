//! The old disk window (NBD, the network block device). The kernel's
//! /dev/nbd0 is a disk whose blocks live somewhere else: every read and
//! write of it becomes a request on a network connection, and a server
//! answers. khidki is that server, on this machine, and needs no root;
//! `nbd-client` (root) connects the kernel's /dev/nbd0 to it.
use crate::disk::{CowDisk, Disk, RamDisk, Requests};
use crate::sys::{check, get, recv};
use std::io::{self, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::os::fd::AsRawFd;

const PORT: u16 = 10809; // NBD's usual port
const OPTION_REPLY_MAGIC: u64 = 0x0003_e889_0455_65a9;
const REQUEST_MAGIC: u32 = 0x2560_9513;
const REPLY_MAGIC: u32 = 0x6744_6698;
const OPT_EXPORT_NAME: u32 = 1;
const OPT_ABORT: u32 = 2;
const OPT_GO: u32 = 7;
const REP_ACK: u32 = 1;
const REP_INFO: u32 = 3;
const REP_ERR_UNSUP: u32 = 0x8000_0001;
const DISK_FLAGS: u16 = 1 | 4; // "flags follow" and "send me FLUSH"
// The kinds of request.
const CMD_READ: u16 = 0;
const CMD_WRITE: u16 = 1;
const CMD_DISC: u16 = 2; // the client is leaving
const CMD_FLUSH: u16 = 3;
const EINVAL: u32 = 22;
const MSG_WAITALL: i32 = 0x100;

/// The connection, counting the system calls made on it. Each read waits
/// for all the bytes asked for (MSG_WAITALL), so one read is one call.
struct Socket {
    stream: TcpStream,
    calls: usize,
}

impl Read for Socket {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        let n = unsafe { recv(self.stream.as_raw_fd(), buf.as_mut_ptr(), buf.len(), MSG_WAITALL) };
        Ok(check(n)? as usize)
    }
}

impl Write for Socket {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        self.stream.write(buf)
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// An answer to one option of the handshake: a magic number, which option,
/// what kind of answer, its length, and the answer.
fn option_reply(s: &mut Socket, option: u32, kind: u32, data: &[u8]) -> io::Result<()> {
    let mut out = OPTION_REPLY_MAGIC.to_be_bytes().to_vec();
    out.extend_from_slice(&option.to_be_bytes());
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(data);
    s.write_all(&out)
}

/// Read one option the client asks for ("IHAVEOPT", the option, the
/// length of its data, the data). The data (an export name) is not used.
fn read_option(s: &mut Socket) -> io::Result<u32> {
    let mut head = [0u8; 16];
    s.read_exact(&mut head)?;
    let mut data = vec![0u8; u32::from_be_bytes(get(&head, 12)) as usize];
    s.read_exact(&mut data)?;
    Ok(u32::from_be_bytes(get(&head, 8)))
}

/// The handshake ("fixed newstyle"): greet the client, then answer its
/// options until it asks for the disk (GO). Numbers on the wire are big-endian.
fn handshake(s: &mut Socket, size: usize) -> io::Result<bool> {
    s.write_all(b"NBDMAGICIHAVEOPT")?;
    s.write_all(&3u16.to_be_bytes())?; // we speak "fixed newstyle", "no zeroes"
    let mut client_flags = [0u8; 4];
    s.read_exact(&mut client_flags)?;
    let mut info = 0u16.to_be_bytes().to_vec(); // NBD_INFO_EXPORT: size and flags
    info.extend_from_slice(&(size as u64).to_be_bytes());
    info.extend_from_slice(&DISK_FLAGS.to_be_bytes());
    loop {
        let option = read_option(s)?;
        match option {
            OPT_GO => {
                option_reply(s, option, REP_INFO, &info)?;
                option_reply(s, option, REP_ACK, &[])?;
                return Ok(true);
            }
            OPT_EXPORT_NAME => {
                s.write_all(&info[2..])?; // the old way: size and flags, no header
                return Ok(true);
            }
            OPT_ABORT => {
                option_reply(s, option, REP_ACK, &[])?;
                return Ok(false);
            }
            _ => option_reply(s, option, REP_ERR_UNSUP, &[])?,
        }
    }
}

/// Read one request (28 bytes): magic, flags, kind, ticket, position, length.
fn read_request(s: &mut Socket) -> io::Result<[u8; 28]> {
    let mut r = [0u8; 28];
    s.read_exact(&mut r)?;
    if u32::from_be_bytes(get(&r, 0)) != REQUEST_MAGIC {
        return Err(io::Error::other("not an NBD request"));
    }
    Ok(r)
}

/// Answer requests until the client says goodbye (DISC). A request is 28
/// bytes: magic, flags, kind, the client's ticket (8 bytes), position,
/// length; a WRITE's data follows it. A reply is 16 bytes: magic, error,
/// the same ticket; a READ's data follows it.
fn requests(s: &mut Socket, disk: &mut dyn Disk, log: &mut Requests) -> io::Result<()> {
    let mut data = vec![0u8; 32 << 20];
    loop {
        let r = read_request(s)?;
        let kind = u16::from_be_bytes(get(&r, 6));
        let at = u64::from_be_bytes(get(&r, 16)) as usize;
        let len = u32::from_be_bytes(get(&r, 24)) as usize;
        let mut reply = REPLY_MAGIC.to_be_bytes().to_vec();
        reply.extend_from_slice(&0u32.to_be_bytes()); // no error
        reply.extend_from_slice(&r[8..16]); // the ticket
        match kind {
            CMD_READ => {
                log.note("READ", len, at);
                disk.read(at, &mut data[..len])?;
                reply.extend_from_slice(&data[..len]);
            }
            CMD_WRITE => {
                log.note("WRITE", len, at);
                s.read_exact(&mut data[..len])?;
                disk.write(at, &data[..len])?;
            }
            CMD_FLUSH => log.note("FLUSH", 0, 0), // nothing to do: memory has no cache
            CMD_DISC => return Ok(()),
            _ => reply[4..8].copy_from_slice(&EINVAL.to_be_bytes()),
        }
        s.write_all(&reply)?;
    }
}

/// `khidki nbd [--cow IMAGE]`: serve a disk on 127.0.0.1 port 10809, to
/// one client after another, until khidki is stopped.
pub fn serve(cow: Option<&str>) -> io::Result<()> {
    let mut disk: Box<dyn Disk> = match cow {
        Some(image) => Box::new(CowDisk::open(image)?),
        None => Box::new(RamDisk::new()),
    };
    let listener = TcpListener::bind(("127.0.0.1", PORT))?;
    println!("khidki: READY a {} MiB disk on 127.0.0.1 port {PORT}", disk.size() >> 20);
    for stream in listener.incoming() {
        let mut s = Socket { stream: stream?, calls: 0 };
        if !handshake(&mut s, disk.size())? {
            continue;
        }
        println!("khidki: CONNECTED");
        s.calls = 0; // count from here: the requests, not the handshake
        let mut log = Requests::default();
        requests(&mut s, disk.as_mut(), &mut log)?;
        log.calls = s.calls;
        println!("khidki: DONE {}", log.summary());
        if !disk.report().is_empty() {
            println!("{}", disk.report());
        }
    }
    Ok(())
}
