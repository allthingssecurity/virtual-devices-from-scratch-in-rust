# upper: khidki makes /dev/upper. What you write, it keeps; what you read
# is that, in capitals. An ioctl (stty asks "are you a terminal?") gets
# the answer "not this kind of device".
start sudo khidki upper
show 'echo "hello, kernel" | sudo tee /dev/upper'
show 'sudo cat /dev/upper'
show 'sudo head -c 5 /dev/upper; echo'
show 'sudo stty -F /dev/upper'
stop
