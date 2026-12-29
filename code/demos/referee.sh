# referee: commands run under khidki's referee, as you, without root.
# Inside ~/agent they may do anything; the rest of your home is closed;
# the system's own files may be read, not written.
quietly 'rm -rf agent && mkdir agent && echo "first note" > agent/notes.txt && echo "not a real key" > agent/secret.key'
quietly 'echo "private" > private.txt'
show 'khidki referee cat agent/notes.txt'
show 'khidki referee cat private.txt'
show 'khidki referee sh -c "echo second note >> agent/notes.txt; rm agent/secret.key; rm private.txt; echo hi > /etc/hi.txt"'
show 'ls agent private.txt'
show 'cat agent/notes.txt'
