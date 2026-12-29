//! The referee window (seccomp user notification). A program can give
//! itself a seccomp filter: a small list of rules the kernel checks at
//! every system call it makes, forever, and in every program it starts.
//! One of the answers a rule can give is "ask the referee": the call
//! stops, and khidki, holding the filter's listener, sees which call it is
//! and its arguments, and says yes or no. No root is needed.
use crate::gate::program;
use crate::sys::{c_path, check, get, ioctl, open, prctl, put, syscall, unlinkat};
use std::fs::File;
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::FileExt;
use std::os::unix::process::CommandExt;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, ExitStatus};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

/// What a call does with its path.
#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Open,
    Unlink,
    Rmdir,
}

/// A system call the referee decides about, and which of its arguments
/// hold the folder, the path and the flags.
struct Call {
    number: u32,
    name: &'static str,
    folder_at: Option<usize>, // the *at calls: a folder's fd, or AT_FDCWD
    path_at: usize,
    flags_at: Option<usize>,
    kind: Kind,
}

// The numbers differ between processors. arm64 has only the *at calls:
// no open, no unlink, so two numbers cover everything here.
#[cfg(target_arch = "aarch64")]
const AUDIT_ARCH: u32 = 0xc000_00b7; // "this is an arm64 system call"
#[cfg(target_arch = "aarch64")]
const SYS_SECCOMP: i64 = 277;
#[cfg(target_arch = "aarch64")]
const CALLS: [Call; 2] = [
    Call { number: 56, name: "openat", folder_at: Some(0), path_at: 1, flags_at: Some(2), kind: Kind::Open },
    Call {
        number: 35,
        name: "unlinkat",
        folder_at: Some(0),
        path_at: 1,
        flags_at: Some(2),
        kind: Kind::Unlink,
    },
];
#[cfg(target_arch = "aarch64")]
const REFUSED: [u32; 1] = [437]; // openat2: another way to open, refused outright

#[cfg(target_arch = "x86_64")]
const AUDIT_ARCH: u32 = 0xc000_003e;
#[cfg(target_arch = "x86_64")]
const SYS_SECCOMP: i64 = 317;
#[cfg(target_arch = "x86_64")]
const CALLS: [Call; 5] = [
    Call { number: 2, name: "open", folder_at: None, path_at: 0, flags_at: Some(1), kind: Kind::Open },
    Call { number: 257, name: "openat", folder_at: Some(0), path_at: 1, flags_at: Some(2), kind: Kind::Open },
    Call { number: 87, name: "unlink", folder_at: None, path_at: 0, flags_at: None, kind: Kind::Unlink },
    Call {
        number: 263,
        name: "unlinkat",
        folder_at: Some(0),
        path_at: 1,
        flags_at: Some(2),
        kind: Kind::Unlink,
    },
    Call { number: 84, name: "rmdir", folder_at: None, path_at: 0, flags_at: None, kind: Kind::Rmdir },
];
#[cfg(target_arch = "x86_64")]
const REFUSED: [u32; 2] = [437, 85]; // openat2 and creat

const SYS_PIDFD_OPEN: i64 = 434; // the same on both
const SYS_PIDFD_GETFD: i64 = 438;
const PR_SET_NO_NEW_PRIVS: i32 = 38;
const SECCOMP_SET_MODE_FILTER: i64 = 1;
const SECCOMP_FILTER_FLAG_NEW_LISTENER: i64 = 8;

// The filter's answers (SECCOMP_RET_*).
const RET_KILL_PROCESS: u32 = 0x8000_0000;
const RET_USER_NOTIF: u32 = 0x7fc0_0000; // "ask the referee"
const RET_ERRNO: u32 = 0x0005_0000; // fail the call with this error number
const RET_ALLOW: u32 = 0x7fff_0000;

// The referee's ioctls on the listener (linux/seccomp.h).
const NOTIF_RECV: u64 = 0xc050_2100; // wait for the next stopped call
const NOTIF_SEND: u64 = 0xc018_2101; // answer it
const NOTIF_ID_VALID: u64 = 0x4008_2102; // is the caller still waiting?
const NOTIF_ADDFD: u64 = 0x4018_2103; // put a file of ours into the caller
const FLAG_CONTINUE: u32 = 1; // the answer "go on, run the call as it is"
const ADDFD_FLAG_SEND: u32 = 2; // ... and that file is the call's answer

const EPERM: i32 = 1;
const ENOENT: i32 = 2;
const ENOSYS: u32 = 38;
const AT_FDCWD: i32 = -100;
const AT_REMOVEDIR: i32 = 0x200;
const O_ACCMODE: i32 = 3;
const O_CREAT: i32 = 0o100;
const O_TRUNC: i32 = 0o1000;
const O_CLOEXEC: i32 = 0o2000000;

/// One instruction of a classic BPF program: what to do, where to jump if
/// the test is true or false, and a number.
fn insn(code: u16, yes: usize, no: usize, k: u32) -> [u8; 8] {
    let mut i = [0u8; 8];
    put(&mut i, 0, code.to_ne_bytes());
    i[2] = yes as u8;
    i[3] = no as u8;
    put(&mut i, 4, k.to_ne_bytes());
    i
}

/// The seccomp filter: the wrong kind of processor, or a call number with
/// the x32 bit, ends the program; the calls in CALLS go to the referee;
/// the calls in REFUSED fail; everything else runs.
fn filter() -> Vec<u8> {
    const LOAD: u16 = 0x20; // load a 32-bit word of struct seccomp_data
    const JEQ: u16 = 0x15; // jump if equal
    const JGE: u16 = 0x35; // jump if greater or equal
    const RET: u16 = 0x06; // return this answer
    let first = 5; // where the CALLS tests start
    let allow = first + CALLS.len() + REFUSED.len();
    let (notify, refuse, kill) = (allow + 1, allow + 2, allow + 3);
    let mut prog = vec![
        insn(LOAD, 0, 0, 4),               // the processor (seccomp_data.arch)
        insn(JEQ, 1, 0, AUDIT_ARCH),       // ours: skip the next line
        insn(RET, 0, 0, RET_KILL_PROCESS), // not ours
        insn(LOAD, 0, 0, 0),               // the call number (seccomp_data.nr)
        insn(JGE, kill - 5, 0, 0x4000_0000),
    ];
    for (i, call) in CALLS.iter().enumerate() {
        prog.push(insn(JEQ, notify - (first + i) - 1, 0, call.number));
    }
    for (i, &number) in REFUSED.iter().enumerate() {
        prog.push(insn(JEQ, refuse - (first + CALLS.len() + i) - 1, 0, number));
    }
    prog.push(insn(RET, 0, 0, RET_ALLOW));
    prog.push(insn(RET, 0, 0, RET_USER_NOTIF));
    prog.push(insn(RET, 0, 0, RET_ERRNO | ENOSYS));
    prog.push(insn(RET, 0, 0, RET_KILL_PROCESS));
    prog.concat()
}

/// Make the path absolute, the way the kernel would: relative to the
/// caller's current folder, or to the folder whose fd it gave; then take
/// out the `.` and `..` parts.
fn full_path(pid: u32, folder: Option<i32>, path: &str) -> PathBuf {
    let path = path.replacen("/proc/self/", &format!("/proc/{pid}/"), 1);
    let joined = match folder {
        _ if path.starts_with('/') => PathBuf::from(path),
        Some(fd) if fd != AT_FDCWD => {
            std::fs::read_link(format!("/proc/{pid}/fd/{fd}")).unwrap_or_default().join(path)
        }
        _ => std::fs::read_link(format!("/proc/{pid}/cwd")).unwrap_or_default().join(path),
    };
    let mut clean = PathBuf::from("/");
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                clean.pop();
            }
            Component::Normal(name) => clean.push(name),
            _ => {}
        }
    }
    clean
}

/// Read a string (a path) out of the caller's memory, at `address`,
/// through /proc/PID/mem: up to the zero byte, one page at a time.
fn read_string(pid: u32, address: u64) -> io::Result<String> {
    let mem = File::open(format!("/proc/{pid}/mem"))?;
    let mut bytes = Vec::new();
    let mut page = [0u8; 4096];
    while bytes.len() < 4096 {
        let at = address + bytes.len() as u64;
        let room = 4096 - (at % 4096) as usize; // do not read past this page
        let n = mem.read_at(&mut page[..room], at)?;
        match page[..n].iter().position(|&b| b == 0) {
            Some(end) => return Ok(String::from_utf8_lossy(&[&bytes, &page[..end]].concat()).into_owned()),
            None => bytes.extend_from_slice(&page[..n]),
        }
    }
    Err(io::Error::other("path too long"))
}

/// A call that stopped and waits for the referee.
struct Stopped {
    id: u64,  // the kernel's number for this stop
    pid: u32, // who made the call
    call: &'static Call,
    path: PathBuf, // the path, made absolute
    flags: i32,
    mode: u32, // for a new file: its permissions
}

impl Stopped {
    /// Does the call change something: write to a file, make one, or remove a name?
    fn writes(&self) -> bool {
        self.call.kind != Kind::Open || self.flags & O_ACCMODE != 0 || self.flags & (O_CREAT | O_TRUNC) != 0
    }

    /// The call as the log shows it: `openat ~/agent/notes.txt (read) by cat`.
    fn said(&self) -> String {
        let how = match (self.call.kind, self.writes()) {
            (Kind::Open, true) => " (write)",
            (Kind::Open, false) => " (read)",
            _ => "",
        };
        format!("{} {}{how} by {}", self.call.name, self.path.display(), program(self.pid))
    }
}

/// Read a stopped call (struct seccomp_notif: id, pid, flags, then struct
/// seccomp_data: call number, processor, address, six arguments), and the
/// path it names, out of the caller's memory.
fn stopped_call(notif: &[u8; 80]) -> Option<Stopped> {
    let id = u64::from_ne_bytes(get(notif, 0));
    let pid = u32::from_ne_bytes(get(notif, 8));
    let number = u32::from_ne_bytes(get(notif, 16));
    let arg = |i: usize| u64::from_ne_bytes(get(notif, 32 + 8 * i));
    let call = CALLS.iter().find(|c| c.number == number)?;
    let text = read_string(pid, arg(call.path_at)).ok()?;
    let path = full_path(pid, call.folder_at.map(|i| arg(i) as i32), &text);
    let flags = call.flags_at.map_or(0, |i| arg(i) as i32);
    let mode = call.flags_at.map_or(0, |i| arg(i + 1) as u32);
    Some(Stopped { id, pid, call, path, flags, mode })
}

/// What the referee counted while it watched.
#[derive(Default)]
pub struct Counts {
    pub system_reads: AtomicUsize, // allowed without a line each
    pub refused: AtomicUsize,
}

/// The referee: whose home it guards, and how it answers.
#[derive(Clone)]
pub struct Referee {
    pub home: PathBuf,
    pub safe: bool,         // open the file itself and hand it over (else: let the call go on)
    pub quiet: bool,        // no line for each call
    pub name: &'static str, // how its lines start: "khidki"
    pub counts: Arc<Counts>,
}

impl Referee {
    /// The rule. In ~/agent: yes. Anywhere else in your home: no. Outside
    /// your home (the system's own files): reading yes, writing no.
    fn decide(&self, path: &Path, writes: bool) -> Result<(), String> {
        let agent = self.home.join("agent");
        if path.starts_with(&agent) {
            Ok(())
        } else if path.starts_with(&self.home) {
            Err(format!("not in {}", agent.display()))
        } else if writes && path != Path::new("/dev/null") && path != Path::new("/dev/tty") {
            Err("writes only in ~/agent".to_string())
        } else {
            Ok(())
        }
    }

    /// Where the call really leads once links are followed, for a file to
    /// open (`must_exist`) or a name to make or remove (only its folder
    /// must exist).
    fn real_path(path: &Path, must_exist: bool) -> Result<PathBuf, i32> {
        if must_exist {
            return path.canonicalize().map_err(|e| e.raw_os_error().unwrap_or(ENOENT));
        }
        let folder = path.parent().unwrap_or(Path::new("/")).canonicalize();
        let folder = folder.map_err(|e| e.raw_os_error().unwrap_or(ENOENT))?;
        Ok(folder.join(path.file_name().unwrap_or_default()))
    }

    /// Answer one stopped call: `error` 0 and `value` is what the call
    /// returns; or `error` is minus an error number; or go on (CONTINUE).
    fn answer(listener: i32, id: u64, value: i64, error: i32, go_on: bool) {
        // struct seccomp_notif_resp: id, value, error, flags.
        let mut resp = [0u8; 24];
        put(&mut resp, 0, id.to_ne_bytes());
        put(&mut resp, 8, value.to_ne_bytes());
        put(&mut resp, 16, error.to_ne_bytes());
        put(&mut resp, 20, (if go_on { FLAG_CONTINUE } else { 0 }).to_ne_bytes());
        unsafe { ioctl(listener, NOTIF_SEND, resp.as_ptr()) };
    }

    /// The safe yes to an open: khidki opens the file itself, at the path
    /// it checked, and puts that open file into the caller as the call's
    /// answer (ADDFD). Changing the path afterwards changes nothing.
    fn open_for(listener: i32, id: u64, path: &Path, flags: i32, mode: u32) {
        let fd = unsafe { open(c_path(path).as_ptr().cast(), flags | O_CLOEXEC, mode) };
        if fd < 0 {
            return Self::answer(
                listener,
                id,
                0,
                -io::Error::last_os_error().raw_os_error().unwrap_or(EPERM),
                false,
            );
        }
        // struct seccomp_notif_addfd: id, flags, our fd, its number there (0: any), its flags.
        let mut addfd = [0u8; 24];
        put(&mut addfd, 0, id.to_ne_bytes());
        put(&mut addfd, 8, ADDFD_FLAG_SEND.to_ne_bytes());
        put(&mut addfd, 12, fd.to_ne_bytes());
        put(&mut addfd, 20, (flags & O_CLOEXEC).to_ne_bytes());
        unsafe { ioctl(listener, NOTIF_ADDFD, addfd.as_ptr()) };
        drop(unsafe { File::from_raw_fd(fd) }); // our copy; the caller has its own
    }

    /// Decide one stopped call, print the decision, and answer it.
    fn judge(&self, listener: i32, notif: &[u8; 80]) {
        let Some(c) = stopped_call(notif) else {
            return Self::answer(listener, u64::from_ne_bytes(get(notif, 0)), 0, -EPERM, false);
        };
        // The caller may have died, and its pid been given to another
        // program, while we read its memory: is the call still waiting?
        if unsafe { ioctl(listener, NOTIF_ID_VALID, &c.id) } < 0 {
            return;
        }
        let mut verdict = self.decide(&c.path, c.writes());
        let real = Self::real_path(&c.path, c.call.kind == Kind::Open && c.flags & O_CREAT == 0);
        if let (Ok(()), Ok(real)) = (&verdict, &real) {
            verdict =
                self.decide(real, c.writes()).map_err(|why| format!("a link to {}: {why}", real.display()));
        }
        match verdict {
            Err(why) => {
                self.counts.refused.fetch_add(1, Ordering::Relaxed);
                self.say(&format!("DENY {}: {why}", c.said()));
                Self::answer(listener, c.id, 0, -EPERM, false);
            }
            Ok(()) => {
                if c.path.starts_with(&self.home) {
                    self.say(&format!("ALLOW {}", c.said()));
                } else {
                    self.counts.system_reads.fetch_add(1, Ordering::Relaxed); // counted, not shown
                }
                self.carry_out(listener, &c, real);
            }
        }
    }

    /// Print one line of the log, unless the referee is quiet. If nobody
    /// reads the log any more (a closed pipe), the referee judges on: it
    /// must not stop while a call waits for its answer.
    fn say(&self, line: &str) {
        if !self.quiet {
            let _ = writeln!(io::stdout(), "{}: {line}", self.name);
        }
    }

    /// Do an allowed call: let it go on (the unsafe way), or open the file
    /// or remove the name ourselves, at the path we checked (`real`).
    fn carry_out(&self, listener: i32, c: &Stopped, real: Result<PathBuf, i32>) {
        match real {
            _ if !self.safe => Self::answer(listener, c.id, 0, 0, true),
            Err(error) => Self::answer(listener, c.id, 0, -error, false),
            Ok(real) if c.call.kind == Kind::Open => {
                Self::open_for(listener, c.id, &real, c.flags & !O_CLOEXEC, c.mode)
            }
            Ok(real) => {
                let flags = if c.call.kind == Kind::Rmdir { AT_REMOVEDIR } else { c.flags };
                let r = unsafe { unlinkat(AT_FDCWD, c_path(&real).as_ptr(), flags) };
                let error =
                    if r < 0 { -io::Error::last_os_error().raw_os_error().unwrap_or(EPERM) } else { 0 };
                Self::answer(listener, c.id, 0, error, false)
            }
        }
    }

    /// Wait for stopped calls and judge them, until the program and all
    /// it started have ended.
    fn watch(&self, listener: i32) {
        loop {
            let mut notif = [0u8; 80]; // must be all zero before each RECV
            if unsafe { ioctl(listener, NOTIF_RECV, notif.as_mut_ptr()) } < 0 {
                break;
            }
            self.judge(listener, &notif);
        }
    }

    /// Run `command` under the referee, and wait for it to end.
    ///
    /// The child gives itself the filter just before it becomes the
    /// command (pre_exec), sends us its pid and the listener's fd number
    /// through a pipe, and waits. We copy the listener out of it
    /// (pidfd_getfd) and say "go on" through a second pipe.
    pub fn run(&self, mut command: Command) -> io::Result<ExitStatus> {
        let (mut from_child, to_parent) = io::pipe()?;
        let (from_parent, mut to_child) = io::pipe()?;
        let fds = [to_parent.as_raw_fd(), from_parent.as_raw_fd(), to_child.as_raw_fd()];
        unsafe { command.pre_exec(child_setup(filter(), fds)) };
        // spawn() returns only once the child has started the command, and
        // the child first waits for us: so we take the listener in a thread.
        let referee = self.clone();
        std::thread::spawn(move || {
            let mut msg = [0u8; 8];
            if from_child.read_exact(&mut msg).is_err() {
                return; // the child failed before its filter was in place
            }
            let (pid, fd) = (i32::from_ne_bytes(get(&msg, 0)), i32::from_ne_bytes(get(&msg, 4)));
            let pidfd = unsafe { syscall(SYS_PIDFD_OPEN, pid as i64, 0i64) };
            let listener = unsafe { syscall(SYS_PIDFD_GETFD, pidfd, fd as i64, 0i64) };
            if pidfd < 0 || listener < 0 {
                eprintln!("{}: cannot take the listener: {}", referee.name, io::Error::last_os_error());
                return; // dropping to_child ends the child's wait: it fails
            }
            to_child.write_all(&[1]).unwrap();
            // Ours now: when this thread ends, even by a panic, the listener
            // is closed, and the kernel fails the calls still waiting.
            let listener = unsafe { File::from_raw_fd(listener as i32) };
            referee.watch(listener.as_raw_fd());
        });
        let status = command.status();
        drop((to_parent, from_parent));
        status
    }
}

/// What the child does between fork and exec: only plain system calls.
/// It sets "no new privileges" (which lets a user install a filter),
/// installs the filter, sends its pid and the listener's fd number on
/// `fds[0]`, and waits for one byte on `fds[1]`. `fds[2]` is the parent's
/// end of that pipe, which the child closes.
fn child_setup(prog: Vec<u8>, fds: [i32; 3]) -> impl FnMut() -> io::Result<()> + Send + Sync + 'static {
    move || {
        let mut fprog = [0u8; 16]; // struct sock_fprog: how many instructions, where
        put(&mut fprog, 0, ((prog.len() / 8) as u16).to_ne_bytes());
        put(&mut fprog, 8, (prog.as_ptr() as u64).to_ne_bytes());
        unsafe {
            check(prctl(PR_SET_NO_NEW_PRIVS, 1u64, 0u64, 0u64, 0u64))?;
            let flag = SECCOMP_FILTER_FLAG_NEW_LISTENER;
            let fd = check(syscall(SYS_SECCOMP, SECCOMP_SET_MODE_FILTER, flag, fprog.as_ptr()))?;
            let mut msg = [0u8; 8];
            put(&mut msg, 0, std::process::id().to_ne_bytes());
            put(&mut msg, 4, (fd as i32).to_ne_bytes());
            ManuallyDrop::new(File::from_raw_fd(fds[0])).write_all(&msg)?;
            drop(File::from_raw_fd(fds[2])); // if the parent goes, the read below ends
            ManuallyDrop::new(File::from_raw_fd(fds[1])).read_exact(&mut [0u8])?;
        } // the listener's fd closes by itself at exec (close-on-exec)
        Ok(())
    }
}

/// `khidki referee COMMAND`: run COMMAND under the referee, which guards
/// your home: only ~/agent is open to it.
pub fn run(command: &[String], go_on: bool, quiet: bool) -> io::Result<()> {
    if command.is_empty() {
        return Err(io::Error::other("which command? khidki referee COMMAND"));
    }
    let home = PathBuf::from(std::env::var("HOME").unwrap_or_default());
    let counts = Arc::new(Counts::default());
    let referee = Referee { home, safe: !go_on, quiet, name: "khidki", counts: counts.clone() };
    let mut cmd = Command::new(&command[0]);
    cmd.args(&command[1..]);
    let status = referee.run(cmd)?;
    io::stdout().flush()?;
    let system = counts.system_reads.load(Ordering::Relaxed);
    match quiet {
        true => println!("khidki: DONE {} ended, {status}", command[0]),
        false => {
            println!("khidki: DONE {} ended, {status}; {system} reads of system files allowed", command[0])
        }
    }
    Ok(())
}
