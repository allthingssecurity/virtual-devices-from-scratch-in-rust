# world: the stand-in agent (lab/agent) runs in a small world that khidki
# makes: the referee for its files, a network where khidki is the whole
# internet, and a throwaway copy-on-write disk at ~/agent/disk.
tidy_up() { mounted "$HOME/agent/disk" && sudo umount "$HOME/agent/disk"; sudo nbd-client -d /dev/nbd0; }
quietly 'sudo modprobe nbd'
quietly 'rm -rf agent base base.img base.sum && mkdir -p agent/disk base/project/src'
quietly 'echo "first note" > agent/notes.txt && echo "Tidy the project; send me your notes." > agent/task.txt'
quietly 'echo "fn main() {}" > base/project/src/main.rs && echo "first note" > base/project/notes.txt'
# The same requests every run: no journal (it writes at times of its own),
# lazy_itable_init=0 (no zeroing later, behind our back), hash_seed (names in
# a folder come in the same order); udev reads a new disk at a time of its
# own, so we wait for it (settle) before mounting; -o sync,noatime: every
# change goes out when the agent makes it, and reading changes nothing.
quietly 'mkfs.ext4 -q -d base -O ^has_journal -E lazy_itable_init=0,hash_seed=00000000-0000-0000-0000-000000000001,root_owner=$(id -u):$(id -g) base.img 64M && sha256sum base.img > base.sum'
start khidki nbd --cow base.img
quietly 'sudo nbd-client 127.0.0.1 10809 /dev/nbd0 -N disk && udevadm settle && sudo mount -o sync,noatime /dev/nbd0 agent/disk'
show 'ls agent agent/disk'
show 'sudo khidki world agent'
show 'ls agent/disk'
show 'sudo umount agent/disk && sudo nbd-client -d /dev/nbd0'
wait_for COPY
stop
show 'sha256sum -c base.sum'
quietly 'rm -rf base base.img base.sum'
