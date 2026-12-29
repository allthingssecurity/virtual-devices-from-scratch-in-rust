//! The fast disk window (ublk). khidki asks /dev/ublk-control for a new
//! disk; the kernel makes /dev/ublkcN for khidki and, once khidki is ready,
//! the disk /dev/ublkbN for everyone else. Block requests come to khidki
//! through io_uring: for each slot ("tag") of the queue, khidki leaves a
//! FETCH command waiting; when a request comes, that command's answer
//! says "tag 5 has work"; khidki does the work and sends COMMIT_AND_FETCH,
//! which gives the result and waits for the next request, in one go.
use crate::disk::{Disk, RamDisk, Requests, SIZE};
use crate::sys::{SigSet, context, get, mmap, munmap, pthread_sigmask, put, sigaddset, sigemptyset, sigwait};
use crate::uring::{IORING_OP_URING_CMD, Ring, SQE};
use std::fs::{File, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::Duration;

// ublk's commands (linux/ublk_cmd.h, the ioctl-style numbers UBLK_U_*).
const ADD_DEV: u32 = 0xc020_7504;
const DEL_DEV: u32 = 0xc020_7505;
const START_DEV: u32 = 0xc020_7506;
const STOP_DEV: u32 = 0xc020_7507;
const SET_PARAMS: u32 = 0xc020_7508;
const FETCH_REQ: u32 = 0xc010_7520;
const COMMIT_AND_FETCH_REQ: u32 = 0xc010_7521;
const UBLK_F_CMD_IOCTL_ENCODE: u64 = 1 << 6; // "I use the ioctl-style numbers"

const DEPTH: usize = 32; // tags: requests that can be in flight at once
const BUF: usize = 128 * 1024; // the biggest request, in bytes
const SECTOR: usize = 512; // ublk counts in sectors of 512 bytes
const ENODEV: i32 = 19;
const SIGINT: i32 = 2;
const SIGUSR1: i32 = 10;
const SIGTERM: i32 = 15;

/// What the queue thread counts, shared with the main thread.
type Counts = Arc<Mutex<Requests>>;

/// One URING_CMD request slot: the command `op` for the file `fd`, our
/// number for it, and the command's own bytes at position 48.
fn uring_cmd(fd: i32, op: u32, number: u64, cmd: &[u8]) -> [u8; SQE] {
    let mut sqe = [0u8; SQE];
    sqe[0] = IORING_OP_URING_CMD;
    put(&mut sqe, 4, fd.to_ne_bytes());
    put(&mut sqe, 8, op.to_ne_bytes());
    put(&mut sqe, 32, number.to_ne_bytes());
    sqe[48..48 + cmd.len()].copy_from_slice(cmd);
    sqe
}

/// A control command to /dev/ublk-control (struct ublksrv_ctrl_cmd, 32
/// bytes: the disk's number, a queue (none), a buffer, one more number).
/// Waits for the answer: 0, or minus an error number.
fn control(ring: &mut Ring, ctl: &File, op: u32, id: u32, buf: &mut [u8], data: u64) -> io::Result<()> {
    let mut cmd = [0u8; 32];
    put(&mut cmd, 0, id.to_ne_bytes());
    put(&mut cmd, 4, u16::MAX.to_ne_bytes());
    put(&mut cmd, 6, (buf.len() as u16).to_ne_bytes());
    put(&mut cmd, 8, (buf.as_mut_ptr() as u64).to_ne_bytes());
    put(&mut cmd, 16, data.to_ne_bytes());
    ring.push(&uring_cmd(ctl.as_raw_fd(), op, 0, &cmd));
    ring.enter(1, 1)?;
    match ring.pop() {
        Some((_, 0)) => Ok(()),
        Some((_, error)) => Err(io::Error::from_raw_os_error(-error)),
        None => Err(io::Error::other("no answer from /dev/ublk-control")),
    }
}

/// ADD_DEV: a new disk with one queue of DEPTH tags. The kernel picks its
/// number and writes it back into struct ublksrv_ctrl_dev_info.
fn add_disk(ring: &mut Ring, ctl: &File) -> io::Result<u32> {
    let mut info = [0u8; 64];
    put(&mut info, 0, 1u16.to_ne_bytes()); // queues
    put(&mut info, 2, (DEPTH as u16).to_ne_bytes()); // tags in the queue
    put(&mut info, 8, (BUF as u32).to_ne_bytes()); // the biggest request
    put(&mut info, 12, u32::MAX.to_ne_bytes()); // the disk's number: "any"
    put(&mut info, 24, UBLK_F_CMD_IOCTL_ENCODE.to_ne_bytes());
    control(ring, ctl, ADD_DEV, u32::MAX, &mut info, 0).map_err(context("ADD_DEV"))?;
    Ok(u32::from_ne_bytes(get(&info, 12)))
}

/// SET_PARAMS: the disk's sizes (struct ublk_params, its "basic" part).
fn set_sizes(ring: &mut Ring, ctl: &File, id: u32, size: usize) -> io::Result<()> {
    let mut params = [0u8; 152];
    put(&mut params, 0, 152u32.to_ne_bytes()); // length of the struct
    put(&mut params, 4, 1u32.to_ne_bytes()); // which parts follow: basic
    put(&mut params, 8, (1u32 << 2).to_ne_bytes()); // UBLK_ATTR_VOLATILE_CACHE: send me FLUSH, as NBD does
    params[12] = 9; // logical block: 2 to the 9 = 512 bytes
    params[13] = 12; // physical block: 4096 bytes
    params[14] = 12; // the best size to use
    params[15] = 9; // the smallest
    put(&mut params, 16, ((BUF / SECTOR) as u32).to_ne_bytes()); // most sectors in one request
    put(&mut params, 24, ((size / SECTOR) as u64).to_ne_bytes()); // the disk's size in sectors
    control(ring, ctl, SET_PARAMS, id, &mut params, 0).map_err(context("SET_PARAMS"))
}

/// A queue command (struct ublksrv_io_cmd: queue, tag, result, buffer).
fn io_cmd(fd: i32, op: u32, tag: usize, result: i32, buf: &mut [u8]) -> [u8; SQE] {
    let mut cmd = [0u8; 16];
    put(&mut cmd, 2, (tag as u16).to_ne_bytes());
    put(&mut cmd, 4, result.to_ne_bytes());
    put(&mut cmd, 8, (buf.as_mut_ptr() as u64).to_ne_bytes());
    uring_cmd(fd, op, tag as u64, &cmd)
}

/// Do the work of one request, described by the kernel in the 24-byte
/// descriptor of its tag (struct ublksrv_io_desc: kind, flags, sectors,
/// first sector). Returns the bytes done, or minus an error number.
fn work(desc: &[u8], buf: &mut [u8], disk: &mut dyn Disk, log: &mut Requests) -> i32 {
    let kind = desc[0];
    let len = u32::from_ne_bytes(get(desc, 4)) as usize * SECTOR;
    let at = u64::from_ne_bytes(get(desc, 8)) as usize * SECTOR;
    let done = match kind {
        0 => {
            log.note("READ", len, at);
            disk.read(at, &mut buf[..len])
        }
        1 => {
            log.note("WRITE", len, at);
            disk.write(at, &buf[..len])
        }
        2 => {
            log.note("FLUSH", 0, 0);
            Ok(())
        }
        _ => return -95, // EOPNOTSUPP: a kind of request we do not know
    };
    match done {
        Ok(()) => len as i32,
        Err(_) => -5, // EIO
    }
}

/// What a queue works with: /dev/ublkcN, the kernel's descriptors of the
/// requests (one per tag, mapped read only for us), a ring, and one
/// buffer per tag.
struct Queue {
    dev: File,
    descs: *mut u8,
    ring: Ring,
    bufs: Vec<Vec<u8>>,
}

impl Drop for Queue {
    /// The mapping keeps /dev/ublkcN open, and DEL_DEV waits until it is
    /// closed: give it back whenever the queue ends.
    fn drop(&mut self) {
        unsafe { munmap(self.descs, 4096) };
    }
}

/// Open /dev/ublkcN. udev makes the file a moment after ADD_DEV.
fn open_queue_file(id: u32) -> io::Result<File> {
    let path = format!("/dev/ublkc{id}");
    for _ in 0..100 {
        if let Ok(dev) = OpenOptions::new().read(true).write(true).open(&path) {
            return Ok(dev);
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Err(io::Error::other(format!("{path} did not appear")))
}

/// Open the queue and leave one FETCH waiting per tag. A FETCH that
/// worked waits, so it has no answer yet. Any answer now is a failed
/// FETCH, and START_DEV would then wait for ever: that is an error.
fn start_queue(id: u32) -> io::Result<Queue> {
    let dev = open_queue_file(id)?;
    let fd = dev.as_raw_fd();
    let descs = unsafe { mmap(std::ptr::null_mut(), 4096, 1, 0x8001, fd, 0) }; // read only, shared, filled in now
    if descs as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    let mut q = Queue { dev, descs, ring: Ring::new(DEPTH as u32)?, bufs: vec![vec![0u8; BUF]; DEPTH] };
    for (tag, buf) in q.bufs.iter_mut().enumerate() {
        q.ring.push(&io_cmd(fd, FETCH_REQ, tag, 0, buf));
    }
    q.ring.enter(DEPTH as u32, 0)?;
    match q.ring.pop() {
        Some((tag, error)) => {
            Err(io::Error::other(format!("FETCH for tag {tag}: {}", io::Error::from_raw_os_error(-error))))
        }
        None => Ok(q),
    }
}

/// The queue's thread: start the queue, say on `ready` whether every FETCH
/// is waiting (only then may the disk be started), then do requests until
/// the disk is stopped.
fn queue(id: u32, counts: Counts, ready: Sender<io::Result<()>>) -> io::Result<()> {
    let mut q = match start_queue(id) {
        Ok(q) => q,
        Err(error) => {
            let _ = ready.send(Err(error));
            return Ok(());
        }
    };
    let _ = ready.send(Ok(()));
    let (fd, mut disk, mut answers) = (q.dev.as_raw_fd(), RamDisk::new(), 0);
    loop {
        // One system call: hand over the last answer, wait for work. A
        // faster server would take every request that is waiting; khidki
        // takes one at a time, so that its counts are the same every run.
        q.ring.enter(answers, 1)?;
        counts.lock().unwrap().calls += 1;
        let Some((tag, result)) = q.ring.pop() else { continue };
        if result == -ENODEV {
            return Ok(()); // the disk is stopping
        }
        let tag = tag as usize;
        let desc = unsafe { std::slice::from_raw_parts(q.descs.add(tag * 24), 24) };
        let done = work(desc, &mut q.bufs[tag], &mut disk, &mut counts.lock().unwrap());
        q.ring.push(&io_cmd(fd, COMMIT_AND_FETCH_REQ, tag, done, &mut q.bufs[tag]));
        answers = 1;
    }
}

/// Block Ctrl-C, SIGTERM and SIGUSR1 in this thread and in every thread it
/// starts afterwards; the main thread waits for them with sigwait.
fn block_signals() -> SigSet {
    let mut set = SigSet([0; 16]);
    unsafe {
        sigemptyset(&mut set);
        for signal in [SIGINT, SIGTERM, SIGUSR1] {
            sigaddset(&mut set, signal);
        }
        pthread_sigmask(0, &set, std::ptr::null_mut()); // 0: SIG_BLOCK
    }
    set
}

/// Print the counts so far, and start counting again.
fn print_counts(counts: &Counts) {
    let mut c = counts.lock().unwrap();
    println!("khidki: DONE {}", c.summary());
    *c = Requests::default();
}

/// Add a disk and give it its sizes; if that fails, delete it again.
fn new_disk(ring: &mut Ring, ctl: &File) -> io::Result<u32> {
    let id = add_disk(ring, ctl)?;
    println!("khidki: ADDED disk {id}");
    if let Err(e) = set_sizes(ring, ctl, id, SIZE) {
        control(ring, ctl, DEL_DEV, id, &mut [], 0)?;
        return Err(e);
    }
    Ok(id)
}

/// `khidki ublk`: a 64 MiB disk in memory, /dev/ublkb0, until khidki is
/// stopped. SIGUSR1 prints the counts so far (`pkill -USR1 -x khidki`).
pub fn serve() -> io::Result<()> {
    let signals = block_signals();
    let ctl = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/ublk-control")
        .map_err(context("/dev/ublk-control"))?;
    let mut ring = Ring::new(4)?;
    let id = new_disk(&mut ring, &ctl)?;
    let counts: Counts = Arc::default();
    let (ready_tx, ready_rx) = std::sync::mpsc::channel();
    let shared = counts.clone();
    let worker = std::thread::spawn(move || queue(id, shared, ready_tx));
    if let Err(e) = ready_rx.recv().unwrap_or(Err(io::Error::other("the queue thread ended"))) {
        // Leave without START_DEV: closing our files lets the kernel drop the disk.
        return Err(io::Error::other(format!("not starting the disk: {e}")));
    }
    // START_DEV returns only after the kernel has read the new disk's first
    // blocks (its partition table) through us: say READY before it.
    println!("khidki: READY /dev/ublkb{id}, {} MiB", SIZE >> 20);
    control(&mut ring, &ctl, START_DEV, id, &mut [], std::process::id() as u64)
        .map_err(context("START_DEV"))?;
    wait_for_stop(&signals, &counts);
    control(&mut ring, &ctl, STOP_DEV, id, &mut [], 0).map_err(context("STOP_DEV"))?;
    worker.join().unwrap()?;
    print_counts(&counts);
    control(&mut ring, &ctl, DEL_DEV, id, &mut [], 0).map_err(context("DEL_DEV"))?;
    println!("khidki: REMOVED disk {id}");
    Ok(())
}

/// Wait for Ctrl-C or SIGTERM. SIGUSR1 prints the counts so far.
fn wait_for_stop(signals: &SigSet, counts: &Counts) {
    loop {
        let mut signal = 0;
        unsafe { sigwait(signals, &mut signal) };
        if signal != SIGUSR1 {
            return;
        }
        print_counts(counts);
    }
}

/// `khidki ublk --remove N`: stop and delete disk N, left behind by a
/// khidki that was killed.
pub fn remove(id: &str) -> io::Result<()> {
    let id: u32 = id.parse().map_err(|_| io::Error::other("which disk number?"))?;
    let ctl = OpenOptions::new()
        .read(true)
        .write(true)
        .open("/dev/ublk-control")
        .map_err(context("/dev/ublk-control"))?;
    let mut ring = Ring::new(4)?;
    let _ = control(&mut ring, &ctl, STOP_DEV, id, &mut [], 0);
    control(&mut ring, &ctl, DEL_DEV, id, &mut [], 0).map_err(context("DEL_DEV"))?;
    println!("khidki: REMOVED disk {id}");
    Ok(())
}
