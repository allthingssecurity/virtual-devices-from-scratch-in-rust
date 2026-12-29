# evtest: a reader that is not ours (the evtest program) sees khidki's
# keyboard like any other. Its times are cut off: they change every run.
start sudo khidki keys hi
EV=$(grep -o '/dev/input/event[0-9]*' "$LOG" | tail -1)
show "sudo evtest --grab $EV 2>/dev/null | grep -e '^Input device name' -e '^Event: .*EV_KEY' | cut -d, -f2-"
wait_end
