# compare: 16 MiB read straight from each disk, 128 KiB at a time, with
# the page cache bypassed (iflag=direct), so one request is in flight at a
# time. First through NBD, then through ublk.
quietly 'sudo modprobe nbd && sudo modprobe ublk_drv'
start khidki nbd
show 'sudo nbd-client 127.0.0.1 10809 /dev/nbd0 -N disk'
show 'sudo gnudd if=/dev/nbd0 of=/dev/null bs=128k count=128 iflag=direct status=none'
show 'sudo nbd-client -d /dev/nbd0'
wait_for DONE
stop
start sudo khidki ublk
disk_ready /dev/ublkb0 || return
show 'sudo gnudd if=/dev/ublkb0 of=/dev/null bs=128k count=128 iflag=direct status=none'
show 'sudo pkill -USR1 -x khidki'
wait_for DONE
stop
