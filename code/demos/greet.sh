# greet: a rule in binfmt_misc makes the kernel run every .greet file
# with khidki, as it runs a script with its shell.
tidy_up() { if [ -e /proc/sys/fs/binfmt_misc/greet ]; then echo -1 | sudo tee /proc/sys/fs/binfmt_misc/greet; fi; }
quietly 'true'
tidy_up >/dev/null
quietly 'printf "world\nkernel\n" > hello.greet && chmod +x hello.greet'
show './hello.greet'
show 'echo ":greet:E::greet::$(command -v khidki):" | sudo tee /proc/sys/fs/binfmt_misc/register'
show 'cat /proc/sys/fs/binfmt_misc/greet'
show './hello.greet one two'
show 'echo -1 | sudo tee /proc/sys/fs/binfmt_misc/greet'
show 'ls /proc/sys/fs/binfmt_misc'
quietly 'rm -f hello.greet'
