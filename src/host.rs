//! The real machine: programs, network packets and the clock.

use std::io;
use std::net::{Ipv4Addr, SocketAddrV4};
use std::process::Command;
use std::thread;
use std::time::Duration;

use socket2::{Domain, Socket, Type};

use crate::System;

/// The discard port: whatever listens there ignores what it gets.
const DISCARD_PORT: u16 = 9;

pub struct Host;

impl System for Host {
    fn probe(&self, interface: &str, ip: Ipv4Addr) -> io::Result<()> {
        let socket = Socket::new(Domain::IPV4, Type::DGRAM, None)?;
        socket.bind_device(Some(interface.as_bytes()))?;
        socket.send_to(&[0], &SocketAddrV4::new(ip, DISCARD_PORT).into())?;
        Ok(())
    }

    fn pause(&self) {
        thread::sleep(Duration::from_millis(200));
    }

    fn run(&self, program: &str, args: &[&str]) -> io::Result<String> {
        let output = Command::new(program)
            .args(args)
            .env("LC_ALL", "C")
            .output()
            .map_err(|error| io::Error::new(error.kind(), format!("{program}: {error}")))?;
        if !output.status.success() {
            let message = String::from_utf8_lossy(&output.stderr);
            return Err(io::Error::other(format!("{program}: {}", message.trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::net::UdpSocket;
    use std::time::Instant;

    use super::*;

    #[test]
    fn run_returns_what_the_program_prints() {
        assert_eq!(Host.run("echo", &["a", "b"]).unwrap(), "a b\n");
    }

    #[test]
    fn run_uses_untranslated_output() {
        assert_eq!(Host.run("sh", &["-c", "echo $LC_ALL"]).unwrap(), "C\n");
    }

    #[test]
    fn run_reports_the_programs_own_error() {
        assert_eq!(Host.run("sh", &["-c", "echo broken >&2; exit 1"]).unwrap_err().to_string(), "sh: broken");
    }

    #[test]
    fn run_names_a_program_that_is_missing() {
        assert!(Host.run("no-such-program", &[]).unwrap_err().to_string().starts_with("no-such-program: "));
    }

    #[test]
    fn probe_sends_a_packet_to_the_discard_port() {
        let listener = UdpSocket::bind(("127.0.0.1", DISCARD_PORT)).unwrap();
        listener.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
        Host.probe("lo", Ipv4Addr::LOCALHOST).unwrap();
        listener.recv(&mut [0; 8]).unwrap();
    }

    #[test]
    fn unknown_interface_is_an_error() {
        assert!(Host.probe("nope0", Ipv4Addr::LOCALHOST).is_err());
    }

    #[test]
    fn pause_waits_a_moment() {
        let start = Instant::now();
        Host.pause();
        assert!(start.elapsed() >= Duration::from_millis(100));
    }
}
