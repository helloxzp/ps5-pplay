//! LAN discovery (SRCH) and wake-up (WAKEUP) over UDP.
//!
//! Wire format: HTTP-like text, `\n` line endings, NUL-terminated datagram.
//! Console replies `HTTP/1.1 200 Ok` (ready) or `HTTP/1.1 620 Server Standby`.

use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const PORT_PS4: u16 = 987;
pub const PORT_PS5: u16 = 9302;
pub const PROTO_PS4: &str = "00020020";
pub const PROTO_PS5: &str = "00030010";
const LOCAL_PORTS: std::ops::RangeInclusive<u16> = 9303..=9319;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Console {
    Ps4,
    Ps5,
}

impl Console {
    pub fn port(self) -> u16 {
        match self {
            Console::Ps4 => PORT_PS4,
            Console::Ps5 => PORT_PS5,
        }
    }
    pub fn proto(self) -> &'static str {
        match self {
            Console::Ps4 => PROTO_PS4,
            Console::Ps5 => PROTO_PS5,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostState {
    Ready,
    Standby,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Host {
    pub addr: IpAddr,
    pub state: HostState,
    pub host_name: Option<String>,
    pub host_type: Option<String>,
    pub host_id: Option<String>,
    pub host_request_port: Option<u16>,
    pub system_version: Option<String>,
    pub protocol_version: Option<String>,
    pub running_app_titleid: Option<String>,
    pub running_app_name: Option<String>,
}

impl Host {
    pub fn console(&self) -> Console {
        if self.protocol_version.as_deref() == Some(PROTO_PS5) {
            Console::Ps5
        } else {
            Console::Ps4
        }
    }
}

pub fn srch_packet(console: Console) -> Vec<u8> {
    let mut p = format!(
        "SRCH * HTTP/1.1\ndevice-discovery-protocol-version:{}\n",
        console.proto()
    )
    .into_bytes();
    p.push(0);
    p
}

/// `credential` is the registration key parsed as hex.
pub fn wakeup_packet(console: Console, credential: u64) -> Vec<u8> {
    let mut p = format!(
        "WAKEUP * HTTP/1.1\nclient-type:vr\nauth-type:R\nmodel:w\napp-type:r\n\
         user-credential:{credential}\ndevice-discovery-protocol-version:{}\n",
        console.proto()
    )
    .into_bytes();
    p.push(0);
    p
}

/// Parse a discovery reply. Returns `None` for anything that isn't a valid response.
pub fn parse_response(addr: IpAddr, buf: &[u8]) -> Option<Host> {
    let end = buf.iter().position(|&b| b == 0).unwrap_or(buf.len());
    let text = std::str::from_utf8(&buf[..end]).ok()?;
    let mut lines = text.lines();
    let status = lines.next()?.strip_prefix("HTTP/1.1 ")?;
    let code: u16 = status.split_whitespace().next()?.parse().ok()?;
    let mut h = Host {
        addr,
        state: match code {
            200 => HostState::Ready,
            620 => HostState::Standby,
            _ => HostState::Unknown,
        },
        host_name: None,
        host_type: None,
        host_id: None,
        host_request_port: None,
        system_version: None,
        protocol_version: None,
        running_app_titleid: None,
        running_app_name: None,
    };
    for line in lines {
        let Some((k, v)) = line.split_once(':') else { continue };
        let v = Some(v.trim().to_owned());
        match k.trim() {
            "host-name" => h.host_name = v,
            "host-type" => h.host_type = v,
            "host-id" => h.host_id = v,
            "host-request-port" => h.host_request_port = v.and_then(|s| s.parse().ok()),
            "system-version" => h.system_version = v,
            "device-discovery-protocol-version" => h.protocol_version = v,
            "running-app-titleid" => h.running_app_titleid = v,
            "running-app-name" => h.running_app_name = v,
            _ => {}
        }
    }
    Some(h)
}

/// [`LOCAL_PORTS`] in the order to try them: from the one after `prev`, wrapping, without
/// `prev` itself. The whole range in order with `None` or a `prev` outside it.
fn ports_after(prev: Option<u16>) -> impl Iterator<Item = u16> {
    let ports = LOCAL_PORTS;
    let start = prev.filter(|p| ports.contains(p)).map_or(0, |p| usize::from(p - ports.start()) + 1);
    ports.clone().cycle().skip(start).take(ports.len()).filter(move |&p| Some(p) != prev)
}

/// A socket on the first free port of [`ports_after`]`(prev)`, or on any free port when the
/// whole range is taken.
fn bind(prev: Option<u16>) -> io::Result<UdpSocket> {
    for port in ports_after(prev) {
        if let Ok(s) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) {
            return Ok(s);
        }
    }
    UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0))
}

/// Sends from one local port with no console found before the search moves to the next port.
/// A PS5 can stop answering one source port while it answers the others (live, PS5 Pro,
/// 2026-11-27: unicast from 9303 got nothing for minutes, 9304 and up were answered at once).
const SILENT_SENDS: u32 = 2;

/// `sock` replaced by one on the next local port, with the same options. Keeps `sock` on error.
fn next_port(sock: &mut UdpSocket) {
    let prev = sock.local_addr().ok().map(|a| a.port());
    if let Ok(s) = bind(prev)
        && s.set_broadcast(sock.broadcast().unwrap_or(false)).is_ok()
    {
        *sock = s;
    }
}

/// Broadcast SRCH for both PS4 and PS5 (or unicast to `target`) and collect replies.
/// Re-sends every 250 ms so a single lost datagram doesn't hide a console.
/// Always waits the full `timeout`; [`probe`] returns as soon as one known console answers.
///
/// The broadcast goes to 255.255.255.255, which leaves by the default route's interface
/// only, and to each subnet this device is on: a console cabled to the Mac's shared Ethernet
/// beside its Wi-Fi answers the second and never hears the first.
pub fn discover(target: Option<IpAddr>, timeout: Duration) -> io::Result<Vec<Host>> {
    let dests: Vec<IpAddr> = match target {
        Some(ip) => vec![ip],
        None => std::iter::once(Ipv4Addr::BROADCAST).chain(net::broadcast_addresses()).map(IpAddr::V4).collect(),
    };
    search(&dests, [PORT_PS5, PORT_PS4], timeout, None)
}

/// Unicast SRCH to `ip` and return its first parsable reply, or `None` after `timeout`.
/// Re-sends every 250 ms like [`discover`]. Replies from other addresses are ignored.
pub fn probe(ip: IpAddr, timeout: Duration) -> io::Result<Option<Host>> {
    probe_ports(ip, [PORT_PS5, PORT_PS4], timeout)
}

/// [`probe`] with the destination ports (PS5, PS4) given, so tests can run a fake console.
fn probe_ports(ip: IpAddr, ports: [u16; 2], timeout: Duration) -> io::Result<Option<Host>> {
    Ok(search(&[ip], ports, timeout, Some(ip))?.into_iter().find(|h| h.addr == ip))
}

/// SRCH to `dest` on `ports` (PS5's first) until `timeout`, or until a reply from `until`.
fn search(dests: &[IpAddr], ports: [u16; 2], timeout: Duration, until: Option<IpAddr>) -> io::Result<Vec<Host>> {
    let mut sock = bind(None)?;
    sock.set_broadcast(true)?;
    let deadline = Instant::now() + timeout;
    let mut next_send = Instant::now();
    let mut found: Vec<Host> = Vec::new();
    let mut sends = 0;
    // A reply is a few hundred bytes; room for a long running-app name.
    let mut buf = [0u8; 2048];

    while Instant::now() < deadline {
        if Instant::now() >= next_send {
            if found.is_empty() && sends == SILENT_SENDS {
                next_port(&mut sock);
                sends = 0;
            }
            sends += 1;
            for &dest in dests {
                for (c, port) in [Console::Ps5, Console::Ps4].into_iter().zip(ports) {
                    // Ignore per-send errors (e.g. no PS4 listener); replies are what matter.
                    let _ = sock.send_to(&srch_packet(c), SocketAddr::new(dest, port));
                }
            }
            next_send = Instant::now() + Duration::from_millis(250);
        }
        let wait = deadline
            .min(next_send)
            .saturating_duration_since(Instant::now())
            .max(Duration::from_millis(1));
        sock.set_read_timeout(Some(wait))?;
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if let Some(h) = parse_response(from.ip(), &buf[..n]) {
                    let done = until == Some(h.addr);
                    match found.iter_mut().find(|x| x.addr == h.addr) {
                        Some(existing) => *existing = h,
                        None => found.push(h),
                    }
                    if done {
                        break;
                    }
                }
            }
            // ConnectionReset: Windows reports ICMP port-unreachable (no PS4 listener) here.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::ConnectionReset
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// An IPv4 range in CIDR form, e.g. `192.168.1.0/24`, for [`discover_sweep`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Subnet {
    net: Ipv4Addr,
    prefix: u8,
}

impl Subnet {
    /// Smallest prefix accepted: a /22 is 1022 hosts. Wider ranges are refused
    /// so a typo can't turn into a sweep of 65k addresses.
    pub const MIN_PREFIX: u8 = 22;

    /// Parses `a.b.c.d/n`. Host bits are cleared, so `192.168.1.7/24` is `192.168.1.0/24`.
    /// A bare address is a /32.
    pub fn parse(s: &str) -> Option<Subnet> {
        let (ip, prefix) = match s.trim().split_once('/') {
            Some((ip, p)) => (ip, p.parse().ok()?),
            None => (s.trim(), 32),
        };
        let ip: Ipv4Addr = ip.parse().ok()?;
        if !(Self::MIN_PREFIX..=32).contains(&prefix) {
            return None;
        }
        Some(Subnet { net: Ipv4Addr::from(u32::from(ip) & Self::mask(prefix)), prefix })
    }

    fn mask(prefix: u8) -> u32 {
        if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) }
    }

    /// Addresses to probe. Skips the network and broadcast addresses, except on
    /// /31 and /32 where every address is a host.
    pub fn hosts(&self) -> impl Iterator<Item = Ipv4Addr> {
        let first = u32::from(self.net);
        let last = first | !Self::mask(self.prefix);
        let (lo, hi) = if self.prefix >= 31 { (first, last) } else { (first + 1, last - 1) };
        (lo..=hi).map(Ipv4Addr::from)
    }
}

impl std::fmt::Display for Subnet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}", self.net, self.prefix)
    }
}

/// Hosts probed per pacing tick, and the tick length: 16 hosts × 2 consoles
/// every 10 ms, so a /24 takes about 160 ms instead of one 508-datagram burst.
const SWEEP_BATCH: usize = 16;
const SWEEP_TICK: Duration = Duration::from_millis(10);
/// A full pass repeats at most this often, so a lost datagram doesn't hide a console.
const SWEEP_PASS: Duration = Duration::from_secs(1);

/// Upper bound on addresses one sweep probes (four /22s).
pub const MAX_SWEEP_HOSTS: usize = 4096;

/// Unicast SRCH to every host in `subnets`, for networks where broadcast doesn't
/// reach the console (VLANs, mesh Wi-Fi, a VPN). Sends are paced; replies are
/// collected until `timeout`. Self-contained so it can move to net (ADR-2).
/// More than [`MAX_SWEEP_HOSTS`] addresses is `InvalidInput`.
pub fn discover_sweep(subnets: &[Subnet], timeout: Duration) -> io::Result<Vec<Host>> {
    let mut targets: Vec<Ipv4Addr> = subnets.iter().flat_map(Subnet::hosts).collect();
    targets.sort_unstable();
    targets.dedup();
    if targets.len() > MAX_SWEEP_HOSTS {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "sweep covers more than 4096 hosts"));
    }

    let mut sock = bind(None)?;
    let deadline = Instant::now() + timeout;
    let mut found: Vec<Host> = Vec::new();
    let mut buf = [0u8; 1024];
    let mut cursor = 0;
    let mut pass_start = Instant::now();
    let mut next_send = Instant::now();
    let mut pass_done = false;

    while Instant::now() < deadline {
        if !targets.is_empty() && Instant::now() >= next_send {
            if cursor == targets.len() {
                cursor = 0;
                pass_start = (pass_start + SWEEP_PASS).max(Instant::now());
                pass_done = true;
            }
            if Instant::now() >= pass_start {
                // A whole pass and nothing found by the time the next one is due: it goes out
                // from another port. Not sooner: a PS5 in rest mode takes ~150 ms to answer
                // (live, iPad, 2026-11-29), and a reply to a closed port is lost.
                if pass_done && found.is_empty() {
                    next_port(&mut sock);
                }
                pass_done = false;
                let end = (cursor + SWEEP_BATCH).min(targets.len());
                for ip in &targets[cursor..end] {
                    for c in [Console::Ps5, Console::Ps4] {
                        // Unreachable hosts are expected; replies are what matter.
                        let _ = sock.send_to(&srch_packet(c), SocketAddr::new(IpAddr::V4(*ip), c.port()));
                    }
                }
                cursor = end;
                next_send = Instant::now() + SWEEP_TICK;
            } else {
                next_send = pass_start;
            }
        }
        let wake = if targets.is_empty() { deadline } else { deadline.min(next_send) };
        let wait = wake.saturating_duration_since(Instant::now()).max(Duration::from_millis(1));
        sock.set_read_timeout(Some(wait))?;
        match sock.recv_from(&mut buf) {
            Ok((n, from)) => {
                if let Some(h) = parse_response(from.ip(), &buf[..n]) {
                    match found.iter_mut().find(|x| x.addr == h.addr) {
                        Some(existing) => *existing = h,
                        None => found.push(h),
                    }
                }
            }
            // ConnectionReset: Windows reports ICMP port-unreachable from a probed host here.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::ConnectionReset
                ) => {}
            Err(e) => return Err(e),
        }
    }
    Ok(found)
}

/// The local port the last wake-up went out from (0: none yet).
static WAKE_PORT: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(0);

/// One wake-up packet, as chiaki sends it; the caller repeats it while it waits. Each goes out
/// from the local port after the last one's: nothing answers a wake-up, so a source port the
/// console ignores (see [`SILENT_SENDS`]) cannot be noticed. Three at once from three ports
/// went out here until 2026-12-16, when a PS5 woken that way left the network for minutes.
pub fn wakeup(host: IpAddr, console: Console, credential: u64) -> io::Result<()> {
    wakeup_to(SocketAddr::new(host, console.port()), &wakeup_packet(console, credential))
}

fn wakeup_to(dest: SocketAddr, packet: &[u8]) -> io::Result<()> {
    use std::sync::atomic::Ordering::Relaxed;
    let sock = bind(Some(WAKE_PORT.load(Relaxed)).filter(|&p| p != 0))?;
    WAKE_PORT.store(sock.local_addr().map_or(0, |a| a.port()), Relaxed);
    sock.set_broadcast(true)?;
    sock.send_to(packet, dest).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sweep_refuses_more_than_cap() {
        let five: Vec<Subnet> = (0..5).map(|i| Subnet::parse(&format!("10.0.{}.0/22", i * 4)).unwrap()).collect();
        let e = discover_sweep(&five, Duration::from_millis(1)).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::InvalidInput);
    }

    #[test]
    fn srch_matches_format() {
        assert_eq!(
            srch_packet(Console::Ps5),
            b"SRCH * HTTP/1.1\ndevice-discovery-protocol-version:00030010\n\0"
        );
    }

    #[test]
    fn wakeup_matches_format() {
        let p = wakeup_packet(Console::Ps5, 0x1234);
        assert_eq!(
            p,
            b"WAKEUP * HTTP/1.1\nclient-type:vr\nauth-type:R\nmodel:w\napp-type:r\n\
              user-credential:4660\ndevice-discovery-protocol-version:00030010\n\0"
        );
    }

    #[test]
    fn parses_standby_ps5() {
        let raw = b"HTTP/1.1 620 Server Standby\nhost-id:AABBCCDDEEFF\nhost-type:PS5\n\
                    host-name:Living Room\nhost-request-port:997\n\
                    device-discovery-protocol-version:00030010\nsystem-version:09050000\n\0";
        let h = parse_response("192.168.1.20".parse().unwrap(), raw).unwrap();
        assert_eq!(h.state, HostState::Standby);
        assert_eq!(h.console(), Console::Ps5);
        assert_eq!(h.host_name.as_deref(), Some("Living Room"));
        assert_eq!(h.host_request_port, Some(997));
    }

    #[test]
    fn subnet_parses_and_clears_host_bits() {
        assert_eq!(Subnet::parse("192.168.1.7/24").unwrap().to_string(), "192.168.1.0/24");
        assert_eq!(Subnet::parse(" 10.0.0.5 ").unwrap().to_string(), "10.0.0.5/32");
        assert!(Subnet::parse("10.0.0.0/16").is_none(), "wider than /22 is refused");
        assert!(Subnet::parse("10.0.0.0/33").is_none());
        assert!(Subnet::parse("10.0.0/24").is_none());
        assert!(Subnet::parse("10.0.0.0/x").is_none());
    }

    #[test]
    fn subnet_hosts_skip_network_and_broadcast() {
        let h: Vec<_> = Subnet::parse("192.168.1.0/24").unwrap().hosts().collect();
        assert_eq!(h.len(), 254);
        assert_eq!(h[0], Ipv4Addr::new(192, 168, 1, 1));
        assert_eq!(h[253], Ipv4Addr::new(192, 168, 1, 254));
        assert_eq!(Subnet::parse("10.0.0.0/22").unwrap().hosts().count(), 1022);
        assert_eq!(Subnet::parse("10.0.0.0/31").unwrap().hosts().count(), 2);
        let one: Vec<_> = Subnet::parse("10.0.0.9").unwrap().hosts().collect();
        assert_eq!(one, [Ipv4Addr::new(10, 0, 0, 9)]);
    }

    /// A fake PS5 on loopback answers the sweep. Skips if port 9302 is taken.
    #[test]
    fn sweep_finds_fake_console_on_loopback() {
        let Ok(console) = UdpSocket::bind((Ipv4Addr::LOCALHOST, PORT_PS5)) else { return };
        let responder = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            console.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let (n, from) = console.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], srch_packet(Console::Ps5));
            let reply = b"HTTP/1.1 200 Ok\nhost-type:PS5\nhost-name:Fake\n\
                          device-discovery-protocol-version:00030010\n\0";
            console.send_to(reply, from).unwrap();
        });
        let subnets = [Subnet::parse("127.0.0.1").unwrap()];
        let found = discover_sweep(&subnets, Duration::from_millis(500)).unwrap();
        responder.join().unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].host_name.as_deref(), Some("Fake"));
        assert_eq!(found[0].state, HostState::Ready);
    }

    /// A console slower to answer than one pass takes is still found: the socket its reply
    /// goes to stays open until the next pass is due.
    #[test]
    fn sweep_finds_a_console_that_answers_late() {
        let Ok(console) = UdpSocket::bind((Ipv4Addr::LOCALHOST, PORT_PS5)) else { return };
        let responder = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            console.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let (_, from) = console.recv_from(&mut buf).unwrap();
            std::thread::sleep(Duration::from_millis(200));
            let reply = b"HTTP/1.1 620 Server Standby\nhost-type:PS5\nhost-name:Slow\n\
                          device-discovery-protocol-version:00030010\n\0";
            console.send_to(reply, from).unwrap();
        });
        let subnets = [Subnet::parse("127.0.0.1").unwrap()];
        let found = discover_sweep(&subnets, Duration::from_millis(700)).unwrap();
        responder.join().unwrap();
        assert_eq!(found.len(), 1, "the late reply was lost");
        assert_eq!(found[0].host_name.as_deref(), Some("Slow"));
    }

    /// The probe returns on the fake console's reply instead of waiting out the timeout.
    #[test]
    fn probe_returns_on_first_reply() {
        let console = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = console.local_addr().unwrap().port();
        let responder = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            console.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            let (n, from) = console.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], srch_packet(Console::Ps5));
            let reply = b"HTTP/1.1 620 Server Standby\nhost-type:PS5\nhost-name:Fake\n\
                          device-discovery-protocol-version:00030010\n\0";
            console.send_to(reply, from).unwrap();
        });
        let start = Instant::now();
        // The PS4 port gets nothing listening: only the PS5 reply counts.
        let found = probe_ports(IpAddr::V4(Ipv4Addr::LOCALHOST), [port, 9], Duration::from_secs(5)).unwrap();
        let took = start.elapsed();
        responder.join().unwrap();
        let h = found.expect("fake console answered");
        assert_eq!(h.host_name.as_deref(), Some("Fake"));
        assert_eq!(h.state, HostState::Standby);
        assert!(took < Duration::from_secs(2), "waited {took:?} after the reply");
    }

    #[test]
    fn local_ports_are_tried_after_the_previous_one_wrapping() {
        let all: Vec<u16> = LOCAL_PORTS.collect();
        assert_eq!(ports_after(None).collect::<Vec<_>>(), all);
        assert_eq!(ports_after(Some(80)).collect::<Vec<_>>(), all, "a port outside the range");
        assert_eq!(ports_after(Some(9303)).collect::<Vec<_>>(), all[1..]);
        let mid: Vec<u16> = (9311..=9319).chain(9303..=9309).collect();
        assert_eq!(ports_after(Some(9310)).collect::<Vec<_>>(), mid);
        assert_eq!(ports_after(Some(9319)).collect::<Vec<_>>(), all[..all.len() - 1]);
    }

    /// A wake-up is one packet, and the next one comes from another source port.
    #[test]
    fn each_wakeup_is_one_packet_from_the_next_local_port() {
        let console = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        console.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
        let packet = wakeup_packet(Console::Ps5, 1234);
        let mut buf = [0u8; 256];
        let mut from_ports = Vec::new();
        for _ in 0..2 {
            wakeup_to(console.local_addr().unwrap(), &packet).unwrap();
            let (n, from) = console.recv_from(&mut buf).unwrap();
            assert_eq!(&buf[..n], packet);
            from_ports.push(from.port());
            assert!(console.recv_from(&mut buf).is_err(), "one packet a wake-up");
        }
        assert_ne!(from_ports[0], from_ports[1], "distinct source ports");
    }

    /// A console that never answers the first source port is found from the next one.
    #[test]
    fn probe_moves_to_another_local_port_when_one_is_ignored() {
        let console = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = console.local_addr().unwrap().port();
        let responder = std::thread::spawn(move || {
            let mut buf = [0u8; 256];
            console.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let (_, ignored) = console.recv_from(&mut buf).unwrap();
            loop {
                let (_, from) = console.recv_from(&mut buf).unwrap();
                if from.port() != ignored.port() {
                    let reply = b"HTTP/1.1 200 Ok\nhost-type:PS5\nhost-name:Fake\n\
                                  device-discovery-protocol-version:00030010\n\0";
                    console.send_to(reply, from).unwrap();
                    return;
                }
            }
        });
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let ps4 = silent.local_addr().unwrap().port();
        let found = probe_ports(IpAddr::V4(Ipv4Addr::LOCALHOST), [port, ps4], Duration::from_secs(3)).unwrap();
        responder.join().unwrap();
        assert_eq!(found.expect("found from the second port").host_name.as_deref(), Some("Fake"));
    }

    #[test]
    fn probe_gives_none_when_nobody_answers() {
        let silent = UdpSocket::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = silent.local_addr().unwrap().port();
        let found = probe_ports(IpAddr::V4(Ipv4Addr::LOCALHOST), [port, port], Duration::from_millis(300)).unwrap();
        assert!(found.is_none());
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_response("10.0.0.1".parse().unwrap(), b"SRCH * HTTP/1.1\n").is_none());
        assert!(parse_response("10.0.0.1".parse().unwrap(), b"\xff\xfe").is_none());
    }
}
