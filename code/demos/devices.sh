# devices: files in /dev are doors to drivers. Each has a type (c for a
# character device), and two numbers: the driver (major) and which of
# its devices (minor).
show 'stat -c "%A %Hr, %Lr  %n" /dev/null /dev/zero /dev/random /dev/tty'
show 'echo hello > /dev/null'
show 'wc -c < /dev/null'
show 'head -c 8 /dev/zero | od -An -tx1'
show 'stat -c "%F: %s bytes  %n" /dev/zero'
