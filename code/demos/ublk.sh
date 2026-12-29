# ublk: the same 64 MiB disk in khidki's memory, now as /dev/ublkb0, with
# its requests coming through io_uring. A filesystem; a 16 MiB file; a
# second mount, read only, and the same checksum. SIGUSR1 asks khidki for
# its counts so far (and it starts counting again).
tidy_up() { mounted "$HOME/disk" && sudo umount "$HOME/disk"; }
quietly 'sudo modprobe ublk_drv && mkdir -p disk'
show 'stat -c "%A %U %G  %n" /dev/ublk-control'
show 'khidki ublk'
start sudo khidki ublk
disk_ready /dev/ublkb0 || return
show 'lsblk -o NAME,SIZE,TYPE /dev/ublkb0'
show 'sudo mkfs.ext4 -q -O ^has_journal -E nodiscard,lazy_itable_init=0 /dev/ublkb0'
show 'sudo pkill -USR1 -x khidki'
wait_for DONE
show 'sudo mount -o sync,noatime /dev/ublkb0 disk'
show 'yes khidki | sudo gnudd of=disk/big bs=1M count=16 iflag=fullblock oflag=direct status=none; sync'
show 'sha256sum disk/big'
show 'sudo umount disk'
quietly 'udevadm settle'
show 'sudo pkill -USR1 -x khidki'
wait_for DONE
show 'sudo mount -o ro /dev/ublkb0 disk'
show 'sha256sum disk/big'
show 'sudo umount disk'
quietly 'udevadm settle'
stop
