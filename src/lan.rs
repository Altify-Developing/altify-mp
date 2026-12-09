//! LAN and VPN discovery, the fallback that needs no internet. The host answers probes on UDP
//! `LAN_PORT`; a joiner sends probes to 255.255.255.255 and to the subnet broadcast address of
//! every IPv4 interface (virtual VPN adapters such as ZeroTier, Radmin, Hamachi or Tailscale
//! included) for about two seconds.
//!
//! Probe: `"AMLP" room[16] nonce[16]`. Only a host with the same pass knows the room id, and its
//! answer is sealed with the pass key over the probe's nonce, so nobody else can answer and an
//! old answer cannot be replayed. Answer: `"AMLR" sealed(nonce[16] port[2])`; the joiner takes
//! the answer's source IP with that port and dials the host there.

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
    pub fn start(keys: Keys, port: u16, iroh_port: u16, loopback: bool) -> std::io::Result<Responder> {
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
                if let Some(a) = answer(&keys, &buf[..n], iroh_port)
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
pub fn answer(keys: &Keys, probe: &[u8], iroh_port: u16) -> Option<Vec<u8>> {
    if probe.len() != PROBE_LEN || &probe[..4] != PROBE || probe[4..20] != keys.room_bytes() {
        return None;
    }
    let mut plain = probe[20..36].to_vec();
    plain.extend_from_slice(&iroh_port.to_le_bytes());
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

/// The host's port from an answer to our probe with `nonce`.
pub fn read_answer(keys: &Keys, nonce: &[u8; 16], a: &[u8]) -> Option<u16> {
    if a.len() < 4 || &a[..4] != ANSWER {
        return None;
    }
    let plain = keys.open(&a[4..])?;
    (plain.len() == 18 && plain[..16] == nonce[..]).then(|| u16::from_le_bytes([plain[16], plain[17]]))
}

/// Joiner: probes for `wait`; the first host found (its IP, its iroh port). `loopback`: this PC
/// only, from a socket on 127.0.0.1 (nothing is sent to or heard from the network).
pub fn find(keys: &Keys, port: u16, extra: &[Ipv4Addr], wait: Duration, loopback: bool) -> Option<SocketAddrV4> {
    let sock = UdpSocket::bind(if loopback { "127.0.0.1:0" } else { "0.0.0.0:0" }).ok()?;
    if !loopback {
        sock.set_broadcast(true).ok()?;
    }
    sock.set_read_timeout(Some(Duration::from_millis(100))).ok()?;
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).ok()?;
    let p = probe(keys, &nonce);
    let mut targets = if loopback { Vec::new() } else { broadcast_targets() };
    targets.extend_from_slice(extra);
    let end = Instant::now() + wait;
    let mut sent = None::<Instant>;
    let mut buf = [0u8; 512];
    while Instant::now() < end {
        if sent.is_none_or(|t| t.elapsed() >= Duration::from_millis(400)) {
            sent = Some(Instant::now());
            for t in &targets {
                let _ = sock.send_to(&p, (*t, port));
            }
        }
        if let Ok((n, SocketAddr::V4(from))) = sock.recv_from(&mut buf)
            && let Some(iroh_port) = read_answer(keys, &nonce, &buf[..n])
        {
            return Some(SocketAddrV4::new(*from.ip(), iroh_port));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_only_the_same_pass_and_only_this_nonce() {
        let (k, w) = (Keys::derive("lan pass 123").unwrap(), Keys::derive("lan pass 124").unwrap());
        let nonce = [7u8; 16];
        assert!(answer(&k, &probe(&w, &nonce), 1).is_none(), "a wrong-pass probe gets no answer");
        let a = answer(&k, &probe(&k, &nonce), 27015).unwrap();
        assert_eq!(read_answer(&k, &nonce, &a), Some(27015));
        assert_eq!(read_answer(&k, &[8u8; 16], &a), None, "an old answer for another probe");
        assert_eq!(read_answer(&w, &nonce, &a), None, "forged without the pass");
        assert!(answer(&k, &probe(&k, &nonce)[..30], 1).is_none());
    }

    #[test]
    fn loopback_discovery() {
        let k = Keys::derive("lan pass 123").unwrap();
        let r = Responder::start(k.clone(), 0, 4242, true).unwrap();
        let found = find(&k, r.port, &[Ipv4Addr::LOCALHOST], Duration::from_secs(2), true).expect("found");
        assert_eq!(found.port(), 4242);
        let w = Keys::derive("not the pass").unwrap();
        assert_eq!(find(&w, r.port, &[Ipv4Addr::LOCALHOST], Duration::from_millis(600), true), None, "wrong pass ignored");
        assert!(!broadcast_targets().is_empty());
    }
}
