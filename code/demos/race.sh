# race: khidki race changes its path between ~/agent/notes.txt and
# ~/private.txt while it opens it. If the referee lets an allowed call go
# on (--continue), the kernel reads the path again, maybe changed. If the
# referee opens the file itself and hands it over, it cannot be fooled.
quietly 'rm -rf agent && mkdir agent && echo "first note" > agent/notes.txt'
quietly 'echo "private" > private.txt'
show 'khidki race'
show 'khidki referee --continue --quiet khidki race'
show 'khidki referee --quiet khidki race'
