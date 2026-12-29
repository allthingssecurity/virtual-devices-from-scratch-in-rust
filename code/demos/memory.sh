# memory: four pages that khidki fills at their first touch, as you,
# without root. Then the trap: a touch by the kernel itself (inside a
# read system call) is not passed to khidki, and the call fails.
show 'cat /proc/sys/vm/unprivileged_userfaultfd'
show 'khidki memory'
show 'khidki memory --kernel'
