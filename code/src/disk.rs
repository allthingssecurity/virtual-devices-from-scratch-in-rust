//! A disk, the way khidki keeps it: a row of bytes, numbered from 0, read
//! and written in pieces. The NBD server (chapter 8) and the ublk server
//! (chapter 9) both serve a Disk, and print the same lines about it.
use crate::sys::context;
use std::collections::HashMap;
use std::fs::File;
use std::io;
use std::os::unix::fs::FileExt;

/// The size of khidki's disks: 64 MiB.
pub const SIZE: usize = 64 << 20;
/// A block, the piece a filesystem reads and writes: 4096 bytes.
pub const BLOCK: usize = 4096;

/// What a disk can do: say how big it is, read and write at a position.
pub trait Disk {
    fn size(&self) -> usize;
    fn read(&mut self, at: usize, into: &mut [u8]) -> io::Result<()>;
    fn write(&mut self, at: usize, data: &[u8]) -> io::Result<()>;
    /// A line about the disk for the end of the printout.
    fn report(&self) -> String {
        String::new()
    }
}

/// A disk in memory: gone when khidki stops.
pub struct RamDisk {
    bytes: Vec<u8>,
}

impl RamDisk {
    pub fn new() -> RamDisk {
        RamDisk { bytes: vec![0; SIZE] }
    }
}

impl Disk for RamDisk {
    fn size(&self) -> usize {
        self.bytes.len()
    }
    fn read(&mut self, at: usize, into: &mut [u8]) -> io::Result<()> {
        into.copy_from_slice(&self.bytes[at..at + into.len()]);
        Ok(())
    }
    fn write(&mut self, at: usize, data: &[u8]) -> io::Result<()> {
        self.bytes[at..at + data.len()].copy_from_slice(data);
        Ok(())
    }
}

/// A copy-on-write disk: reads come from a file (the image) that is never
/// written; the first write to a block copies that block into memory, and
/// from then on the copy is read and written instead.
pub struct CowDisk {
    image: File,
    size: usize,
    copy: HashMap<usize, Vec<u8>>, // block number -> its new contents
}

impl CowDisk {
    pub fn open(path: &str) -> io::Result<CowDisk> {
        let image = File::open(path).map_err(context(path))?; // read-only
        let size = image.metadata()?.len() as usize;
        Ok(CowDisk { image, size, copy: HashMap::new() })
    }

    /// Block `b` as the disk sees it now: the copy if there is one, else the image's.
    fn block(&self, b: usize) -> io::Result<Vec<u8>> {
        if let Some(copy) = self.copy.get(&b) {
            return Ok(copy.clone());
        }
        let mut bytes = vec![0; BLOCK];
        self.image.read_exact_at(&mut bytes, (b * BLOCK) as u64)?;
        Ok(bytes)
    }
}

impl Disk for CowDisk {
    fn size(&self) -> usize {
        self.size
    }
    fn read(&mut self, at: usize, into: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < into.len() {
            let (b, inside) = ((at + done) / BLOCK, (at + done) % BLOCK);
            let n = (BLOCK - inside).min(into.len() - done);
            into[done..done + n].copy_from_slice(&self.block(b)?[inside..inside + n]);
            done += n;
        }
        Ok(())
    }
    fn write(&mut self, at: usize, data: &[u8]) -> io::Result<()> {
        let mut done = 0;
        while done < data.len() {
            let (b, inside) = ((at + done) / BLOCK, (at + done) % BLOCK);
            let n = (BLOCK - inside).min(data.len() - done);
            let mut bytes = self.block(b)?; // the first write to b copies it
            bytes[inside..inside + n].copy_from_slice(&data[done..done + n]);
            self.copy.insert(b, bytes);
            done += n;
        }
        Ok(())
    }
    fn report(&self) -> String {
        let n = self.copy.len();
        format!(
            "khidki: COPY {n} blocks ({} KiB) changed, kept in memory; the image was not written",
            n * BLOCK / 1024
        )
    }
}

/// What the kernel asked of a disk, counted, and the first few requests
/// printed, in the same words for NBD and for ublk.
#[derive(Default)]
pub struct Requests {
    pub reads: usize,
    pub writes: usize,
    pub flushes: usize,
    pub bytes_read: usize,
    pub bytes_written: usize,
    pub calls: usize, // system calls khidki made to receive and answer them
    pub shown: usize,
}

/// How many requests are printed one by one; the rest are only counted.
const SHOW: usize = 4;

impl Requests {
    /// Count one request, and print it if it is one of the first few.
    pub fn note(&mut self, word: &str, len: usize, at: usize) {
        match word {
            "READ" => {
                self.reads += 1;
                self.bytes_read += len;
            }
            "WRITE" => {
                self.writes += 1;
                self.bytes_written += len;
            }
            _ => self.flushes += 1,
        }
        if self.shown < SHOW {
            match word {
                "FLUSH" => println!("khidki: FLUSH"),
                _ => println!("khidki: {word} {len} bytes at {at}"),
            }
            self.shown += 1;
            if self.shown == SHOW {
                println!("khidki: (more requests are counted, not shown)");
            }
        }
    }

    /// The counts, as one line.
    pub fn summary(&self) -> String {
        let kib = |b: usize| b / 1024;
        format!(
            "{} reads ({} KiB), {} writes ({} KiB), {} flushes, {} system calls",
            self.reads,
            kib(self.bytes_read),
            self.writes,
            kib(self.bytes_written),
            self.flushes,
            self.calls
        )
    }
}
