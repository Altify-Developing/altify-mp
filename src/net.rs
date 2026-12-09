//! The transport under the session: iroh (QUIC, dialed by public key, hole punching with relay
//! fallback). Star shaped: every joiner holds one connection to the host.
//!
//! The host's iroh key comes from the pass (crypto.rs), so `/join <pass>` knows whom to dial and
//! finds the host's addresses through the configured lookups (n0 DNS / pkarr, the BitTorrent
//! mainline DHT, mDNS on the LAN), or the LAN probe (lan.rs), or a typed `ip:port`. Joiners use a
//! fresh random key each session.
//!
//! iroh runs on its own small tokio runtime; the plugin's worker thread talks to it through
//! channels and never blocks on the network. `close` shuts it down with a time limit.
//!
//! Frames to and from the session are the relay-style frames session.rs expects:
//! `[from][payload]` and `[CONTROL][kind][slot]` in, `[to][payload]` out. The host's link assigns
//! slots 1..16 to connections (the host is 0) and tells each joiner its slot and who is present.

use crate::crypto::Keys;
use crate::session::{BROADCAST, CONTROL, C_FULL, C_GONE, C_PRESENT, C_YOU};
use iroh::endpoint::{Connection, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr, RelayMap, RelayMode, RelayUrl, SecretKey};
use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

pub const ALPN: &[u8] = b"altify-mp/1";
pub const DEFAULT_PORT: u16 = 27015;
const MAX_FRAME: usize = 8192;
const MAX_JOINERS: u8 = crate::proto::PARTY_CAP as u8 - 1;
/// The joiner's first frame: a QUIC stream reaches the other side only once data is written.
const HELLO: &[u8] = b"altify-mp hello";


#[derive(Clone, Debug)]
pub struct NetConfig {
    /// Use n0's public relays (rate limited, best effort).
    pub n0_relays: bool,
    /// More relays (self-hosted iroh relays), https URLs.
    pub relays: Vec<String>,
    /// Publish / look up through n0's DNS and pkarr servers.
    pub n0_dns: bool,
    /// Publish / look up through the BitTorrent mainline DHT.
    pub dht: bool,
    /// mDNS on the local network.
    pub mdns: bool,
    /// The LAN / VPN probe (lan.rs) before the internet lookups.
    pub lan: bool,
    /// No direct IP paths at all, relay only (tests of the relay fallback).
    pub relay_only: bool,
    /// The host's UDP port (0 picks one); joiners always pick one.
    pub port: u16,
    /// Addresses to try first (the LAN probe's find, or a typed ip:port).
    pub direct: Vec<SocketAddr>,
    pub dial_timeout: Duration,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig { n0_relays: true, relays: Vec::new(), n0_dns: true, dht: true, mdns: true, lan: true, relay_only: false, port: DEFAULT_PORT, direct: Vec::new(), dial_timeout: Duration::from_secs(25) }
    }
}

impl NetConfig {
    /// Loopback only: no relay, no lookups (tests, and a LAN/VPN-only setup).
    pub fn local_only() -> Self {
        NetConfig { n0_relays: false, relays: Vec::new(), n0_dns: false, dht: false, mdns: false, lan: true, relay_only: false, port: 0, direct: Vec::new(), dial_timeout: Duration::from_secs(10) }
    }

    /// No way to reach anyone off this network.
    pub fn lan_only(&self) -> bool {
        !self.n0_relays && self.relays.is_empty() && !self.n0_dns && !self.dht
    }
}

/// What the link reports per peer.
pub type Paths = Arc<Mutex<BTreeMap<u8, (&'static str, u32)>>>;

enum Cmd {
    Send(Vec<u8>),
}

pub struct Link {
    rt: Option<tokio::runtime::Runtime>,
    tx: UnboundedSender<Cmd>,
    rx: mpsc::Receiver<Vec<u8>>,
    paths: Paths,
    ep: Endpoint,
    /// The host's node id (z-base-32), for logs.
    pub host_id: String,
    pub local_port: u16,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|p| p.into_inner())
}

fn runtime() -> Result<tokio::runtime::Runtime, String> {
    tokio::runtime::Builder::new_multi_thread().worker_threads(2).thread_name("altify-mp net").enable_all().build().map_err(|e| e.to_string())
}

/// n0's relays, ours, both or none.
pub fn relay_mode(cfg: &NetConfig) -> Result<RelayMode, String> {
    let ours = cfg.relays.iter().map(|u| u.trim().parse::<RelayUrl>().map_err(|e| format!("relay url {u}: {e}"))).collect::<Result<Vec<_>, _>>()?;
    Ok(match (cfg.n0_relays, ours.is_empty()) {
        (true, true) => RelayMode::Default,
        (false, true) => RelayMode::Disabled,
        (false, false) => RelayMode::Custom(RelayMap::from_iter(ours)),
        (true, false) => {
            let map = iroh::defaults::prod::default_relay_map();
            map.extend(&RelayMap::from_iter(ours));
            RelayMode::Custom(map)
        }
    })
}

fn builder(cfg: &NetConfig, secret: SecretKey, accept: bool) -> Result<iroh::endpoint::Builder, String> {
    let mut b = Endpoint::builder(presets::Minimal).secret_key(secret);
    b = b.relay_mode(relay_mode(cfg)?);
    if cfg.n0_dns {
        b = b.address_lookup(iroh::address_lookup::PkarrPublisher::n0_dns()).address_lookup(iroh::address_lookup::PkarrResolver::n0_dns()).address_lookup(iroh::address_lookup::DnsAddressLookup::n0_dns());
    }
    if cfg.dht {
        b = b.address_lookup(iroh_mainline_address_lookup::DhtAddressLookup::builder());
    }
    if cfg.mdns {
        b = b.address_lookup(iroh_mdns_address_lookup::MdnsAddressLookup::builder().service_name("altify-mp"));
    }
    if accept {
        b = b.alpns(vec![ALPN.to_vec()]);
    }
    if cfg.relay_only {
        b = b.clear_ip_transports();
    }
    Ok(b)
}

async fn bind(cfg: &NetConfig, secret: SecretKey, accept: bool) -> Result<Endpoint, String> {
    let port = if accept { cfg.port } else { 0 };
    let b = builder(cfg, secret.clone(), accept)?;
    if cfg.relay_only {
        // binding an address would add the IP transport back
        return b.bind().await.map_err(|e| e.to_string());
    }
    let first = b.bind_addr(SocketAddr::from(([0, 0, 0, 0], port))).map_err(|e| e.to_string())?.bind().await;
    match first {
        Ok(e) => Ok(e),
        // the fixed port is taken (a second copy, another app): any port, LAN probe still works
        Err(_) if port != 0 => builder(cfg, secret, accept)?.bind_addr(SocketAddr::from(([0, 0, 0, 0], 0))).map_err(|e| e.to_string())?.bind().await.map_err(|e| e.to_string()),
        Err(e) => Err(e.to_string()),
    }
}

fn port_of(ep: &Endpoint) -> u16 {
    ep.bound_sockets().iter().find(|a| a.is_ipv4()).map_or(0, |a| a.port())
}

async fn write_frame(s: &mut SendStream, b: &[u8]) -> bool {
    if b.len() > MAX_FRAME {
        return true;
    }
    s.write_all(&(b.len() as u16).to_le_bytes()).await.is_ok() && s.write_all(b).await.is_ok()
}

async fn read_frame(r: &mut RecvStream) -> Option<Vec<u8>> {
    let mut n = [0u8; 2];
    r.read_exact(&mut n).await.ok()?;
    let n = usize::from(u16::from_le_bytes(n));
    if n == 0 || n > MAX_FRAME {
        return None;
    }
    let mut b = vec![0u8; n];
    r.read_exact(&mut b).await.ok()?;
    Some(b)
}

/// Reads frames on a task of its own, into a channel. A `read_frame` inside `select!` would be
/// cancelled whenever another branch wins, losing the bytes it had already read, and the stream
/// would come apart (it did over the relay, where frames arrive in pieces).
fn reader(mut r: RecvStream) -> (UnboundedReceiver<Vec<u8>>, tokio::task::JoinHandle<()>) {
    let (tx, rx) = unbounded_channel();
    let t = tokio::spawn(async move {
        while let Some(f) = read_frame(&mut r).await {
            if tx.send(f).is_err() {
                break;
            }
        }
    });
    (rx, t)
}

/// The path in use ("direct", "relay" or "connecting") and its round trip time in ms.
fn path_of(c: &Connection) -> (&'static str, u32) {
    // a report must never take the connection task down with it (a panic in the path stats
    // would end the task and so the connection)
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let paths = c.paths();
        match paths.iter().find(|p| p.is_selected()) {
            Some(p) => (if p.is_ip() { "direct" } else { "relay" }, p.rtt().as_millis().min(u128::from(u32::MAX)) as u32),
            None => ("connecting", 0),
        }
    }))
    .unwrap_or_else(|_| {
        static ONCE: std::sync::Once = std::sync::Once::new();
        ONCE.call_once(|| eprintln!("altify-mp: path stats panicked (caught)"));
        ("connecting", 0)
    })
}

/// Host: every joiner's writer.
type Writers = Arc<Mutex<BTreeMap<u8, UnboundedSender<Vec<u8>>>>>;

impl Link {
    pub fn host(keys: &Keys, cfg: &NetConfig) -> Result<Link, String> {
        let rt = runtime()?;
        let secret = SecretKey::from_bytes(&keys.host_secret());
        let ep = rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), bind(cfg, secret, true)).await }).map_err(|_| "the network did not start".to_string())??;
        let (tx, mut cmd) = unbounded_channel::<Cmd>();
        let (out, rx) = mpsc::channel();
        let paths: Paths = Arc::default();
        let writers: Writers = Arc::default();
        let _ = out.send(vec![CONTROL, C_YOU, 0]);
        // accept loop
        {
            let (ep, out, paths, writers) = (ep.clone(), out.clone(), paths.clone(), writers.clone());
            rt.spawn(async move {
                while let Some(inc) = ep.accept().await {
                    let (out, paths, writers) = (out.clone(), paths.clone(), writers.clone());
                    tokio::spawn(async move {
                        let Ok(conn) = inc.await else { return };
                        host_conn(conn, out, paths, writers).await;
                    });
                }
            });
        }
        // outgoing: [to][payload] from the session, sent as [0][payload]
        {
            let writers = writers.clone();
            rt.spawn(async move {
                while let Some(Cmd::Send(f)) = cmd.recv().await {
                    let Some((&to, payload)) = f.split_first() else { continue };
                    let mut g = Vec::with_capacity(f.len());
                    g.push(0);
                    g.extend_from_slice(payload);
                    let w = lock(&writers);
                    for (s, w) in w.iter() {
                        if to == BROADCAST || to == *s {
                            let _ = w.send(g.clone());
                        }
                    }
                }
            });
        }
        let local_port = port_of(&ep);
        Ok(Link { host_id: ep.id().to_string(), rt: Some(rt), tx, rx, paths, ep, local_port })
    }

    pub fn join(keys: &Keys, cfg: &NetConfig) -> Result<Link, String> {
        let rt = runtime()?;
        let host = SecretKey::from_bytes(&keys.host_secret()).public();
        let ep = rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), bind(cfg, SecretKey::generate(), false)).await }).map_err(|_| "the network did not start".to_string())??;
        let (tx, cmd) = unbounded_channel::<Cmd>();
        let (out, rx) = mpsc::channel();
        let paths: Paths = Arc::default();
        let mut addr = EndpointAddr::new(host);
        for d in &cfg.direct {
            addr = addr.with_ip_addr(*d);
        }
        {
            let (ep, out, paths, wait) = (ep.clone(), out.clone(), paths.clone(), cfg.dial_timeout);
            rt.spawn(async move {
                let conn = match tokio::time::timeout(wait, ep.connect(addr, ALPN)).await {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        let _ = out.send(close_frame(&format!("could not reach the host: {e}")));
                        return;
                    }
                    Err(_) => {
                        let _ = out.send(close_frame("no host found with that pass"));
                        return;
                    }
                };
                joiner_conn(conn, cmd, out, paths).await;
            });
        }
        let local_port = port_of(&ep);
        Ok(Link { host_id: host.to_string(), rt: Some(rt), tx, rx, paths, ep, local_port })
    }

    /// A session frame `[to][payload]`.
    pub fn send(&self, frame: Vec<u8>) {
        let _ = self.tx.send(Cmd::Send(frame));
    }

    /// Frames for the session (never blocks).
    pub fn poll(&self) -> Vec<Vec<u8>> {
        self.rx.try_iter().collect()
    }

    pub fn paths(&self) -> BTreeMap<u8, &'static str> {
        lock(&self.paths).iter().map(|(s, p)| (*s, p.0)).collect()
    }

    /// Round trip time per peer, ms.
    pub fn rtts(&self) -> BTreeMap<u8, u32> {
        lock(&self.paths).iter().map(|(s, p)| (*s, p.1)).collect()
    }

    pub fn node_id(&self) -> String {
        self.ep.id().to_string()
    }

    /// Closes every connection and stops the runtime, within about 3 s.
    pub fn close(mut self) {
        if let Some(rt) = self.rt.take() {
            let ep = self.ep.clone();
            let _ = rt.block_on(async { tokio::time::timeout(Duration::from_secs(2), ep.close()).await });
            rt.shutdown_timeout(Duration::from_secs(1));
        }
    }
}

impl Drop for Link {
    fn drop(&mut self) {
        if let Some(rt) = self.rt.take() {
            rt.shutdown_timeout(Duration::from_millis(500));
        }
    }
}

/// A session-level "closed" (a control frame the session turns into Closed).
pub const C_CLOSED: u8 = 9;

fn close_frame(why: &str) -> Vec<u8> {
    let mut v = vec![CONTROL, C_CLOSED, 0];
    v.extend_from_slice(why.as_bytes());
    v
}

/// The reason in a close frame, if it is one.
pub fn closed_reason(f: &[u8]) -> Option<String> {
    (f.len() >= 3 && f[0] == CONTROL && f[1] == C_CLOSED).then(|| String::from_utf8_lossy(&f[3..]).into_owned())
}

async fn host_conn(conn: Connection, out: mpsc::Sender<Vec<u8>>, paths: Paths, writers: Writers) {
    let Ok((mut send, mut recv)) = conn.accept_bi().await else { return };
    if tokio::time::timeout(Duration::from_secs(5), read_frame(&mut recv)).await.ok().flatten().as_deref() != Some(HELLO) {
        conn.close(2u32.into(), b"bad hello");
        return;
    }
    let (wtx, mut wrx) = unbounded_channel::<Vec<u8>>();
    let slot = {
        let mut w = lock(&writers);
        match (1..=MAX_JOINERS).find(|s| !w.contains_key(s)) {
            None => None,
            Some(slot) => {
        // the newcomer learns its slot and who is here; the others learn of it
        let _ = wtx.send(vec![CONTROL, C_YOU, slot]);
        let _ = wtx.send(vec![CONTROL, C_PRESENT, 0]);
        for (s, o) in w.iter() {
            let _ = wtx.send(vec![CONTROL, C_PRESENT, *s]);
            let _ = o.send(vec![CONTROL, C_PRESENT, slot]);
        }
        w.insert(slot, wtx);
        Some(slot)
            }
        }
    };
    let Some(slot) = slot else {
        let _ = write_frame(&mut send, &[CONTROL, C_FULL, 0]).await;
        let _ = send.finish();
        tokio::time::sleep(Duration::from_millis(300)).await;
        conn.close(1u32.into(), b"full");
        return;
    };
    let _ = out.send(vec![CONTROL, C_PRESENT, slot]);
    lock(&paths).insert(slot, path_of(&conn));
    let writer = tokio::spawn(async move {
        while let Some(f) = wrx.recv().await {
            if !write_frame(&mut send, &f).await {
                break;
            }
        }
    });
    let (mut frames, read_task) = reader(recv);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            f = frames.recv() => match f {
                // a joiner's frames are payloads; the host's side of the session sees [slot][payload]
                Some(f) => {
                    let mut g = Vec::with_capacity(f.len() + 1);
                    g.push(slot);
                    g.extend_from_slice(&f);
                    if out.send(g).is_err() { break; }
                }
                None => break,
            },
            _ = tick.tick() => { lock(&paths).insert(slot, path_of(&conn)); }
        }
    }
    writer.abort();
    read_task.abort();
    lock(&paths).remove(&slot);
    let others: Vec<UnboundedSender<Vec<u8>>> = {
        let mut w = lock(&writers);
        w.remove(&slot);
        w.values().cloned().collect()
    };
    for o in others {
        let _ = o.send(vec![CONTROL, C_GONE, slot]);
    }
    let _ = out.send(vec![CONTROL, C_GONE, slot]);
    conn.close(0u32.into(), b"bye");
}

async fn joiner_conn(conn: Connection, mut cmd: UnboundedReceiver<Cmd>, out: mpsc::Sender<Vec<u8>>, paths: Paths) {
    let Ok((mut send, recv)) = conn.open_bi().await else {
        let _ = out.send(close_frame("the host did not open the world"));
        return;
    };
    if !write_frame(&mut send, HELLO).await {
        let _ = out.send(close_frame("the host did not open the world"));
        return;
    }
    lock(&paths).insert(0, path_of(&conn));
    let (mut frames, read_task) = reader(recv);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    loop {
        tokio::select! {
            f = frames.recv() => match f {
                Some(f) => { if out.send(f).is_err() { break; } }
                None => {
                    let why = conn.close_reason().map(|e| format!(" ({e})")).unwrap_or_default();
                    let _ = out.send(close_frame(&format!("the host left{why}")));
                    break;
                }
            },
            c = cmd.recv() => match c {
                // to the host: the payload only
                Some(Cmd::Send(f)) => { if f.len() > 1 && !write_frame(&mut send, &f[1..]).await { break; } }
                None => break,
            },
            _ = tick.tick() => { lock(&paths).insert(0, path_of(&conn)); }
        }
    }
    read_task.abort();
    lock(&paths).clear();
    conn.close(0u32.into(), b"bye");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn relay_settings() {
        let mut c = NetConfig::default();
        assert!(matches!(relay_mode(&c), Ok(RelayMode::Default)));
        c.relays = vec!["https://relay.example.com".into()];
        let Ok(RelayMode::Custom(m)) = relay_mode(&c) else { panic!() };
        assert!(m.len() > 1, "n0's and ours");
        c.n0_relays = false;
        let Ok(RelayMode::Custom(m)) = relay_mode(&c) else { panic!() };
        assert_eq!(m.len(), 1);
        c.relays.clear();
        assert!(matches!(relay_mode(&c), Ok(RelayMode::Disabled)));
        c.relays = vec!["not a url".into()];
        assert!(relay_mode(&c).is_err());
        assert!(NetConfig::local_only().lan_only());
    }
}
