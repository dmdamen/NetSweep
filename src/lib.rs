//! Finds every device on the local IPv4 network.
//!
//! No special rights needed: a small UDP packet to each address makes the kernel ask the network
//! who has it (ARP), and the kernel's neighbour table then tells who answered. Devices cannot
//! hide from that with a firewall, as they can from a ping.

pub mod host;

use std::collections::BTreeMap;
use std::io;
use std::net::Ipv4Addr;
use std::thread;

pub const HELP: &str = "\
List the IP address, MAC address and name of every device on the local network.

Usage: netsweep [INTERFACE]

INTERFACE is the network interface to sweep, such as eth0 or wlan0.
Default: the one that leads to the internet.
";

/// Addresses swept at once: well within the kernel's neighbour table (1024 entries).
const BATCH: usize = 256;
/// How often to look at the neighbour table before giving up on addresses still undecided.
/// The kernel needs up to 8 seconds to drop a device that has just left.
const MAX_POLLS: usize = 50;
/// Larger networks would take more than a quarter of an hour.
const MIN_PREFIX: u32 = 16;
/// Name lookups wait this many seconds; devices that answer do so within milliseconds.
const NAME_TIMEOUT: &str = "2";

/// What a sweep needs from the machine it runs on.
pub trait System: Sync {
    /// Sends something to `ip` through `interface`, so that the kernel looks up its MAC address.
    fn probe(&self, interface: &str, ip: Ipv4Addr) -> io::Result<()>;
    /// Waits a moment before the next look at the neighbour table.
    fn pause(&self);
    /// Runs a program and returns its output.
    fn run(&self, program: &str, args: &[&str]) -> io::Result<String>;
}

#[derive(Debug, PartialEq, Eq)]
struct Device {
    ip: Ipv4Addr,
    mac: String,
    name: Option<String>,
}

/// The whole command: arguments in, text for the terminal out.
pub fn cli(args: &[String], system: &dyn System) -> io::Result<String> {
    let devices = match args {
        [flag] if flag == "-h" || flag == "--help" => return Ok(HELP.into()),
        [] => {
            // The first route is the preferred one.
            let routes = system.run("ip", &["-4", "route", "show", "default"])?;
            let interface = word_after(&routes, "dev")
                .ok_or_else(|| io::Error::other("no network connection; name an interface to sweep"))?;
            sweep(system, interface)?
        }
        [interface] if !interface.starts_with('-') => sweep(system, interface)?,
        _ => return Err(io::Error::other(format!("wrong arguments\n\n{HELP}"))),
    };
    Ok(render(&devices))
}

/// Every device on the network of `interface`, this machine included, ordered by address.
fn sweep(system: &dyn System, interface: &str) -> io::Result<Vec<Device>> {
    let fail = |message: &str| io::Error::other(format!("{interface}: {message}"));
    let addresses = system.run("ip", &["-4", "-o", "addr", "show", "dev", interface])?;
    let (own_ip, prefix) = word_after(&addresses, "inet")
        .and_then(|network| network.split_once('/'))
        .and_then(|(ip, prefix)| Some((ip.parse().ok()?, prefix.parse().ok()?)))
        .ok_or_else(|| fail("no IPv4 network"))?;
    if !(MIN_PREFIX..=30).contains(&prefix) {
        return Err(fail(&format!("cannot sweep a /{prefix} network, only /{MIN_PREFIX} to /30")));
    }
    let link = system.run("ip", &["-o", "link", "show", "dev", interface])?;
    let own_mac = word_after(&link, "link/ether").ok_or_else(|| fail("not an Ethernet or Wi-Fi network"))?;
    let own_name = clean(&system.run("uname", &["-n"])?);

    let mut devices = vec![Device { ip: own_ip, mac: own_mac.into(), name: own_name }];
    for batch in other_hosts(own_ip, prefix).chunks(BATCH) {
        let present = sweep_batch(system, interface, batch)?;
        devices.extend(thread::scope(|scope| {
            let lookups: Vec<_> = present
                .into_iter()
                .map(|(ip, mac)| scope.spawn(move || Device { ip, mac, name: device_name(system, ip) }))
                .collect();
            lookups.into_iter().map(|lookup| lookup.join().expect("name lookup panicked")).collect::<Vec<_>>()
        }));
    }
    devices.sort_by_key(|device| device.ip);
    Ok(devices)
}

/// The addresses in `batch` that answer, with their MAC addresses.
fn sweep_batch(system: &dyn System, interface: &str, batch: &[Ipv4Addr]) -> io::Result<Vec<(Ipv4Addr, String)>> {
    for ip in batch {
        system.probe(interface, *ip)?;
    }
    let mut table = BTreeMap::new();
    for _ in 0..MAX_POLLS {
        system.pause();
        table = neighbours(&system.run("ip", &["-4", "neigh", "show", "dev", interface])?);
        table.retain(|ip, _| batch.contains(ip));
        if !table.values().any(|neighbour| *neighbour == Neighbour::Undecided) {
            break;
        }
    }
    let present = table.into_iter().filter_map(|(ip, neighbour)| match neighbour {
        Neighbour::Present(mac) => Some((ip, mac)),
        Neighbour::Undecided => None,
    });
    Ok(present.collect())
}

/// The word after `key`, as in `ip`'s "key value key value" output.
fn word_after<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.split_whitespace().skip_while(|word| *word != key).nth(1)
}

/// All addresses a device can have on the network of `ip`, without `ip` itself.
fn other_hosts(ip: Ipv4Addr, prefix: u32) -> Vec<Ipv4Addr> {
    let size = 1 << (32 - prefix);
    let network = ip.to_bits() / size * size;
    (network + 1..network + size - 1).map(Ipv4Addr::from_bits).filter(|host| *host != ip).collect()
}

#[derive(Debug, PartialEq, Eq)]
enum Neighbour {
    /// The kernel is still waiting for an answer.
    Undecided,
    /// Answered, with this MAC address.
    Present(String),
}

/// Reads `ip neigh show`; addresses that did not answer are left out.
fn neighbours(table: &str) -> BTreeMap<Ipv4Addr, Neighbour> {
    let read = |line: &str| {
        let ip = line.split_whitespace().next()?.parse().ok()?;
        let neighbour = match line.split_whitespace().last()? {
            "INCOMPLETE" | "DELAY" | "PROBE" => Neighbour::Undecided,
            // A probe takes an entry out of STALE, so this one answered since and then went quiet.
            "REACHABLE" | "STALE" | "PERMANENT" => Neighbour::Present(word_after(line, "lladdr")?.into()),
            _ => return None,
        };
        Some((ip, neighbour))
    };
    table.lines().filter_map(read).collect()
}

/// Asks the system's resolver (usually the router's DNS), then the device itself over mDNS, then
/// over NetBIOS (Windows, printers). A lookup that fails, or whose program is missing, is skipped.
fn device_name(system: &dyn System, ip: Ipv4Addr) -> Option<String> {
    let ip = ip.to_string();
    let second_word = |output: String| clean(output.split_whitespace().nth(1)?);
    let dns = system.run("getent", &["hosts", &ip]).ok().and_then(second_word);
    // systemd calls the router _gateway, whatever its real name.
    if dns.as_deref().is_some_and(|name| name != "_gateway") {
        return dns;
    }
    let ask = |program, flag| system.run("timeout", &[NAME_TIMEOUT, program, flag, &ip]).ok();
    ask("avahi-resolve", "-a")
        .and_then(second_word)
        .or_else(|| ask("nmblookup", "-A").and_then(|status| clean(netbios_name(&status)?)))
        .or(dns)
}

/// The machine name in `nmblookup -A` output: the first `<00>` entry that is not a group.
fn netbios_name(status: &str) -> Option<&str> {
    let line = status.lines().find(|line| line.contains("<00>") && !line.contains("<GROUP>"))?;
    line.split("<00>").next()
}

/// Names come from other devices: drop control characters, which could drive the terminal.
fn clean(name: &str) -> Option<String> {
    let name: String = name.chars().filter(|c| !c.is_control()).collect();
    let name = name.trim();
    (!name.is_empty()).then(|| name.into())
}

fn render(devices: &[Device]) -> String {
    let rows = devices.iter().map(|d| (d.ip.to_string(), d.mac.as_str(), d.name.as_deref().unwrap_or("-")));
    let rows: Vec<_> = [("IP".to_string(), "MAC", "NAME")].into_iter().chain(rows).collect();
    let width = rows.iter().map(|(ip, ..)| ip.len()).max().unwrap_or(0);
    rows.iter().map(|(ip, mac, name)| format!("{ip:<width$}  {mac:<17}  {name}\n")).collect()
}

#[cfg(test)]
mod tests;
