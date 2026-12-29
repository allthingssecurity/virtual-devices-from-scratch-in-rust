//! io_uring: two rings of slots, shared between khidki and the kernel. In
//! the request ring khidki writes what it wants done, many requests at
//! once; one system call (io_uring_enter) hands them all over; the kernel
//! writes each answer into the answer ring, where khidki picks it up.
//! Here it is set up by hand: one system call to make the rings, three
//! mappings to see them. ublk (ublk.rs) uses the same rings.
use crate::sys::{check, context, mmap, put, syscall};
use std::fs::File;
use std::io;
use std::os::fd::AsRawFd;
use std::sync::atomic::{AtomicU32, Ordering};

const SYS_IO_URING_SETUP: i64 = 425; // the same number on arm64 and x86-64
const SYS_IO_URING_ENTER: i64 = 426;
const IORING_SETUP_SQE128: u32 = 1 << 10; // slots of 128 bytes: room for ublk's commands
const IORING_ENTER_GETEVENTS: u32 = 1; // ... and wait for answers
const IORING_OP_READ: u8 = 22;
pub const IORING_OP_URING_CMD: u8 = 46; // a command for a device (ublk)
/// The size of one request slot.
pub const SQE: usize = 128;

// Where things are in struct io_uring_params (120 bytes), counted in
// 4-byte words. The kernel fills in the sizes and the offsets: where in
// the mapped rings each part is.
const SQ_ENTRIES: usize = 0;
const CQ_ENTRIES: usize = 1;
const FLAGS: usize = 2;
const SQ_TAIL: usize = 11; // our place in the request ring (the kernel's, SQ_HEAD, is word 10)
const SQ_MASK: usize = 12;
const SQ_ARRAY: usize = 16;
const CQ_HEAD: usize = 20; // our place in the answer ring
const CQ_TAIL: usize = 21; // the kernel's
const CQ_MASK: usize = 22;
const CQ_CQES: usize = 25;

/// One io_uring: the request ring, its slots, the answer ring.
pub struct Ring {
    fd: i32,
    sq: *mut u8,
    sqes: *mut u8,
    cq: *mut u8,
    p: [u32; 30],
    sq_mask: u32,
    cq_mask: u32,
    pub enters: usize, // how many io_uring_enter system calls so far
}

// The rings are only memory that the kernel shares with us: a Ring may
// move to another thread.
unsafe impl Send for Ring {}

/// Map `len` bytes of the ring at `offset` into our memory.
fn map(fd: i32, len: usize, offset: i64) -> io::Result<*mut u8> {
    let m = unsafe { mmap(std::ptr::null_mut(), len, 3, 0x8001, fd, offset) }; // read, write; shared, populate
    if m as isize == -1 { Err(io::Error::last_os_error()) } else { Ok(m) }
}

impl Ring {
    /// Make an io_uring with room for `entries` requests.
    pub fn new(entries: u32) -> io::Result<Ring> {
        let mut p = [0u32; 30];
        p[FLAGS] = IORING_SETUP_SQE128;
        let fd = unsafe { syscall(SYS_IO_URING_SETUP, entries, p.as_mut_ptr()) };
        let fd = check(fd).map_err(context("io_uring_setup"))? as i32;
        let sq = map(fd, (p[SQ_ARRAY] + p[SQ_ENTRIES] * 4) as usize, 0)?;
        let sqes = map(fd, p[SQ_ENTRIES] as usize * SQE, 0x1000_0000)?;
        let cq = map(fd, (p[CQ_CQES] + p[CQ_ENTRIES] * 16) as usize, 0x800_0000)?;
        // The masks are in the rings; p only says where (the offsets).
        let sq_mask = unsafe { *(sq.add(p[SQ_MASK] as usize) as *const u32) };
        let cq_mask = unsafe { *(cq.add(p[CQ_MASK] as usize) as *const u32) };
        Ok(Ring { fd, sq, sqes, cq, p, sq_mask, cq_mask, enters: 0 })
    }

    /// The 4-byte counter at `offset` in a ring, shared with the kernel.
    fn counter(&self, ring: *mut u8, offset: u32) -> &AtomicU32 {
        unsafe { &*(ring.add(offset as usize) as *const AtomicU32) }
    }

    /// Write one request into the next free slot. The kernel sees it at
    /// the next io_uring_enter.
    pub fn push(&self, sqe: &[u8; SQE]) {
        let tail = self.counter(self.sq, self.p[SQ_TAIL]).load(Ordering::Relaxed);
        let slot = tail & self.sq_mask;
        unsafe {
            std::ptr::copy_nonoverlapping(sqe.as_ptr(), self.sqes.add(slot as usize * SQE), SQE);
            *(self.sq.add((self.p[SQ_ARRAY] + slot * 4) as usize) as *mut u32) = slot;
        }
        self.counter(self.sq, self.p[SQ_TAIL]).store(tail + 1, Ordering::Release);
    }

    /// One system call: hand over `submit` new requests, and wait until
    /// at least `wait` answers are there.
    pub fn enter(&mut self, submit: u32, wait: u32) -> io::Result<()> {
        self.enters += 1;
        let flags = if wait > 0 { IORING_ENTER_GETEVENTS } else { 0 };
        let r = unsafe { syscall(SYS_IO_URING_ENTER, self.fd, submit, wait, flags, 0usize, 0usize) };
        check(r).map(|_| ())
    }

    /// Take the next answer, if there is one: the request's own number
    /// (user_data) and its result.
    pub fn pop(&self) -> Option<(u64, i32)> {
        let head = self.counter(self.cq, self.p[CQ_HEAD]).load(Ordering::Relaxed);
        if head == self.counter(self.cq, self.p[CQ_TAIL]).load(Ordering::Acquire) {
            return None;
        }
        // struct io_uring_cqe, 16 bytes: user_data, result, flags.
        let cqe = unsafe { self.cq.add((self.p[CQ_CQES] + (head & self.cq_mask) * 16) as usize) };
        let answer = unsafe { (*(cqe as *const u64), *(cqe.add(8) as *const i32)) };
        self.counter(self.cq, self.p[CQ_HEAD]).store(head + 1, Ordering::Release);
        Some(answer)
    }
}

/// A request to read `len` bytes at `at` from `fd` into `buf`. Slot
/// layout (struct io_uring_sqe): opcode at 0, fd at 4, position at 8,
/// buffer address at 16, length at 24, our number at 32.
fn read_request(fd: i32, buf: &mut [u8], at: u64, number: u64) -> [u8; SQE] {
    let mut sqe = [0u8; SQE];
    sqe[0] = IORING_OP_READ;
    put(&mut sqe, 4, fd.to_ne_bytes());
    put(&mut sqe, 8, at.to_ne_bytes());
    put(&mut sqe, 16, (buf.as_mut_ptr() as u64).to_ne_bytes());
    put(&mut sqe, 24, (buf.len() as u32).to_ne_bytes());
    put(&mut sqe, 32, number.to_ne_bytes());
    sqe
}

/// `khidki uring FILE`: read the first four blocks of FILE with four
/// requests and one system call, then pick up the four answers.
pub fn four_reads(path: &str) -> io::Result<()> {
    let file = File::open(path).map_err(context(path))?;
    let mut ring = Ring::new(4)?;
    let mut bufs = vec![vec![0u8; 4096]; 4];
    for (n, buf) in bufs.iter_mut().enumerate() {
        ring.push(&read_request(file.as_raw_fd(), buf, n as u64 * 4096, n as u64));
        println!("khidki: REQUEST {n}: read 4096 bytes at {}", n * 4096);
    }
    ring.enter(4, 4)?;
    println!("khidki: ENTER 4 requests handed over, 4 answers waited for, in 1 system call");
    while let Some((n, result)) = ring.pop() {
        let text = String::from_utf8_lossy(&bufs[n as usize][..40]).lines().next().unwrap_or("").to_string();
        println!("khidki: ANSWER {n}: {result} bytes, {text:?}");
    }
    Ok(())
}
