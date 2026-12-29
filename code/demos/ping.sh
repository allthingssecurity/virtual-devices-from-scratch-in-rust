# ping: one root step makes a network card that belongs to you; from then
# on khidki runs as you, and is the computer 10.0.0.2 behind the card.
tidy_up() { sudo ip tuntap del dev tun0 mode tun; }
quietly 'sudo ip tuntap del dev tun0 mode tun'
show 'sudo ip tuntap add dev tun0 mode tun user $USER'
show 'sudo ip address add 10.0.0.1/24 dev tun0'
show 'sudo ip link set tun0 up'
show 'ip -4 -brief address show tun0'
start khidki net tun0
show 'ip -4 -brief address show tun0'
show 'ping -c 3 -i 0.2 10.0.0.2'
show "echo 'hello over udp' | nc -u -w 1 10.0.0.2 7"
stop
show 'ip -4 -brief address show tun0'
