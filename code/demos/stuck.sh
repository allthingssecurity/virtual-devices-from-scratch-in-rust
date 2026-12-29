# stuck: every open waits for khidki's answer. A frozen gatekeeper makes
# cat wait; once the gatekeeper is gone, the kernel lets opens through.
quietly 'rm -rf agent && mkdir agent && echo "first note" > agent/notes.txt && echo "not a real key" > agent/secret.key'
start sudo khidki gate agent
show 'sudo pkill -STOP -x khidki'
show 'timeout 2 cat agent/notes.txt; echo "cat ended with $?"'
show 'sudo pkill -KILL -x khidki'
show 'cat agent/notes.txt'
show 'cat agent/secret.key'
