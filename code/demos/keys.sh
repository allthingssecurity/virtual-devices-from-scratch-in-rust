# keys: khidki makes a keyboard and types hello on it; khidki listen
# reads the records the kernel passes on. /dev/uinput belongs to root.
show 'stat -c "%A %U %G  %n" /dev/uinput'
show 'khidki keys hello'
start sudo khidki keys hello
show 'sudo khidki listen'
wait_end
