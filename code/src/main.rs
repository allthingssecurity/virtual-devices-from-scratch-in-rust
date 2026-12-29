//! khidki (Hindi for "window"): one program for the windows where the Linux
//! kernel hands a job to an ordinary program in userspace and waits for the
//! answer. Each window is one command:
//!
//!   khidki WINDOW [ARGUMENTS]
//!
//! Standard library only; the few C functions it needs are in sys.rs.
mod dice;
mod disk;
mod gate;
mod greet;
mod keys;
mod memory;
mod nbd;
mod net;
mod race;
mod referee;
mod sys;
mod ublk;
mod uring;
mod world;

const USAGE: &str = "usage: khidki WINDOW [ARGUMENTS]
  khidki keys TEXT        a keyboard that types TEXT and Enter (needs root)
  khidki listen           print what the khidki keyboard sends (needs root)
  khidki net CARD         a computer at 10.0.0.2 behind the network card CARD
      --chatter           also print the packets that are not for 10.0.0.2
  khidki dice             a device /dev/dice that rolls a die (needs root)
  khidki upper            a device /dev/upper that answers in capitals (needs root)
  khidki gate FOLDER      ask khidki before any file in FOLDER opens; *.key is refused (needs root)
  khidki referee COMMAND  run COMMAND; its file opens and removals need khidki's yes
      --continue          let allowed calls go on as they are (the unsafe way)
      --quiet             no line for each call
  khidki race             a program that changes a path while it is being checked
  khidki memory           four pages of memory, filled by khidki when first touched
      --kernel            let the kernel touch a page first
  khidki memory save FILE save a memory image of 256 pages into FILE
  khidki memory wake FILE wake that image up, one page at a time
  khidki nbd              a 64 MiB disk in memory, served on 127.0.0.1 port 10809
      --cow IMAGE         a copy-on-write disk over the read-only file IMAGE
  khidki uring FILE       read four pieces of FILE with one system call (io_uring)
  khidki ublk             a 64 MiB disk in memory, /dev/ublkb0 (needs root)
      --remove N          take away disk N left behind by a khidki that crashed
  khidki world COMMAND    run COMMAND in a small world: referee, its own network (needs root)
  khidki FILE.greet       run a .greet file (khidki as its interpreter)
";

/// Print a message and stop khidki.
pub fn fail(message: &str) -> ! {
    eprintln!("khidki: {message}");
    std::process::exit(1);
}

/// Is `flag` on the command line?
fn has(args: &[String], flag: &str) -> bool {
    args.iter().any(|a| a == flag)
}

/// The command to run: every argument after the window's name that is not
/// one of khidki's own flags.
fn command(args: &[String]) -> Vec<String> {
    let first = args.iter().skip(2).position(|a| !a.starts_with("--")).map_or(args.len(), |i| i + 2);
    args[first..].to_vec()
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let result = match arg(1) {
        "keys" => keys::keys(if arg(2).is_empty() { "hello" } else { arg(2) }),
        "listen" => keys::listen(),
        "net" => net::net(arg(2), has(&args, "--chatter")),
        "dice" => dice::serve(&mut dice::Dice::new()),
        "upper" => dice::serve(&mut dice::Upper::default()),
        "gate" => gate::gate(arg(2)),
        "referee" => referee::run(&command(&args), has(&args, "--continue"), has(&args, "--quiet")),
        "race" => race::race(),
        "memory" => match arg(2) {
            "save" => memory::save(arg(3)),
            "wake" => memory::wake(arg(3)),
            _ => memory::four_pages(has(&args, "--kernel")),
        },
        "nbd" => nbd::serve(args.iter().position(|a| a == "--cow").map(|i| arg(i + 1))),
        "uring" => uring::four_reads(arg(2)),
        "ublk" if arg(2) == "--remove" => ublk::remove(arg(3)),
        "ublk" => ublk::serve(),
        "world" => world::world(&command(&args)),
        file if file.ends_with(".greet") => greet::greet(file, &args[2..]),
        _ => fail(USAGE.trim_end()),
    };
    if let Err(e) = result {
        fail(&e.to_string());
    }
}
