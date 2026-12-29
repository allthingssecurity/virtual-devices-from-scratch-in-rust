#!/usr/bin/env bash
# Install what khidki's lab needs, on Ubuntu or Debian (the Lima VM, or your own
# Linux machine). Run it as yourself, not as root: it asks sudo where it must.
#
# What it changes:
#   - apt packages: build-essential (the C linker Rust needs), strace, evtest
#     (a reader of input events), nbd-client and e2fsprogs (mkfs.ext4), iproute2
#     (ip), netcat-openbsd (nc), curl, util-linux (script, findmnt)
#   - Rust, the minimal profile, in ~/.rustup and ~/.cargo (from rustup.rs),
#     plus rustfmt and clippy
# To undo: `rustup self uninstall`, then `sudo apt remove evtest nbd-client` if you like.
#
# On Fedora the same packages are:
#   sudo dnf install gcc strace evtest nbd e2fsprogs iproute netcat curl util-linux
set -e
if ! command -v apt-get >/dev/null; then
    echo "This script knows only apt (Ubuntu, Debian). See the Fedora line at its top."
    exit 1
fi
echo "Installing packages (sudo apt-get) ..."
sudo apt-get update -qq
sudo DEBIAN_FRONTEND=noninteractive NEEDRESTART_SUSPEND=1 apt-get install -y -qq \
    build-essential strace evtest nbd-client e2fsprogs iproute2 netcat-openbsd \
    curl util-linux >/dev/null
if ! command -v cargo >/dev/null && [ ! -x "$HOME/.cargo/bin/cargo" ]; then
    echo "Installing Rust (rustup, minimal profile) ..."
    curl -sSf https://sh.rustup.rs | sh -s -- -y -q --profile minimal \
        --component rustfmt,clippy >/dev/null
fi
"$HOME/.cargo/bin/rustc" --version
uname -r
echo "Ready."
