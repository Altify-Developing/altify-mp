//! LAN and VPN discovery, the fallback that needs no internet. The host answers probes on UDP
//! `LAN_PORT`; a joiner sends probes to 255.255.255.255 and to the subnet broadcast address of
//! every IPv4 interface (virtual VPN adapters such as ZeroTier, Radmin, Hamachi or Tailscale
//! included) for about two seconds.
//!
//! Probe: `"AMLP" room[16] nonce[16]`. Only a host with the same pass knows the room id, and its
//! answer is sealed with the pass key over the probe's nonce, so nobody else can answer and an
//! old answer cannot be replayed. Answer: `"AMLR" sealed(nonce[16] port[2] instance[8])`; the
//! joiner takes the answer's source IP with that port and dials the host there.
//!
//! The instance number is random per hosting. Two hosts on one network with the same pass (two
//! parties that picked the same pass) answer with different numbers: the joiner then picks
//! neither and lists them, instead of landing in whichever answered first.

use crate::crypto::Keys;
use std::net::{Ipv4Addr, SocketAddr, SocketAddrV4, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

pub const LAN_PORT: u16 = 27016;
const PROBE: &[u8; 4] = b"AMLP";
const ANSWER: &[u8; 4] = b"AMLR";
const PROBE_LEN: usize = 4 + 16 + 16;

/// Broadcast addresses to probe: 255.255.255.255 and each interface's subnet broadcast.
pub fn broadcast_targets() -> Vec<Ipv4Addr> {
    let mut v = vec![Ipv4Addr::BROADCAST];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = i.addr
            && !a.ip.is_loopback()
        {
            let b = a.broadcast.unwrap_or_else(|| Ipv4Addr::from(u32::from(a.ip) | !u32::from(a.netmask)));
            if !v.contains(&b) {
                v.push(b);
            }
        }
    }
    v
}

/// The host's side: answers probes until `stop` is set. `iroh_port` is where it listens.
pub struct Responder {
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
    pub port: u16,
}

impl Responder {
    /// `loopback`: listen on 127.0.0.1 only (tests and bots on one PC).
    pub fn start(keys: Keys, port: u16, iroh_port: u16, instance: u64, loopback: bool) -> std::io::Result<Responder> {
        let sock = UdpSocket::bind((if loopback { "127.0.0.1" } else { "0.0.0.0" }, port))?;
        let port = sock.local_addr()?.port();
        sock.set_read_timeout(Some(Duration::from_millis(100)))?;
        let stop = Arc::new(AtomicBool::new(false));
        let s2 = stop.clone();
        let thread = std::thread::Builder::new().name("altify-mp lan".into()).spawn(move || {
            let mut buf = [0u8; 256];
            let mut answered = crate::session::Bucket::new(20.0, 40.0, Instant::now());
            while !s2.load(Ordering::SeqCst) {
                let Ok((n, from)) = sock.recv_from(&mut buf) else { continue };
                if let Some(a) = answer(&keys, &buf[..n], iroh_port, instance)
                    && answered.take(Instant::now())
                {
                    let _ = sock.send_to(&a, from);
                }
            }
        })?;
        Ok(Responder { stop, thread: Some(thread), port })
    }
}

impl Drop for Responder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// The answer to a probe, or None (wrong length, not a probe, another pass).
pub fn answer(keys: &Keys, probe: &[u8], iroh_port: u16, instance: u64) -> Option<Vec<u8>> {
    if probe.len() != PROBE_LEN || &probe[..4] != PROBE || probe[4..20] != keys.room_bytes() {
        return None;
    }
    let mut plain = probe[20..36].to_vec();
    plain.extend_from_slice(&iroh_port.to_le_bytes());
    plain.extend_from_slice(&instance.to_le_bytes());
    let mut out = ANSWER.to_vec();
    out.extend_from_slice(&keys.seal(&plain));
    Some(out)
}

pub fn probe(keys: &Keys, nonce: &[u8; 16]) -> Vec<u8> {
    let mut p = PROBE.to_vec();
    p.extend_from_slice(&keys.room_bytes());
    p.extend_from_slice(nonce);
    p
}

/// The host's port and instance number from an answer to our probe with `nonce`.
pub fn read_answer(keys: &Keys, nonce: &[u8; 16], a: &[u8]) -> Option<(u16, u64)> {
    if a.len() < 4 || &a[..4] != ANSWER {
        return None;
    }
    let plain = keys.open(&a[4..])?;
    (plain.len() == 26 && plain[..16] == nonce[..]).then(|| (u16::from_le_bytes([plain[16], plain[17]]), u64::from_le_bytes(plain[18..26].try_into().unwrap())))
}

/// What the probe found.
#[derive(Debug, PartialEq, Eq)]
pub enum Found {
    None,
    One(SocketAddrV4),
    /// More than one hosting answered with this pass: every one of them, to pick from.
    Several(Vec<SocketAddrV4>),
}

/// The answers heard: one hosting (seen through one or more addresses: the first is taken), or
/// several, which are never merged or picked for the player.
pub fn pick(answers: &[(SocketAddrV4, u64)]) -> Found {
    let mut hosts: Vec<(u64, SocketAddrV4)> = Vec::new();
    for (a, i) in answers {
        if !hosts.iter().any(|h| h.0 == *i) {
            hosts.push((*i, *a));
        }
    }
    match hosts.as_slice() {
        [] => Found::None,
        [(_, a)] => Found::One(*a),
        _ => Found::Several(hosts.into_iter().map(|h| h.1).collect()),
    }
}

/// After the first answer, how much longer other hosts get to answer.
const MORE_ANSWERS: Duration = Duration::from_millis(400);

/// Joiner: probes for `wait` (and a little longer once a host answered, for any other host with
/// the same pass). `loopback`: this PC only, from a socket on 127.0.0.1 (nothing is sent to or
/// heard from the network).
pub fn find(keys: &Keys, port: u16, extra: &[Ipv4Addr], wait: Duration, loopback: bool) -> Found {
    find_on(keys, &[port], extra, wait, loopback)
}

/// `find` with probes to several ports (tests: two hosts on one PC).
pub fn find_on(keys: &Keys, ports: &[u16], extra: &[Ipv4Addr], wait: Duration, loopback: bool) -> Found {
    let Ok(sock) = UdpSocket::bind(if loopback { "127.0.0.1:0" } else { "0.0.0.0:0" }) else { return Found::None };
    if !loopback && sock.set_broadcast(true).is_err() {
        return Found::None;
    }
    if sock.set_read_timeout(Some(Duration::from_millis(50))).is_err() {
        return Found::None;
    }
    let mut nonce = [0u8; 16];
    if getrandom::fill(&mut nonce).is_err() {
        return Found::None;
    }
    let p = probe(keys, &nonce);
    let mut targets = if loopback { Vec::new() } else { broadcast_targets() };
    targets.extend_from_slice(extra);
    let mut end = Instant::now() + wait;
    let mut sent = None::<Instant>;
    let mut buf = [0u8; 512];
    let mut heard: Vec<(SocketAddrV4, u64)> = Vec::new();
    while Instant::now() < end {
        if sent.is_none_or(|t| t.elapsed() >= Duration::from_millis(400)) {
            sent = Some(Instant::now());
            for t in &targets {
                for port in ports {
                    let _ = sock.send_to(&p, (*t, *port));
                }
            }
        }
        if let Ok((n, SocketAddr::V4(from))) = sock.recv_from(&mut buf)
            && let Some((iroh_port, instance)) = read_answer(keys, &nonce, &buf[..n])
        {
            if heard.is_empty() {
                end = end.min(Instant::now() + MORE_ANSWERS);
            }
            // bounded: a handful of hosts at most is worth listing
            if heard.len() < 16 {
                heard.push((SocketAddrV4::new(*from.ip(), iroh_port), instance));
            }
        }
    }
    pick(&heard)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_only_the_same_pass_and_only_this_nonce() {
        let (k, w) = (Keys::derive("lan pass 123").unwrap(), Keys::derive("lan pass 124").unwrap());
        let nonce = [7u8; 16];
        assert!(answer(&k, &probe(&w, &nonce), 1, 5).is_none(), "a wrong-pass probe gets no answer");
        let a = answer(&k, &probe(&k, &nonce), 27015, 5).unwrap();
        assert_eq!(read_answer(&k, &nonce, &a), Some((27015, 5)));
        assert_eq!(read_answer(&k, &[8u8; 16], &a), None, "an old answer for another probe");
        assert_eq!(read_answer(&w, &nonce, &a), None, "forged without the pass");
        assert!(answer(&k, &probe(&k, &nonce)[..30], 1, 5).is_none());
    }

    #[test]
    fn loopback_discovery() {
        let k = Keys::derive("lan pass 123").unwrap();
        let r = Responder::start(k.clone(), 0, 4242, 1, true).unwrap();
        let Found::One(found) = find(&k, r.port, &[Ipv4Addr::LOCALHOST], Duration::from_secs(2), true) else { panic!("found") };
        assert_eq!(found.port(), 4242);
        let w = Keys::derive("not the pass").unwrap();
        assert_eq!(find(&w, r.port, &[Ipv4Addr::LOCALHOST], Duration::from_millis(600), true), Found::None, "wrong pass ignored");
        assert!(!broadcast_targets().is_empty());
        // a second party on the same pass: both are listed, neither is picked
        let r2 = Responder::start(k.clone(), 0, 4343, 2, true).unwrap();
        let Found::Several(v) = find_on(&k, &[r.port, r2.port], &[Ipv4Addr::LOCALHOST], Duration::from_secs(2), true) else { panic!("two parties") };
        let mut ports: Vec<u16> = v.iter().map(|a| a.port()).collect();
        ports.sort_unstable();
        assert_eq!(ports, [4242, 4343]);
    }

    #[test]
    fn one_hosting_seen_twice_is_one_and_two_are_two() {
        let a = |o: u8, p: u16| SocketAddrV4::new(Ipv4Addr::new(10, 0, 0, o), p);
        assert_eq!(pick(&[]), Found::None);
        assert_eq!(pick(&[(a(1, 1), 7), (a(2, 1), 7)]), Found::One(a(1, 1)), "one host on two networks (LAN and VPN)");
        assert_eq!(pick(&[(a(1, 1), 7), (a(2, 1), 8), (a(1, 1), 7)]), Found::Several(vec![a(1, 1), a(2, 1)]));
    }
}
