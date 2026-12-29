//! A small world for an agent: three windows around one program. Its file
//! calls go to the referee (chapter 6); its network is a card, tun0, in a
//! network of its own, where khidki is the whole internet (chapter 3); and
//! its disk, if it has one, is a throwaway copy (chapter 8, set up before).
//! Building the world needs root; before the agent starts, khidki gives
//! root up and runs as the user who started it.
use crate::net::{ME, attach, checksum, dotted, ip_header, kind};
use crate::referee::{Counts, Referee};
use crate::sys::{
    c_path, check, context, get, geteuid, mount, prctl, setgroups, setresgid, setresuid, unshare,
};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

const CLONE_NEWNS: i32 = 0x0002_0000; // a view of the mounts of our own
const CLONE_NEWNET: i32 = 0x4000_0000; // a network of our own
const MS_BIND: u64 = 0x1000; // mount: show this file at that path too
const MS_REC: u64 = 0x4000;
const MS_PRIVATE: u64 = 1 << 18; // mount: our changes stay ours
const PR_SET_DUMPABLE: i32 = 4;
/// The one name the agent may look up. It leads to 10.0.0.2.
const ALLOWED: &str = "docs.example";
/// What the docs service (UDP port 7 at 10.0.0.2) answers.
const DOCS: &str = "docs: build with cargo build --release\n";

/// How many names and packets the internet refused.
static REFUSED: AtomicUsize = AtomicUsize::new(0);

/// The user who ran `sudo khidki world`: uid, gid (sudo says them) and
/// home folder (from /etc/passwd).
fn sudo_user() -> io::Result<(u32, u32, PathBuf)> {
    let number = |name: &str| std::env::var(name).ok().and_then(|v| v.parse::<u32>().ok());
    let (Some(uid), Some(gid)) = (number("SUDO_UID"), number("SUDO_GID")) else {
        return Err(io::Error::other("start it with sudo: sudo khidki world COMMAND"));
    };
    for line in std::fs::read_to_string("/etc/passwd")?.lines() {
        let fields: Vec<&str> = line.split(':').collect();
        if fields.len() > 5 && fields[2] == uid.to_string() {
            return Ok((uid, gid, PathBuf::from(fields[5])));
        }
    }
    Err(io::Error::other("no home folder found in /etc/passwd"))
}

/// Run `ip` with these words (inside our own network).
fn ip(words: &str) -> io::Result<()> {
    let ok = Command::new("ip").args(words.split(' ')).status()?.success();
    if ok { Ok(()) } else { Err(io::Error::other(format!("ip {words} failed"))) }
}

/// Give khidki a network and a view of mounts of its own. In the network
/// there is only lo and tun0, and every address is reached through tun0;
/// /etc/resolv.conf says "ask 10.0.0.2 for names". Returns tun0.
fn new_world() -> io::Result<File> {
    unsafe {
        check(unshare(CLONE_NEWNET | CLONE_NEWNS)).map_err(context("unshare"))?;
        let none = std::ptr::null();
        let root = c_path(Path::new("/"));
        check(mount(none, root.as_ptr(), none, MS_REC | MS_PRIVATE, none)).map_err(context("mount"))?;
    }
    let resolv = Path::new("/run/khidki-resolv.conf");
    std::fs::write(resolv, "nameserver 10.0.0.2\n")?;
    let target = c_path(Path::new("/etc/resolv.conf"));
    let r = unsafe {
        mount(c_path(resolv).as_ptr(), target.as_ptr(), std::ptr::null(), MS_BIND, std::ptr::null())
    };
    std::fs::remove_file(resolv)?; // the mount keeps the file alive
    check(r).map_err(context("mount /etc/resolv.conf"))?;
    std::fs::write("/proc/sys/net/ipv6/conf/default/disable_ipv6", "1")?; // IPv4 only: less chatter
    let tun = attach("tun0")?;
    ip("link set lo up")?;
    ip("address add 10.0.0.1/24 dev tun0")?;
    ip("link set tun0 up")?;
    ip("route add default dev tun0")?;
    Ok(tun)
}

/// Stop being root: become the user `uid`, group `gid`, with no other
/// groups. Then let that user look into khidki's processes again (the
/// kernel forbids it after a change of user), which the referee needs to
/// take the listener out of its child.
fn become_user(uid: u32, gid: u32) -> io::Result<()> {
    unsafe {
        check(setgroups(0, std::ptr::null()))?;
        check(setresgid(gid, gid, gid))?;
        check(setresuid(uid, uid, uid))?;
        check(prctl(PR_SET_DUMPABLE, 1u64))?;
    }
    Ok(())
}

/// A new IPv4 packet with a UDP payload, from (address, port) to (address, port).
fn udp_packet(from: ([u8; 4], u16), to: ([u8; 4], u16), payload: &[u8]) -> Vec<u8> {
    let len = 20 + 8 + payload.len();
    let mut p = vec![0u8; 20];
    p[0] = 0x45; // IPv4, a header of 5 words of 4 bytes
    p[2..4].copy_from_slice(&(len as u16).to_be_bytes());
    p[8] = 64; // time to live
    p[9] = 17; // UDP
    p[12..16].copy_from_slice(&from.0);
    p[16..20].copy_from_slice(&to.0);
    let sum = checksum(&p);
    p[10..12].copy_from_slice(&sum.to_be_bytes());
    p.extend_from_slice(&from.1.to_be_bytes());
    p.extend_from_slice(&to.1.to_be_bytes());
    p.extend_from_slice(&((8 + payload.len()) as u16).to_be_bytes());
    p.extend_from_slice(&[0, 0]); // no UDP checksum
    p.extend_from_slice(payload);
    p
}

/// The name asked for in a DNS question, and where the question ends.
fn question(dns: &[u8]) -> Option<(String, usize)> {
    let mut at = 12; // after the 12-byte header: labels, each with its length in front
    let mut labels = Vec::new();
    while *dns.get(at)? != 0 {
        let n = dns[at] as usize;
        labels.push(String::from_utf8_lossy(dns.get(at + 1..at + 1 + n)?).into_owned());
        at += 1 + n;
    }
    Some((labels.join("."), at + 5)) // the 0, then type and class (2 bytes each)
}

/// The answer to a DNS question: the allowed name has the address
/// 10.0.0.2; every other name does not exist (NXDOMAIN).
fn dns_answer(dns: &[u8]) -> Option<Vec<u8>> {
    let (name, end) = question(dns)?;
    let asks_ipv4 = u16::from_be_bytes(get(dns, end - 4)) == 1; // type A
    let known = name == ALLOWED;
    if asks_ipv4 {
        let word = if known { "ALLOW" } else { "DENY" };
        println!("khidki net: {word} the name {name}");
        if !known {
            REFUSED.fetch_add(1, Ordering::Relaxed);
        }
    }
    let mut out = dns[..end].to_vec(); // the header and the question, as asked
    let answers = known && asks_ipv4;
    out[2..4].copy_from_slice(&(if known { 0x8180u16 } else { 0x8183 }).to_be_bytes()); // an answer; 3 = no such name
    out[6..12].copy_from_slice(&[0, answers as u8, 0, 0, 0, 0]); // answers, and no other records
    if answers {
        // The name (a pointer to the question's), type A, class IN, 60 s, 4 bytes, the address.
        out.extend_from_slice(&[0xc0, 12, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend_from_slice(&ME);
    }
    Some(out)
}

/// The agent's whole internet: names (DNS, port 53) and the docs service
/// (port 7) at 10.0.0.2. Every other packet is dropped, and said so.
fn internet(mut tun: File) -> io::Result<()> {
    let mut buf = [0u8; 2048];
    loop {
        let n = tun.read(&mut buf)?;
        let pkt = &buf[..n];
        let Some(ip) = ip_header(pkt) else { continue }; // IPv6 is off; nothing to do
        let udp = &pkt[ip.size..];
        let to_port = if ip.proto == 17 { u16::from_be_bytes(get(udp, 2)) } else { 0 };
        let from = (ip.src, u16::from_be_bytes(get(udp, 0)));
        let answer = match (ip.dst == ME, to_port) {
            (true, 53) => dns_answer(&udp[8..]),
            (true, 7) => {
                println!("khidki net: ALLOW {} bytes to {ALLOWED} port 7", udp.len() - 8);
                Some(DOCS.as_bytes().to_vec())
            }
            _ => {
                println!("khidki net: DROP {}, {n} bytes", kind(pkt));
                REFUSED.fetch_add(1, Ordering::Relaxed);
                None
            }
        };
        if let Some(payload) = answer {
            tun.write_all(&udp_packet((ME, to_port), from, &payload))?;
        }
    }
}

/// `sudo khidki world COMMAND`: build the world, become the user again,
/// and run COMMAND in it, in ~/agent, under the referee.
pub fn world(command: &[String]) -> io::Result<()> {
    if unsafe { geteuid() } != 0 || command.is_empty() {
        return Err(io::Error::other("usage: sudo khidki world COMMAND"));
    }
    let (uid, gid, home) = sudo_user()?;
    let tun = new_world()?;
    become_user(uid, gid)?;
    println!("khidki world: READY files: only ~/agent; network: only {ALLOWED} ({})", dotted(ME));
    std::thread::spawn(move || internet(tun));
    let counts = Arc::new(Counts::default());
    let referee = Referee {
        home: home.clone(),
        safe: true,
        quiet: false,
        name: "khidki referee",
        counts: counts.clone(),
    };
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]).env("HOME", &home).current_dir(home.join("agent"));
    let status = referee.run(cmd)?;
    io::stdout().flush()?;
    let files = counts.refused.load(Ordering::Relaxed);
    let net = REFUSED.load(Ordering::Relaxed);
    println!(
        "khidki world: DONE {} ended, {status}; refused: file calls {files}, names and packets {net}",
        command[0]
    );
    Ok(())
}
