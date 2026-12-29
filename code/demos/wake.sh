# wake: a saved memory image of 256 pages. khidki memory wake starts the
# program at once and reads each page from the file at its first touch.
quietly 'rm -f image.mem'
show 'khidki memory save image.mem'
show 'stat -c "%s bytes  %n" image.mem'
show 'khidki memory wake image.mem'
quietly 'rm -f image.mem'
