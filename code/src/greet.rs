//! khidki as an interpreter (binfmt_misc). Once a rule is registered in
//! /proc/sys/fs/binfmt_misc, the kernel runs every file whose name ends in
//! .greet with khidki, as it runs a script with its shell: the file's path
//! comes first among khidki's arguments.
use crate::sys::context;
use std::io;

/// `./hello.greet ARGS`, which the kernel turns into `khidki ./hello.greet
/// ARGS`: greet each name written in the file.
pub fn greet(file: &str, args: &[String]) -> io::Result<()> {
    println!("khidki: GREET started by the kernel for {file}, with {args:?}");
    for name in std::fs::read_to_string(file).map_err(context(file))?.lines() {
        println!("hello, {name}");
    }
    Ok(())
}
