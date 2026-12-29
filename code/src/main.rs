//! khidki (Hindi for "window"): one program for the windows where the Linux
//! kernel hands a job to an ordinary program in userspace and waits for the
//! answer. Each window is one command:
//!
//!   khidki WINDOW [ARGUMENTS]
//!
//! Standard library only; the few C functions it needs are in sys.rs.
mod dice;
mod gate;
mod keys;
mod net;
mod sys;

const USAGE: &str = "usage: khidki WINDOW [ARGUMENTS]
  khidki keys TEXT        a keyboard that types TEXT and Enter (needs root)
  khidki listen           print what the khidki keyboard sends (needs root)
  khidki net CARD         a computer at 10.0.0.2 behind the network card CARD
      --chatter           also print the packets that are not for 10.0.0.2
  khidki dice             a device /dev/dice that rolls a die (needs root)
  khidki upper            a device /dev/upper that answers in capitals (needs root)
  khidki gate FOLDER      ask khidki before any file in FOLDER opens; *.key is refused (needs root)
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
        _ => fail(USAGE.trim_end()),
    };
    if let Err(e) = result {
        fail(&e.to_string());
    }
}
