# uring: four reads of a file handed to the kernel at once, in one system
# call, and their four answers picked up from the answer ring.
quietly 'khidki memory save image.mem'
show 'khidki uring image.mem'
show 'strace -e trace=io_uring_setup,io_uring_enter khidki uring image.mem 2>&1 >/dev/null | cut -c1-60'
quietly 'rm -f image.mem'
