# cow: a filesystem image, base.img, made from a folder. khidki serves a
# copy-on-write disk over it: changes go into khidki's memory, and the
# image itself is never written.
tidy_up() { mounted "$HOME/disk" && sudo umount "$HOME/disk"; sudo nbd-client -d /dev/nbd0; }
quietly 'sudo modprobe nbd && mkdir -p disk && rm -rf project base.img base.sum'
quietly 'mkdir project && echo "first note" > project/notes.txt && echo "not a real key" > project/secret.key'
# The same requests every run: no journal (it writes at times of its own),
# lazy_itable_init=0 (no zeroing later, behind our back), hash_seed (names in
# a folder come in the same order)
show 'mkfs.ext4 -q -d project -O ^has_journal -E lazy_itable_init=0,hash_seed=00000000-0000-0000-0000-000000000001,root_owner=$(id -u):$(id -g) base.img 64M'
show 'sha256sum base.img > base.sum'
start khidki nbd --cow base.img
show 'sudo nbd-client 127.0.0.1 10809 /dev/nbd0 -N disk'
quietly 'udevadm settle' # udev reads the new disk at a time of its own: wait for it
show 'sudo mount -o sync,noatime /dev/nbd0 disk'
show 'ls disk'
show 'echo "second note" >> disk/notes.txt && rm disk/secret.key'
show 'ls disk; cat disk/notes.txt'
show 'sudo umount disk'
show 'sudo nbd-client -d /dev/nbd0'
wait_for COPY
stop
show 'sha256sum -c base.sum'
show 'sudo mount -o ro base.img disk'
show 'ls disk; cat disk/notes.txt'
show 'sudo umount disk'
quietly 'rm -rf project base.img base.sum'
