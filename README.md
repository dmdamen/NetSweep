# NetSweep

Command-line tool that lists the IP address, MAC address and name of every device on your local network.

```
$ netsweep
IP           MAC                NAME
192.0.2.1    02:00:00:00:00:01  _gateway
192.0.2.12   02:00:00:00:00:0c  printer.home
192.0.2.130  02:00:00:00:00:82  -
```

`netsweep` sweeps the network that leads to the internet; `netsweep wlan0` sweeps that of another
interface. It needs no root rights. A sweep of a /24 network takes about 10 seconds.

## How it works

- A small UDP packet to every address makes the kernel ask who has it (ARP). The kernel's neighbour
  table then tells who answered. Devices that ignore pings show up too.
- Names come from the system's resolver (usually the router's DNS), then mDNS (`avahi-resolve`), then
  NetBIOS (`nmblookup`). The last two are skipped when not installed. `-` means nobody knew a name.

## Limits

- Linux only, IPv4 only, networks from /16 to /30.
- Only the network this machine is directly connected to: MAC addresses do not cross routers.
- Phones that sleep may miss a sweep, and many phones use a random MAC address per network.

## Development

Everything runs in a podman container; nothing is installed on the host.

```
./dev test          run the tests
./dev check         lint, coverage (95% minimum) and mutation tests; run before every commit
./dev run-local     build in the container, run on this machine
./dev install       install to ~/.local/bin/netsweep
```

`./dev` lists all commands. `./dev run` sees only the container's own network.

## License

GPL-2.0-only. See [LICENSE](LICENSE).
