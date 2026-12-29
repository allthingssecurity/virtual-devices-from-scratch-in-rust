# nbd: khidki serves a 64 MiB disk from its memory, as you. nbd-client
# (root) connects the kernel's /dev/nbd0 to it, once to make a filesystem,
# and once more to mount it and write one file. khidki prints the first
# few requests of each connection, and counts the rest.
tidy_up() { mounted "$HOME/disk" && sudo umount "$HOME/disk"; sudo nbd-client -d /dev/nbd0; }
quietly 'sudo modprobe nbd && mkdir -p disk'
start khidki nbd
show 'sudo nbd-client 127.0.0.1 10809 /dev/nbd0 -N disk'
show 'lsblk -o NAME,SIZE,TYPE /dev/nbd0'
show 'sudo mkfs.ext4 -q -O ^has_journal -E nodiscard,lazy_itable_init=0 /dev/nbd0'
show 'sudo nbd-client -d /dev/nbd0'
wait_for DONE
show 'sudo nbd-client 127.0.0.1 10809 /dev/nbd0 -N disk'
show 'sudo mount -o sync,noatime /dev/nbd0 disk'
show 'echo "first note" | sudo tee disk/notes.txt'
show 'sudo umount disk'
show 'sudo nbd-client -d /dev/nbd0'
wait_for DONE
stop
