# dice: khidki makes /dev/dice. Each cat opens it, reads one roll, and
# reaches the end. Only root may make devices; a udev rule lets everyone
# read this one.
tidy_up() { sudo rm -f /etc/udev/rules.d/99-khidki-dice.rules; sudo udevadm control --reload; }
tidy_up
show 'stat -c "%A %U %G  %n" /dev/cuse'
show 'khidki dice'
start sudo khidki dice
show 'stat -c "%A %U %G  %n" /dev/dice'
show 'sudo cat /dev/dice'
show 'sudo cat /dev/dice'
show 'echo 20 | sudo tee /dev/dice'
show 'sudo cat /dev/dice'
show 'echo seven | sudo tee /dev/dice'
show 'cat /dev/dice'
stop
show 'ls /dev/dice'
show "echo 'KERNEL==\"dice\", MODE=\"0666\"' | sudo tee /etc/udev/rules.d/99-khidki-dice.rules"
show 'sudo udevadm control --reload'
start sudo khidki dice
quietly 'udevadm settle'
show 'stat -c "%A %U %G  %n" /dev/dice'
show 'cat /dev/dice'
stop
