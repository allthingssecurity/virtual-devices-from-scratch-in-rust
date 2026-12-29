//! khidki (Hindi for "window"): one program for the windows where the Linux
//! kernel hands a job to an ordinary program in userspace and waits for the
//! answer. Each window is one command:
//!
//!   khidki WINDOW [ARGUMENTS]
//!
//! Standard library only; the few C functions it needs are in sys.rs.
mod keys;
mod sys;

const USAGE: &str = "usage: khidki WINDOW [ARGUMENTS]
  khidki keys TEXT        a keyboard that types TEXT and Enter (needs root)
  khidki listen           print what the khidki keyboard sends (needs root)
";

/// Print a message and stop khidki.
pub fn fail(message: &str) -> ! {
    eprintln!("khidki: {message}");
    std::process::exit(1);
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let arg = |i: usize| args.get(i).map(String::as_str).unwrap_or("");
    let result = match arg(1) {
        "keys" => keys::keys(if arg(2).is_empty() { "hello" } else { arg(2) }),
        "listen" => keys::listen(),
        _ => fail(USAGE.trim_end()),
    };
    if let Err(e) = result {
        fail(&e.to_string());
    }
}
