//! The memory window (userfaultfd). Memory comes in pages of 4096 bytes,
//! and a page that a program has never touched is not there yet: the
//! first touch is a page fault, which the kernel usually answers with a
//! page of zeros. With a userfaultfd, the kernel stops the touching thread
//! and tells khidki instead; khidki fills the page, and the thread goes on
//! as if the page had always been there. As an ordinary user, khidki may
//! do this for faults from the program's own code ("user mode only").
use crate::sys::{check, context, get, ioctl, mmap, syscall};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(target_arch = "aarch64")]
const SYS_USERFAULTFD: i64 = 282;
#[cfg(target_arch = "x86_64")]
const SYS_USERFAULTFD: i64 = 323;
const UFFD_USER_MODE_ONLY: i64 = 1; // only faults from the program's own code
const O_CLOEXEC: i64 = 0o2000000;
const UFFDIO_API: u64 = 0xc018_aa3f; // ioctl: agree on the version
const UFFDIO_REGISTER: u64 = 0xc020_aa00; // ioctl: watch this range of memory
const UFFDIO_COPY: u64 = 0xc028_aa03; // ioctl: fill a page and wake the waiting thread
const UFFD_EVENT_PAGEFAULT: u8 = 0x12;
const PAGE: usize = 4096;

/// `pages` fresh pages of memory, watched by a new userfaultfd. Returns
/// the userfaultfd and the address of the first page.
fn watched_memory(pages: usize) -> io::Result<(File, usize)> {
    let fd = unsafe { syscall(SYS_USERFAULTFD, O_CLOEXEC | UFFD_USER_MODE_ONLY) };
    let uffd = unsafe { File::from_raw_fd(check(fd).map_err(context("userfaultfd"))? as i32) };
    let mut api = [0xaau64, 0, 0]; // struct uffdio_api: version 0xAA, features, ioctls
    unsafe { check(ioctl(uffd.as_raw_fd(), UFFDIO_API, api.as_mut_ptr()))? };
    // Reserve the pages: readable and writable (3), private and not from a file (0x22).
    let start = unsafe { mmap(std::ptr::null_mut(), pages * PAGE, 3, 0x22, -1, 0) };
    if start as isize == -1 {
        return Err(io::Error::last_os_error());
    }
    // struct uffdio_register: start, length, mode 1 = "missing pages", ioctls (filled in).
    let mut register = [start as u64, (pages * PAGE) as u64, 1, 0];
    unsafe { check(ioctl(uffd.as_raw_fd(), UFFDIO_REGISTER, register.as_mut_ptr()))? };
    Ok((uffd, start as usize))
}

/// Wait for the next page fault, and say which page it is.
fn next_fault(uffd: &mut File, start: usize) -> io::Result<usize> {
    let mut msg = [0u8; 32]; // struct uffd_msg: the event, then the fault's address at 16
    uffd.read_exact(&mut msg)?;
    assert_eq!(msg[0], UFFD_EVENT_PAGEFAULT);
    Ok((u64::from_ne_bytes(get(&msg, 16)) as usize - start) / PAGE)
}

/// Put `bytes` (one page of them) into page `n`, and wake the thread
/// that waits for it.
fn fill(uffd: &File, start: usize, n: usize, bytes: &[u8]) -> io::Result<()> {
    // struct uffdio_copy: where to, from where, how long, mode, result.
    let mut copy = [(start + n * PAGE) as u64, bytes.as_ptr() as u64, PAGE as u64, 0, 0];
    unsafe { check(ioctl(uffd.as_raw_fd(), UFFDIO_COPY, copy.as_mut_ptr()))? };
    Ok(())
}

/// The first line of page `n`: reading it is the program's touch.
fn first_line(start: usize, n: usize) -> String {
    let page = unsafe { std::slice::from_raw_parts((start + n * PAGE) as *const u8, 64) };
    String::from_utf8_lossy(page).lines().next().unwrap_or("").to_string()
}

/// `khidki memory`: four pages; the program touches them in the order
/// 2, 0, 3, 1, 2, and khidki fills each one at its first touch.
pub fn four_pages(kernel_first: bool) -> io::Result<()> {
    let (mut uffd, start) = watched_memory(4)?;
    println!("khidki: READY 4 pages, none filled yet");
    std::thread::spawn(move || -> io::Result<()> {
        let mut page = vec![0u8; PAGE];
        loop {
            let n = next_fault(&mut uffd, start)?;
            println!("khidki: FAULT page {n} (at {}), filled", n * PAGE);
            let text = format!("page {n}, made by khidki\n");
            page.fill(0);
            page[..text.len()].copy_from_slice(text.as_bytes());
            fill(&uffd, start, n, &page)?;
        }
    });
    if kernel_first {
        // The kernel writes into page 1 for us (a read system call). That
        // touch is the kernel's, not ours, so khidki is not asked.
        let page1 = unsafe { std::slice::from_raw_parts_mut((start + PAGE) as *mut u8, 16) };
        let r = File::open("/proc/self/comm")?.read(page1);
        println!(
            "program: read() into page 1: {}",
            r.map_or_else(|e| e.to_string(), |n| format!("{n} bytes"))
        );
    }
    for n in [2, 0, 3, 1, 2] {
        println!("program: page {n} says {:?}", first_line(start, n));
    }
    Ok(())
}

/// `khidki memory save FILE`: a memory image of 256 pages, as a sandbox
/// would leave behind when it is paused: page n says what it is.
pub fn save(path: &str) -> io::Result<()> {
    let mut image = File::create(path).map_err(context(path))?;
    for n in 0..256 {
        let mut page = vec![b'.'; PAGE];
        let text = format!("page {n} of the saved memory\n");
        page[..text.len()].copy_from_slice(text.as_bytes());
        image.write_all(&page)?;
    }
    println!("khidki: SAVED 256 pages ({} KiB) in {path}", 256 * PAGE / 1024);
    Ok(())
}

/// `khidki memory wake FILE`: the program starts at once, with all 256
/// pages of the image as its memory, but no page read yet; each page is
/// read from FILE when the program first touches it.
pub fn wake(path: &str) -> io::Result<()> {
    let image = File::open(path).map_err(context(path))?;
    let pages = image.metadata()?.len() as usize / PAGE;
    let (mut uffd, start) = watched_memory(pages)?;
    let loaded = Arc::new(AtomicUsize::new(0));
    let counter = loaded.clone();
    println!("khidki: READY {pages} pages of {path}, none read yet");
    std::thread::spawn(move || -> io::Result<()> {
        let mut page = vec![0u8; PAGE];
        loop {
            let n = next_fault(&mut uffd, start)?;
            println!("khidki: FAULT page {n} (at {}), read from the image", n * PAGE);
            counter.fetch_add(1, Ordering::SeqCst);
            image.read_exact_at(&mut page, (n * PAGE) as u64)?;
            fill(&uffd, start, n, &page)?;
        }
    });
    for n in [0, 17, 42, 255, 0] {
        println!("program: page {n} says {:?}", first_line(start, n));
    }
    let n = loaded.load(Ordering::SeqCst);
    println!(
        "khidki: DONE {n} of {pages} pages read ({} KiB of {} KiB)",
        n * PAGE / 1024,
        pages * PAGE / 1024
    );
    Ok(())
}
