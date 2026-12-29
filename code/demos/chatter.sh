# chatter: as soon as a card is up, packets nobody asked for go out on it:
# the kernel's own (IPv6, IGMP), and mDNS from systemd-resolved, a program.
# khidki net --chatter prints the first packet of each kind not for 10.0.0.2.
tidy_up() { sudo ip tuntap del dev tun0 mode tun; }
quietly 'sudo ip tuntap del dev tun0 mode tun'
quietly 'sudo ip tuntap add dev tun0 mode tun user $USER'
quietly 'sudo ip address add 10.0.0.1/24 dev tun0 && sudo ip link set tun0 up'
start khidki net tun0 --chatter
wait_for 'port 5353' # the last kind to come, after a second or two
stop
