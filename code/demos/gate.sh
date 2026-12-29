# gate: khidki is asked before any file in ~/agent opens. It allows
# notes.txt and refuses secret.key, to you and to root alike.
quietly 'rm -rf agent && mkdir agent && echo "first note" > agent/notes.txt && echo "not a real key" > agent/secret.key'
show 'ls agent'
show 'khidki gate agent'
start sudo khidki gate agent
show 'cat agent/notes.txt'
show 'cat agent/secret.key'
show 'sudo cat agent/secret.key'
show 'cp agent/secret.key stolen.key'
show 'ls agent'
stop
show 'cat agent/secret.key'
quietly 'rm -f stolen.key'
