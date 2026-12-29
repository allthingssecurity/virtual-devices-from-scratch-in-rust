//! The network card window (TUN). khidki opens /dev/net/tun and attaches to
//! a network card, tun0. Every packet the kernel sends out on that card
//! comes to khidki as bytes, one read per packet; every packet khidki writes
//! goes into the kernel as if it had come in on the card.
use crate::sys::{check, context, get, ioctl};
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::os::fd::AsRawFd;

const TUNSETIFF: u64 = 0x4004_54ca; // ioctl: attach this file to a network card
const IFF_TUN: u16 = 0x0001; // packets start with the IP header (no Ethernet)
const IFF_NO_PI: u16 = 0x1000; // no 4 bytes of "packet information" in front

/// The computer that exists only inside khidki.
pub const ME: [u8; 4] = [10, 0, 0, 2];

/// Attach to the network card `name`. If it does not exist yet, the kernel
/// makes it, which needs root; `ip tuntap add` makes one for a user.
pub fn attach(name: &str) -> io::Result<File> {
    let tun =
        OpenOptions::new().read(true).write(true).open("/dev/net/tun").map_err(context("/dev/net/tun"))?;
    // struct ifreq: the card's name (16 bytes), then the flags, 40 bytes in all.
    let mut ifreq = [0u8; 40];
    ifreq[..name.len()].copy_from_slice(name.as_bytes());
    ifreq[16..18].copy_from_slice(&(IFF_TUN | IFF_NO_PI).to_ne_bytes());
    unsafe { check(ioctl(tun.as_raw_fd(), TUNSETIFF, ifreq.as_mut_ptr())).map_err(context(name))? };
    Ok(tun)
}

/// The parts of an IPv4 header that khidki looks at.
pub struct Ip {
    pub size: usize,  // the header's length in bytes; the rest is the payload
    pub proto: u8,    // what the payload is: 1 ICMP (ping), 2 IGMP, 17 UDP
    pub src: [u8; 4], // from
    pub dst: [u8; 4], // to
}

/// Read the IPv4 header at the start of a packet; None if it is not IPv4.
pub fn ip_header(pkt: &[u8]) -> Option<Ip> {
    if pkt.len() < 20 || pkt[0] >> 4 != 4 {
        return None;
    }
    Some(Ip { size: (pkt[0] & 0x0f) as usize * 4, proto: pkt[9], src: get(pkt, 12), dst: get(pkt, 16) })
}

/// An address as people write it: 10.0.0.2.
pub fn dotted(a: [u8; 4]) -> String {
    format!("{}.{}.{}.{}", a[0], a[1], a[2], a[3])
}

/// The internet checksum (RFC 1071): add the bytes up as 16-bit numbers,
/// fold the carries back in, and turn every bit over.
pub fn checksum(data: &[u8]) -> u16 {
    let mut sum: u32 = 0;
    for pair in data.chunks(2) {
        sum += u16::from_be_bytes([pair[0], *pair.get(1).unwrap_or(&0)]) as u32;
    }
    while sum > 0xffff {
        sum = (sum & 0xffff) + (sum >> 16);
    }
    !(sum as u16)
}

/// Turn a packet around: from becomes to. The IP checksum stays right,
/// because it is a sum, and swapping two numbers does not change a sum.
pub fn swap_addresses(pkt: &mut [u8]) {
    let (src, dst) = pkt[12..20].split_at_mut(4);
    src.swap_with_slice(dst);
}

/// A ping (ICMP echo request, type 8) becomes its answer (echo reply, type 0).
fn answer_ping(pkt: &mut [u8], ip: &Ip) -> String {
    let icmp = &mut pkt[ip.size..];
    let seq = u16::from_be_bytes(get(icmp, 6));
    icmp[0] = 0; // echo reply
    icmp[2..4].copy_from_slice(&[0, 0]); // the checksum is counted with itself as 0
    let sum = checksum(icmp);
    icmp[2..4].copy_from_slice(&sum.to_be_bytes());
    swap_addresses(pkt);
    format!("khidki: PING from {}, seq {seq}, answered", dotted(ip.src))
}

/// A UDP packet goes back where it came from, ports swapped. Checksum 0
/// means "none", which IPv4 allows.
fn answer_udp(pkt: &mut [u8], ip: &Ip) -> String {
    let udp = &mut pkt[ip.size..];
    let (from, to) = udp[0..4].split_at_mut(2);
    from.swap_with_slice(to);
    udp[6..8].copy_from_slice(&[0, 0]);
    let text = String::from_utf8_lossy(&udp[8..]).trim_end().to_string();
    let line = format!("khidki: UDP {} bytes from {}, {text:?}, echoed", udp.len() - 8, dotted(ip.src));
    swap_addresses(pkt);
    line
}

/// What kind of packet this is, in a few words, for the packets khidki
/// leaves alone.
pub fn kind(pkt: &[u8]) -> String {
    match ip_header(pkt) {
        None if pkt[0] >> 4 == 6 => "IPv6 packet".to_string(),
        None => "packet that is not IP".to_string(),
        Some(ip) => {
            let what = match ip.proto {
                1 => "ICMP packet".to_string(),
                2 => "IGMP packet".to_string(),
                17 => format!("UDP packet for port {}", u16::from_be_bytes(get(pkt, ip.size + 2))),
                p => format!("protocol {p} packet"),
            };
            format!("{what} to {}", dotted(ip.dst))
        }
    }
}

/// `khidki net CARD`: be the computer 10.0.0.2 behind the card. Answer
/// ping, and send UDP packets back; leave everything else alone.
pub fn net(card: &str, chatter: bool) -> io::Result<()> {
    let mut tun = attach(card)?;
    println!("khidki: READY on {card}, as {}", dotted(ME));
    let mut buf = [0u8; 2048];
    let mut seen = Vec::new(); // the kinds of packets skipped so far
    loop {
        let n = tun.read(&mut buf)?; // one read is one whole packet
        let pkt = &mut buf[..n];
        let answer = match ip_header(pkt) {
            Some(ip) if ip.dst == ME && ip.proto == 1 && pkt[ip.size] == 8 => Some(answer_ping(pkt, &ip)),
            Some(ip) if ip.dst == ME && ip.proto == 17 => Some(answer_udp(pkt, &ip)),
            _ => None,
        };
        match answer {
            Some(line) => {
                println!("{line}");
                tun.write_all(pkt)?; // one write is one whole packet
            }
            None if chatter && !seen.contains(&kind(pkt)) => {
                println!("khidki: SKIP {}, {} bytes (more of this kind are not shown)", kind(pkt), n);
                seen.push(kind(pkt));
            }
            None => {}
        }
    }
}
