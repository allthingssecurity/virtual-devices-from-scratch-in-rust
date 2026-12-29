# Virtual Devices from Scratch in Rust

The code of the book by Shashank Mohan Jain. The program is called `khidki`, the Hindi word for *window*. The Linux kernel has a few windows where it hands a job that a driver would normally do to an ordinary program in userspace, and khidki stands behind each of them: a keyboard the kernel believes is plugged in, a network card with a small computer behind it, a character device, a gatekeeper that says yes or no to every open, a referee for system calls, memory filled page by page on demand, and two disks, the old way (NBD) and the fast way (ublk over io_uring). The last chapter puts several of them together into a small world for a stand-in AI agent.

The book is at https://leanpub.com/virtualdevicesfromscratchinrust.

khidki is one Rust program using the standard library only (no crates; the few C library functions it needs, such as `ioctl`, `mmap` and `mount`, are declared by hand in `src/sys.rs`). No AI model is called anywhere: the agent is a short script.

## Start

khidki needs Linux. On a Mac, the book's `./run` script works through a small Linux virtual machine made with [Lima](https://lima-vm.io):

    brew install lima
    limactl start --name khidki --cpus 4 --memory 4 --containerd none --tty=false template:ubuntu-26.04

Then, on a Mac or on Linux (keep the clone inside your home folder, which the virtual machine can read):

    git clone https://github.com/allthingssecurity/virtual-devices-from-scratch-in-rust.git
    cd virtual-devices-from-scratch-in-rust/code
    ./run setup        # installs build tools, strace, evtest, nbd-client and Rust (Ubuntu or Debian)
    ./run              # the demos so far
    ./run keys         # khidki makes a keyboard and types hello on it
    ./run world        # a stand-in agent in a small world: refereed calls, its own network, a throwaway disk

The code of each chapter has a tag, from `ch01` to `ch10`. For chapter 4, type `git checkout ch04`.

Tested on Ubuntu 26.04 LTS (kernel 7.0), in a Lima virtual machine on an Apple M-series Mac (aarch64). The code also passes `cargo clippy` for x86_64, but the demos were run on aarch64 only. Every demo prints the same output on every run; the book counts requests, faults and system calls instead of timing them, because counts are exact.

khidki is a teaching program, made to be read. Several chapters run as root and create devices, disks and network cards: run it only in a throwaway virtual machine or a test computer.

The code is under the MIT licence.
