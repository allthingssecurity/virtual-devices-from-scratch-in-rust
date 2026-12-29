# calls: the system calls of one cat (GNU cat, which reads and writes
# plainly), and the ioctl behind `stty size`, in a terminal of 24 rows
# and 80 columns.
quietly 'mkdir -p agent && echo "first note" > agent/notes.txt'
show 'cat agent/notes.txt'
show 'strace -e trace=openat,read,write,close -P ~/agent/notes.txt -P /dev/null gnucat ~/agent/notes.txt > /dev/null'

# Run a command in a pretend terminal (script(1)) of 24 rows and 80 columns.
in_terminal() {
    echo "\$ $*"
    script -qc "stty rows 24 cols 80; $*" /dev/null < /dev/null 2>&1 | tr -d '\r'
}
in_terminal 'stty size'
in_terminal 'strace -e trace=ioctl stty size 2>&1 | grep -e TIOCGWINSZ -e "^[0-9]"'
