use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};

use super::*;

/// A made-up machine: fixed program output, and a neighbour table per look.
#[derive(Default)]
struct Fake {
    output: HashMap<String, String>,
    /// Successive answers to `ip neigh`; the last one repeats.
    tables: Vec<String>,
    looks: AtomicUsize,
    pauses: AtomicUsize,
    probed: Mutex<Vec<Ipv4Addr>>,
}

const NEIGH: &str = "ip -4 neigh show dev eth0";

impl Fake {
    fn new(address: &str, tables: &[&str]) -> Self {
        Fake { tables: tables.iter().map(|t| t.to_string()).collect(), ..Fake::default() }
            .with("ip -4 -o addr show dev eth0", &format!("2: eth0    inet {address} brd x scope global eth0\n"))
            .with("ip -o link show dev eth0", "2: eth0: <UP> mtu 1500\\    link/ether 02:00:00:00:00:03 brd ff\n")
            .with("uname -n", "desk\n")
    }

    fn with(mut self, command: &str, output: &str) -> Self {
        self.output.insert(command.into(), output.into());
        self
    }
}

impl System for Fake {
    fn probe(&self, interface: &str, ip: Ipv4Addr) -> io::Result<()> {
        assert_eq!(interface, "eth0");
        self.probed.lock().unwrap().push(ip);
        Ok(())
    }

    fn pause(&self) {
        self.pauses.fetch_add(1, Ordering::Relaxed);
    }

    fn run(&self, program: &str, args: &[&str]) -> io::Result<String> {
        let command = format!("{program} {}", args.join(" "));
        if command == NEIGH {
            let look = self.looks.fetch_add(1, Ordering::Relaxed);
            return Ok(self.tables[look.min(self.tables.len() - 1)].clone());
        }
        self.output.get(&command).cloned().ok_or_else(|| io::Error::other(format!("no fake for: {command}")))
    }
}

fn ip(text: &str) -> Ipv4Addr {
    text.parse().unwrap()
}

fn device(address: &str, mac: &str, name: Option<&str>) -> Device {
    Device { ip: ip(address), mac: mac.into(), name: name.map(Into::into) }
}

#[test]
fn help_is_shown_on_request() {
    for flag in ["-h", "--help"] {
        assert_eq!(cli(&[flag.into()], &Fake::default()).unwrap(), HELP);
    }
}

#[test]
fn wrong_arguments_are_refused() {
    for args in [vec!["--nope".to_string()], vec!["eth0".into(), "eth1".into()]] {
        let error = cli(&args, &Fake::default()).unwrap_err().to_string();
        assert!(error.contains("Usage: netsweep [INTERFACE]"), "{error}");
    }
}

const ROUTES: &str = "ip -4 route show default";

#[test]
fn cli_sweeps_the_named_interface_or_else_the_default_one() {
    let table = "IP         MAC                NAME\n192.0.2.3  02:00:00:00:00:03  desk\n";
    let named = Fake::new("192.0.2.3/30", &[""]);
    assert_eq!(cli(&["eth0".into()], &named).unwrap(), table);
    let default = Fake::new("192.0.2.3/30", &[""]).with(ROUTES, "default via 192.0.2.1 dev eth0 metric 100\n");
    assert_eq!(cli(&[], &default).unwrap(), table);
}

#[test]
fn cli_without_any_network_says_so() {
    let error = cli(&[], &Fake::default().with(ROUTES, "")).unwrap_err().to_string();
    assert_eq!(error, "no network connection; name an interface to sweep");
}

#[test]
fn first_value_of_a_key_is_found() {
    let routes = "default via 192.0.2.1 dev eth0 metric 100\ndefault via 192.0.2.1 dev wlan0 metric 600\n";
    assert_eq!(word_after(routes, "dev"), Some("eth0"));
    assert_eq!(word_after(routes, "src"), None);
}

#[test]
fn other_hosts_leaves_out_network_broadcast_and_self() {
    assert_eq!(other_hosts(ip("192.0.2.2"), 29), ["1", "3", "4", "5", "6"].map(|n| ip(&format!("192.0.2.{n}"))));
    assert_eq!(other_hosts(ip("10.1.2.3"), 16).len(), 65533);
}

#[test]
fn neighbours_are_read_by_state() {
    let table = "192.0.2.1 lladdr 02:00:00:00:00:01 REACHABLE\n\
                 192.0.2.2 lladdr 02:00:00:00:00:02 STALE\n\
                 192.0.2.4 lladdr 02:00:00:00:00:04 PERMANENT\n\
                 192.0.2.5 lladdr 02:00:00:00:00:05 DELAY\n\
                 192.0.2.6 lladdr 02:00:00:00:00:06 PROBE\n\
                 192.0.2.7 INCOMPLETE\n\
                 192.0.2.8 FAILED\n\
                 192.0.2.9 lladdr 02:00:00:00:00:09 FAILED\n\
                 nonsense\n\n";
    let present = |n: u8| (Ipv4Addr::new(192, 0, 2, n), Neighbour::Present(format!("02:00:00:00:00:0{n}")));
    let undecided = |n: u8| (Ipv4Addr::new(192, 0, 2, n), Neighbour::Undecided);
    assert_eq!(
        neighbours(table),
        BTreeMap::from([present(1), present(2), present(4), undecided(5), undecided(6), undecided(7)])
    );
}

#[test]
fn sweep_probes_everyone_and_lists_who_answered_in_order() {
    let fake = Fake::new(
        "192.0.2.3/29",
        &[
            "192.0.2.5 INCOMPLETE\n192.0.2.1 INCOMPLETE\n",
            "192.0.2.5 lladdr 02:00:00:00:00:05 REACHABLE\n192.0.2.1 lladdr 02:00:00:00:00:01 REACHABLE\n\
             192.0.2.4 FAILED\n203.0.113.9 lladdr 02:00:00:00:00:99 REACHABLE\n",
        ],
    )
    .with("getent hosts 192.0.2.1", "192.0.2.1       router.example\n");
    assert_eq!(
        sweep(&fake, "eth0").unwrap(),
        [
            device("192.0.2.1", "02:00:00:00:00:01", Some("router.example")),
            device("192.0.2.3", "02:00:00:00:00:03", Some("desk")),
            device("192.0.2.5", "02:00:00:00:00:05", None),
        ]
    );
    assert_eq!(*fake.probed.lock().unwrap(), other_hosts(ip("192.0.2.3"), 29));
    // One pause before each look: answers need a moment.
    assert_eq!(fake.pauses.into_inner(), 2);
}

#[test]
fn sweep_gives_up_on_addresses_that_stay_undecided() {
    let fake = Fake::new("192.0.2.3/29", &["192.0.2.5 INCOMPLETE\n"]);
    assert_eq!(sweep(&fake, "eth0").unwrap().len(), 1);
    assert_eq!(fake.looks.into_inner(), MAX_POLLS);
}

#[test]
fn sweep_does_not_wait_for_addresses_outside_the_batch() {
    let fake = Fake::new("192.0.2.3/29", &["203.0.113.9 INCOMPLETE\n"]);
    sweep(&fake, "eth0").unwrap();
    assert_eq!(fake.looks.into_inner(), 1);
}

#[test]
fn large_networks_are_swept_in_batches() {
    let fake = Fake::new("10.0.0.1/22", &["10.0.3.9 lladdr 02:00:00:00:00:09 REACHABLE\n"]);
    assert_eq!(sweep(&fake, "eth0").unwrap()[1], device("10.0.3.9", "02:00:00:00:00:09", None));
    assert_eq!(fake.looks.into_inner(), 4);
}

#[test]
fn networks_that_cannot_be_swept_are_errors() {
    for address in ["10.0.0.1/15", "10.0.0.1/31", "10.0.0.1/32", "10.0.0.1"] {
        let error = sweep(&Fake::new(address, &[""]), "eth0").unwrap_err().to_string();
        assert!(error.starts_with("eth0: "), "{address}: {error}");
    }
    assert!(sweep(&Fake::new("10.0.0.1/16", &[""]), "eth0").is_ok());
    let no_address = Fake::new("", &[""]).with("ip -4 -o addr show dev eth0", "");
    assert_eq!(sweep(&no_address, "eth0").unwrap_err().to_string(), "eth0: no IPv4 network");
    let no_mac = Fake::new("10.0.0.1/24", &[""]).with("ip -o link show dev eth0", "5: eth0: <UP> link/none\n");
    assert_eq!(sweep(&no_mac, "eth0").unwrap_err().to_string(), "eth0: not an Ethernet or Wi-Fi network");
}

const DNS: &str = "getent hosts 192.0.2.1";
const MDNS: &str = "timeout 2 avahi-resolve -a 192.0.2.1";
const NETBIOS: &str = "timeout 2 nmblookup -A 192.0.2.1";
const NETBIOS_STATUS: &str = "Looking up status of 192.0.2.1\n\
    \tWORKGROUP       <00> - <GROUP> B <ACTIVE> \n\
    \tPRINTER         <20> -         B <ACTIVE> \n\
    \tPRINTER ONE     <00> -         B <ACTIVE> <PERMANENT> \n\n\
    \tMAC Address = 02-00-00-00-00-01\n";

fn name_of(answers: &[(&str, &str)]) -> Option<String> {
    let fake = answers.iter().fold(Fake::default(), |fake, (command, output)| fake.with(command, output));
    device_name(&fake, ip("192.0.2.1"))
}

#[test]
fn name_sources_are_tried_in_order() {
    let dns = (DNS, "192.0.2.1       router.example router\n");
    let mdns = (MDNS, "192.0.2.1\tbox.local\n");
    let netbios = (NETBIOS, NETBIOS_STATUS);
    assert_eq!(name_of(&[dns, mdns, netbios]).unwrap(), "router.example");
    assert_eq!(name_of(&[mdns, netbios]).unwrap(), "box.local");
    assert_eq!(name_of(&[(MDNS, ""), netbios]).unwrap(), "PRINTER ONE");
    assert_eq!(name_of(&[(NETBIOS, "No reply from 192.0.2.1\n")]), None);
}

#[test]
fn a_real_name_beats_the_systems_gateway_alias() {
    let alias = (DNS, "192.0.2.1       _gateway\n");
    assert_eq!(name_of(&[alias, (MDNS, "192.0.2.1\tbox.local\n")]).unwrap(), "box.local");
    assert_eq!(name_of(&[alias]).unwrap(), "_gateway");
}

#[test]
fn names_cannot_control_the_terminal() {
    assert_eq!(clean("a\u{1b}[31mb\u{9b}c").unwrap(), "a[31mbc");
    assert_eq!(clean(" \u{7} "), None);
}

#[test]
fn table_is_aligned() {
    let devices =
        [device("192.0.2.1", "02:00:00:00:00:01", Some("router")), device("192.0.2.100", "02:00:00:00:00:02", None)];
    assert_eq!(
        render(&devices),
        "IP           MAC                NAME\n\
         192.0.2.1    02:00:00:00:00:01  router\n\
         192.0.2.100  02:00:00:00:00:02  -\n"
    );
}
