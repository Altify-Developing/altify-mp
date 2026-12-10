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
//!
//! Two lanes per connection. Reliable frames (joins, chat, skins, looks, hits) go down one
//! ordered QUIC stream. Movement (player states, the mirrored world) goes as QUIC datagrams when
//! the path carries them: a lost one is simply replaced by the next, so packet loss never holds
//! the newer positions back the way a retransmit on the stream would.
//!
//! Nothing here grows without a limit: each joiner's reliable queue is bounded (a joiner that
//! stops reading is dropped), frames read from a peer are rate limited before they reach the
//! session, and datagrams that do not fit the send buffer are dropped oldest first by QUIC.

use crate::crypto::Keys;
use crate::session::{BROADCAST, CONTROL, C_FULL, C_GONE, C_NOTE, C_OLD, C_PRESENT, C_YOU};
use iroh::Watcher as _;
use bytes::Bytes;
use iroh::endpoint::{Connection, IncomingAddr, RecvStream, SendStream, presets};
use iroh::{Endpoint, EndpointAddr, EndpointId, RelayMap, RelayMode, RelayUrl, SecretKey};
use std::collections::{BTreeMap, HashMap};
use std::net::SocketAddr;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{Receiver, Sender, UnboundedReceiver, UnboundedSender, channel, unbounded_channel};

pub const ALPN: &[u8] = b"altify-mp/1";
/// The relays every player uses unless their settings say otherwise. Empty: n0's public relays.
/// A release that ships relays of its own lists them here (RELAY.md, "Switching the default");
/// n0's are then used only by players who set `relay=default`.
pub const DEFAULT_RELAYS: &[&str] = &[];
/// The pkarr server hosts publish to and joiners look up in, unless set: None is n0's.
pub const DEFAULT_DNS_SERVER: Option<&str> = None;

/// The settings `relay` and `relays` (either may be missing): n0's relays or not, and ours.
pub fn relay_settings(relay: Option<&str>, relays: Option<&str>) -> (bool, Vec<String>) {
    let ours: Vec<String> = match relays {
        Some(v) => v.split([',', ' ']).map(str::trim).filter(|u| !u.is_empty()).map(String::from).collect(),
        None => DEFAULT_RELAYS.iter().map(|u| u.to_string()).collect(),
    };
    let n0 = match relay.map(str::trim) {
        Some("0" | "off" | "false" | "no" | "custom") => false,
        Some(_) => true,
        // unset: n0's only when the release names no relays of its own
        None => DEFAULT_RELAYS.is_empty() || relays.is_some(),
    };
    (n0, ours)
}
pub const DEFAULT_PORT: u16 = 27015;
const MAX_FRAME: usize = 8192;
/// Connections the host holds at once: more than a party has places. Who is in the party is
/// the session's business (it refuses a join when the party is full). With exactly as many
/// connections as places, a player dialing while another was on the way out (its connection
/// not closed yet) was told "the party is full".
const MAX_JOINERS: u8 = crate::proto::MAX_PLAYERS as u8 - 1;
/// The joiner's first frame: a QUIC stream reaches the other side only once data is written.
/// From protocol 5 on it is `"AMH" version sealed_for(HELLO, joiner id ++ host id)`: it proves the
/// pass before the joiner gets a place, and is bound to this one connection. Before, the bare
/// HELLO took a place: anyone who learned the host's id (it is public while hosting) could fill
/// every place with connections that never knew the pass.
const HELLO: &[u8] = b"altify-mp hello";
const HELLO_TAG: &[u8; 3] = b"AMH";
/// Reliable frames waiting for one joiner: more than this and it is not reading (dropped).
const WRITE_QUEUE: usize = 1024;
/// Frames read from one peer and not yet taken by the reader's owner (backpressure beyond it).
const READ_QUEUE: usize = 256;
/// Frames a second one joiner may send (the game sends about 25), and the burst.
const PEER_RATE: f64 = 300.0;
const PEER_BURST: f64 = 600.0;
/// Connections that have not said hello yet, at most, and at most from one source (an IP
/// address, or an endpoint id through a relay).
const MAX_PENDING: usize = 32;
const MAX_PENDING_PER_SOURCE: usize = 4;
/// A source whose hellos fail this often in BAD_WINDOW is not let in for BAD_WINDOW.
const MAX_BAD: u32 = 5;
const BAD_WINDOW: Duration = Duration::from_secs(60);
/// The whole handshake (QUIC, then the hello), and the hello once the stream is open.
const HANDSHAKE_LIMIT: Duration = Duration::from_secs(15);
const HELLO_LIMIT: Duration = Duration::from_secs(5);
/// Frames a second the host may send a joiner (it sends about 100), and the burst.
const HOST_RATE: f64 = 1000.0;
const HOST_BURST: f64 = 2000.0;
/// Longest reason a host may give when it closes our connection.
const MAX_REASON: usize = 160;
/// Relays are configured but none has been connected for this long: the player is told (once,
/// and again when one answers).
const RELAY_DOWN_AFTER: Duration = Duration::from_secs(20);
const RELAY_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Whether a relay is reachable, for the player: iroh fails over between the relays it has by
/// itself (it picks the nearest that answers as its home); this only says when none answers.
#[derive(Default, Debug)]
pub struct RelayWatch {
    down_since: Option<Instant>,
    told: bool,
}

impl RelayWatch {
    /// `connected`: a home relay is connected now. A line for the player when that changed for good.
    pub fn update(&mut self, connected: bool, now: Instant, which: &str) -> Option<String> {
        if connected {
            self.down_since = None;
            return std::mem::take(&mut self.told).then(|| format!("a relay answers again ({which})"));
        }
        let since = *self.down_since.get_or_insert(now);
        (!self.told && now.duration_since(since) >= RELAY_DOWN_AFTER).then(|| {
            self.told = true;
            format!("no relay answers ({which}): players who can't connect directly can't reach each other. Check relays= in altify_mp.settings.txt, or the internet connection")
        })
    }
}

/// The relays in use, in words.
fn relay_names(cfg: &NetConfig) -> String {
    let mut v: Vec<String> = cfg.relays.iter().map(|u| u.trim().to_string()).collect();
    if cfg.n0_relays {
        v.insert(0, "n0's public relays".into());
    }
    v.join(", ")
}

/// A line for the player from the link itself (never from the network).
fn note_frame(text: &str) -> Vec<u8> {
    let mut v = vec![CONTROL, C_NOTE, 0];
    v.extend_from_slice(text.as_bytes());
    v
}

/// Watches the relays while the link lives, when there are any.
fn watch_relays(rt: &tokio::runtime::Runtime, ep: &Endpoint, cfg: &NetConfig, out: Inbox) {
    if relay_mode(cfg).is_ok_and(|m| matches!(m, RelayMode::Disabled)) {
        return;
    }
    let (ep, which) = (ep.clone(), relay_names(cfg));
    rt.spawn(async move {
        let mut w = RelayWatch::default();
        let mut tick = tokio::time::interval(RELAY_CHECK_EVERY);
        loop {
            tick.tick().await;
            let up = ep.home_relay_status().get().iter().any(|s| s.is_connected());
            if let Some(line) = w.update(up, Instant::now(), &which)
                && out.send((true, note_frame(&line))).is_err()
            {
                break;
            }
        }
    });
}
/// A joiner's write to the host that makes no progress for this long ends the connection: the
/// host has stopped reading, and waiting on would stall everything else on the link behind it.
const WRITE_LIMIT: Duration = Duration::from_secs(5);

/// A bad network on purpose, for tests: every frame this link sends or receives is held for
/// `lag_ms` (plus up to `jitter_ms`), and `loss` percent are lost. A lost datagram is gone; a
/// lost reliable frame arrives a retransmit later and holds back the reliable frames behind it,
/// as on a real QUIC stream.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Sim {
    pub lag_ms: u32,
    pub jitter_ms: u32,
    pub loss: f32,
}

impl Sim {
    pub fn is_on(&self) -> bool {
        self.lag_ms > 0 || self.jitter_ms > 0 || self.loss > 0.0
    }
}

/// One direction of the simulated network.
#[derive(Default)]
struct Lane {
    /// (due, order, reliable, frame)
    held: Vec<(Instant, u64, bool, Vec<u8>)>,
    n: u64,
    reliable_due: Option<Instant>,
}

struct SimState {
    cfg: Sim,
    rng: u64,
    out: Lane,
    inn: Lane,
    /// (sent or received, lost) per lane, for the logs.
    pub stats: [u32; 4],
}

impl SimState {
    fn rand(&mut self) -> f32 {
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        (self.rng % 1_000_000) as f32 / 1_000_000.0
    }

    /// Holds a frame in a lane (or loses it).
    fn hold(&mut self, inbound: bool, reliable: bool, frame: Vec<u8>, now: Instant) {
        let lost = self.rand() * 100.0 < self.cfg.loss;
        let k = if inbound { 2 } else { 0 };
        self.stats[k] += 1;
        self.stats[k + 1] += u32::from(lost);
        if lost && !reliable {
            return;
        }
        let jitter = (self.rand() * self.cfg.jitter_ms as f32) as u64;
        let mut due = now + Duration::from_millis(u64::from(self.cfg.lag_ms) + jitter);
        let lane = if inbound { &mut self.inn } else { &mut self.out };
        if reliable {
            if lost {
                // found missing a round trip later, then sent again
                due += Duration::from_millis(2 * u64::from(self.cfg.lag_ms) + 100);
            }
            // in order: never before the reliable frame ahead of it
            due = lane.reliable_due.map_or(due, |d| d.max(due));
            lane.reliable_due = Some(due);
        }
        lane.n += 1;
        lane.held.push((due, lane.n, reliable, frame));
    }

    /// The frames of a lane that are due (all of them when `all`), oldest first.
    fn due(&mut self, inbound: bool, now: Instant, all: bool) -> Vec<(bool, Vec<u8>)> {
        let lane = if inbound { &mut self.inn } else { &mut self.out };
        let mut out: Vec<(Instant, u64, bool, Vec<u8>)> = Vec::new();
        let mut i = 0;
        while i < lane.held.len() {
            if all || lane.held[i].0 <= now {
                out.push(lane.held.swap_remove(i));
            } else {
                i += 1;
            }
        }
        out.sort_by_key(|f| (f.0, f.1));
        out.into_iter().map(|f| (f.2, f.3)).collect()
    }
}

#[derive(Clone, Debug)]
pub struct NetConfig {
    /// Use n0's public relays (rate limited, best effort).
    pub n0_relays: bool,
    /// More relays (self-hosted iroh relays), https URLs.
    pub relays: Vec<String>,
    /// Publish / look up through n0's DNS and pkarr servers (or `dns_server`).
    pub n0_dns: bool,
    /// A pkarr server of our own (iroh-dns-server, RELAY.md) instead of n0's: its https URL.
    pub dns_server: Option<String>,
    /// Publish / look up through the BitTorrent mainline DHT.
    pub dht: bool,
    /// mDNS on the local network.
    pub mdns: bool,
    /// The LAN / VPN probe (lan.rs) before the internet lookups.
    pub lan: bool,
    /// No direct IP paths at all, relay only (`relay_only=1`): the other players never learn our
    /// IP address, the relay still does. Costs latency (every packet goes through the relay).
    pub relay_only: bool,
    /// The host's UDP port (0 picks one); joiners always pick one.
    pub port: u16,
    /// Addresses to try first (the LAN probe's find, or a typed ip:port).
    pub direct: Vec<SocketAddr>,
    pub dial_timeout: Duration,
    /// A simulated bad network on this link (tests; off by default).
    pub sim: Sim,
    /// Sockets on 127.0.0.1 only (tests and bots on one PC): nothing listens on the network, so
    /// Windows Firewall has nothing to ask about.
    pub loopback: bool,
    /// Host: how often and how much of the mirrored world each joiner gets (mirror.rs).
    pub mirror: crate::mirror::MirrorConfig,
}

impl Default for NetConfig {
    fn default() -> Self {
        NetConfig { n0_relays: true, relays: Vec::new(), n0_dns: true, dns_server: None, dht: true, mdns: true, lan: true, relay_only: false, port: DEFAULT_PORT, direct: Vec::new(), dial_timeout: Duration::from_secs(25), sim: Sim::default(), loopback: false, mirror: crate::mirror::MirrorConfig::default() }
    }
}

impl NetConfig {
    /// This PC only: no relay, no lookups, every socket on 127.0.0.1 (tests and bots).
    pub fn local_only() -> Self {
        NetConfig { n0_relays: false, relays: Vec::new(), n0_dns: false, dns_server: None, dht: false, mdns: false, lan: true, relay_only: false, port: 0, direct: Vec::new(), dial_timeout: Duration::from_secs(10), sim: Sim::default(), loopback: true, mirror: crate::mirror::MirrorConfig::default() }
    }

    /// No way to reach anyone off this network.
    pub fn lan_only(&self) -> bool {
        !self.n0_relays && self.relays.is_empty() && !self.n0_dns && !self.dht
    }
}

/// What the link reports per peer: the path, its round trip (ms) and the packets lost lately (%).
pub type Paths = Arc<Mutex<BTreeMap<u8, (&'static str, u32, f32)>>>;

/// Packets lost lately on a connection: the share lost (percent) since the last reading, kept
/// from the reading before when too few packets went out to say.
#[derive(Debug, Default)]
pub struct LossMeter {
    prev: Option<(u64, u64)>,
    pub loss: f32,
}

impl LossMeter {
    /// `sent` and `lost`: the connection's packet counts so far.
    pub fn update(&mut self, sent: u64, lost: u64) -> f32 {
        if let Some((s, l)) = self.prev {
            let (ds, dl) = (sent.saturating_sub(s), lost.saturating_sub(l));
            if ds < 20 {
                return self.loss;
            }
            self.loss = (dl as f32 / ds as f32 * 100.0).min(100.0);
        }
        self.prev = Some((sent, lost));
        self.loss
    }
}

fn report(c: &Connection, m: &mut LossMeter) -> (&'static str, u32, f32) {
    let (path, rtt) = path_of(c);
    let st = c.stats();
    (path, rtt, m.update(st.sent_packets, st.lost_packets))
}

enum Cmd {
    /// (reliable, `[to][payload]`)
    Send(bool, Vec<u8>),
    /// Host: close this joiner's connection shortly (after a kick's last words went out).
    Drop(u8),
}

/// What the link's tasks hand to the session: (came down the reliable lane, frame).
type Inbox = mpsc::Sender<(bool, Vec<u8>)>;

pub struct Link {
    rt: Option<tokio::runtime::Runtime>,
    tx: UnboundedSender<Cmd>,
    rx: mpsc::Receiver<(bool, Vec<u8>)>,
    sim: Option<Mutex<SimState>>,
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

/// What an endpoint tells the lookup services, and how it reaches others.
#[derive(Debug, PartialEq, Eq)]
pub struct Plan {
    /// Publish our relay to n0's DNS (pkarr), look others up there.
    pub dns_publish: bool,
    pub dns_lookup: bool,
    pub dht_publish: bool,
    pub dht_lookup: bool,
    /// Announce ourselves by mDNS on the LAN, look others up by it.
    pub mdns_advertise: bool,
    pub mdns_lookup: bool,
    /// IP sockets (direct paths, hole punching), and UPnP / NAT-PMP port mapping.
    pub ip: bool,
    pub portmap: bool,
}

/// Only the host is ever looked up: a joiner publishes nothing (it dials, it is never dialed by
/// id), which spares the DHT and n0's DNS one record per joiner and keeps joiners' ids out of
/// them. Relay only means no IP socket at all, so no direct path can be made either way.
pub fn plan(cfg: &NetConfig, host: bool) -> Plan {
    let ip = !cfg.relay_only;
    Plan {
        dns_publish: host && cfg.n0_dns,
        dns_lookup: cfg.n0_dns,
        dht_publish: host && cfg.dht,
        dht_lookup: cfg.dht,
        mdns_advertise: host && cfg.mdns && ip,
        mdns_lookup: cfg.mdns && ip,
        ip,
        portmap: ip && !cfg.loopback,
    }
}

fn builder(cfg: &NetConfig, secret: SecretKey, accept: bool) -> Result<iroh::endpoint::Builder, String> {
    use iroh::address_lookup::{DnsAddressLookup, PkarrPublisher, PkarrResolver};
    let p = plan(cfg, accept);
    if cfg.relay_only && relay_mode(cfg).is_ok_and(|m| matches!(m, RelayMode::Disabled)) {
        return Err("relay_only=1 needs a relay: set relay=default or list yours in relays=".into());
    }
    let own_dns = match &cfg.dns_server {
        Some(u) => Some(u.trim().parse::<url::Url>().map_err(|e| format!("dns_server {u}: {e}"))?),
        None => None,
    };
    let mut b = Endpoint::builder(presets::Minimal).secret_key(secret);
    b = b.relay_mode(relay_mode(cfg)?);
    match (own_dns, p.dns_publish, p.dns_lookup) {
        (_, false, false) => {}
        (Some(u), publish, _) => {
            if publish {
                b = b.address_lookup(PkarrPublisher::builder(u.clone()));
            }
            b = b.address_lookup(PkarrResolver::builder(u));
        }
        (None, publish, _) => {
            if publish {
                b = b.address_lookup(PkarrPublisher::n0_dns());
            }
            b = b.address_lookup(PkarrResolver::n0_dns()).address_lookup(DnsAddressLookup::n0_dns());
        }
    }
    if p.dht_lookup {
        let d = iroh_mainline_address_lookup::DhtAddressLookup::builder();
        b = b.address_lookup(if p.dht_publish { d } else { d.no_publish() });
    }
    if p.mdns_lookup {
        b = b.address_lookup(iroh_mdns_address_lookup::MdnsAddressLookup::builder().service_name("altify-mp").advertise(p.mdns_advertise));
    }
    if accept {
        b = b.alpns(vec![ALPN.to_vec()]);
    }
    if !p.portmap {
        b = b.portmapper_config(iroh::endpoint::PortmapperConfig::Disabled);
    }
    if !p.ip {
        b = b.clear_ip_transports();
    }
    Ok(b)
}

/// The address a joiner dials: the host's id, and the addresses to try first (none relay only).
pub fn dial_addr(host: EndpointId, cfg: &NetConfig) -> EndpointAddr {
    let mut addr = EndpointAddr::new(host);
    if !cfg.relay_only {
        for d in &cfg.direct {
            addr = addr.with_ip_addr(*d);
        }
    }
    addr
}

async fn bind(cfg: &NetConfig, secret: SecretKey, accept: bool) -> Result<Endpoint, String> {
    let port = if accept { cfg.port } else { 0 };
    let b = builder(cfg, secret.clone(), accept)?;
    if cfg.relay_only {
        // binding an address would add the IP transport back
        return b.bind().await.map_err(|e| e.to_string());
    }
    // loopback: the default sockets (every interface, IPv4 and IPv6) are dropped first
    let on = |b: iroh::endpoint::Builder, port: u16| {
        let (b, ip) = if cfg.loopback { (b.clear_ip_transports(), [127, 0, 0, 1]) } else { (b, [0, 0, 0, 0]) };
        b.bind_addr(SocketAddr::from((ip, port))).map_err(|e| e.to_string())
    };
    let first = on(b, port)?.bind().await;
    match first {
        Ok(e) => Ok(e),
        // the fixed port is taken (a second copy, another app): any port, LAN probe still works
        Err(_) if port != 0 => on(builder(cfg, secret, accept)?, 0)?.bind().await.map_err(|e| e.to_string()),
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
fn reader(mut r: RecvStream) -> (Receiver<Vec<u8>>, tokio::task::JoinHandle<()>) {
    // bounded: when the owner falls behind, the read stops and QUIC's flow control slows the sender
    let (tx, rx) = channel(READ_QUEUE);
    let t = tokio::spawn(async move {
        while let Some(f) = read_frame(&mut r).await {
            if tx.send(f).await.is_err() {
                break;
            }
        }
    });
    (rx, t)
}

/// A frame as a datagram if the path takes one of that size now. False: use the stream.
fn datagram(conn: &Connection, frame: &[u8]) -> bool {
    match conn.max_datagram_size() {
        Some(max) if frame.len() <= max => {
            // a full send buffer drops the oldest datagram; a closing connection drops this one
            let _ = conn.send_datagram(Bytes::copy_from_slice(frame));
            true
        }
        _ => false,
    }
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

/// Host: a joiner's reliable queue and its connection (for datagrams, and to drop it).
#[derive(Clone)]
struct Writer {
    tx: Sender<Vec<u8>>,
    conn: Connection,
}

impl Writer {
    fn reliable(&self, frame: Vec<u8>) {
        if let Err(tokio::sync::mpsc::error::TrySendError::Full(_)) = self.tx.try_send(frame) {
            // it stopped reading long ago: let it go rather than queue without end
            self.conn.close(3u32.into(), b"too slow");
        }
    }

    fn send(&self, reliable: bool, frame: &[u8]) {
        if reliable || !datagram(&self.conn, frame) {
            self.reliable(frame.to_vec());
        }
    }
}

/// Host: every joiner's writer.
type Writers = Arc<Mutex<BTreeMap<u8, Writer>>>;

fn hello_ctx(joiner: &EndpointId, host: &EndpointId) -> Vec<u8> {
    [&joiner.as_bytes()[..], &host.as_bytes()[..]].concat()
}

/// The joiner's hello: the pass proven for this connection only.
pub fn hello_frame(keys: &Keys, joiner: &EndpointId, host: &EndpointId) -> Vec<u8> {
    let mut f = HELLO_TAG.to_vec();
    f.push(crate::proto::VERSION);
    f.extend_from_slice(&keys.seal_for(HELLO, &hello_ctx(joiner, host)));
    f
}

#[derive(Debug, PartialEq, Eq)]
pub enum Hello {
    Good,
    /// A hello of another protocol version (it may prove nothing we can check).
    Version(u8),
    Bad,
}

pub fn check_hello(keys: &Keys, f: &[u8], joiner: &EndpointId, host: &EndpointId) -> Hello {
    if f == HELLO {
        // protocol 4 and before
        return Hello::Version(4);
    }
    match f {
        [a, b, c, v, rest @ ..] if [*a, *b, *c] == *HELLO_TAG => {
            if *v != crate::proto::VERSION {
                Hello::Version(*v)
            } else if keys.open_for(rest, &hello_ctx(joiner, host)).as_deref() == Some(HELLO) {
                Hello::Good
            } else {
                Hello::Bad
            }
        }
        _ => Hello::Bad,
    }
}

/// Host: who may start a handshake. Bounded in every way: connections waiting for their hello in
/// all and per source, and sources whose hellos keep failing are shut out for a while.
#[derive(Default)]
pub struct Gate {
    pending: HashMap<String, usize>,
    total: usize,
    /// Per source: failed hellos and since when they are counted.
    bad: HashMap<String, (u32, Instant)>,
}

impl Gate {
    pub fn source(a: &IncomingAddr) -> String {
        match a {
            IncomingAddr::Ip(sa) => sa.ip().to_string(),
            IncomingAddr::Relay { endpoint_id, .. } => endpoint_id.to_string(),
            other => format!("{other:?}"),
        }
    }

    /// May this source start a handshake now? If so, it counts as pending until `done`.
    pub fn admit(&mut self, src: &str, now: Instant) -> bool {
        self.bad.retain(|_, b| now.duration_since(b.1) < BAD_WINDOW);
        if self.total >= MAX_PENDING || self.pending.get(src).copied().unwrap_or(0) >= MAX_PENDING_PER_SOURCE || self.bad.get(src).is_some_and(|b| b.0 >= MAX_BAD) {
            return false;
        }
        self.total += 1;
        *self.pending.entry(src.to_string()).or_default() += 1;
        true
    }

    /// The handshake of a connection from `src` ended, with a good hello or not.
    pub fn done(&mut self, src: &str, good: bool, now: Instant) {
        self.total = self.total.saturating_sub(1);
        if let Some(n) = self.pending.get_mut(src) {
            *n -= 1;
            if *n == 0 {
                self.pending.remove(src);
            }
        }
        if !good {
            // bounded: the oldest record goes first when there are too many
            if self.bad.len() >= 1024 && !self.bad.contains_key(src) {
                if let Some(k) = self.bad.iter().min_by_key(|b| b.1.1).map(|b| b.0.clone()) {
                    self.bad.remove(&k);
                }
            }
            let b = self.bad.entry(src.to_string()).or_insert((0, now));
            b.0 += 1;
        }
    }
}

impl Link {
    pub fn host(keys: &Keys, cfg: &NetConfig) -> Result<Link, String> {
        let rt = runtime()?;
        let secret = SecretKey::from_bytes(&keys.host_secret());
        let ep = rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), bind(cfg, secret, true)).await }).map_err(|_| "the network did not start".to_string())??;
        let (tx, mut cmd) = unbounded_channel::<Cmd>();
        let (out, rx) = mpsc::channel();
        let paths: Paths = Arc::default();
        let writers: Writers = Arc::default();
        let _ = out.send((true, vec![CONTROL, C_YOU, 0]));
        // accept loop
        {
            let (ep, out, paths, writers) = (ep.clone(), out.clone(), paths.clone(), writers.clone());
            let gate = Arc::new(Mutex::new(Gate::default()));
            let host_id = ep.id();
            let keys = keys.clone();
            rt.spawn(async move {
                while let Some(inc) = ep.accept().await {
                    let src = Gate::source(&inc.remote_addr());
                    if !lock(&gate).admit(&src, Instant::now()) {
                        // a flood of connections that never prove the pass: no more until some finish
                        inc.refuse();
                        continue;
                    }
                    let (out, paths, writers, gate, keys) = (out.clone(), paths.clone(), writers.clone(), gate.clone(), keys.clone());
                    tokio::spawn(async move {
                        let hello = tokio::time::timeout(HANDSHAKE_LIMIT, async {
                            let conn = inc.await.ok()?;
                            let (mut send, mut recv) = conn.accept_bi().await.ok()?;
                            let f = tokio::time::timeout(HELLO_LIMIT, read_frame(&mut recv)).await.ok().flatten().unwrap_or_default();
                            match check_hello(&keys, &f, &conn.remote_id(), &host_id) {
                                Hello::Good => Some((conn, send, recv)),
                                Hello::Version(v) => {
                                    // told in words its build understands (a close frame), and the
                                    // host's player is told once by the session
                                    let ours = crate::proto::VERSION;
                                    let fix = if v > ours { "the host needs to update Altify MP" } else { "update your Altify MP" };
                                    let why = format!("version mismatch: the host runs protocol {ours}, you run {v} ({fix})");
                                    let _ = tokio::time::timeout(WRITE_LIMIT, write_frame(&mut send, &close_frame(&why))).await;
                                    let _ = send.finish();
                                    let _ = out.send((true, vec![CONTROL, C_OLD, v]));
                                    tokio::time::sleep(Duration::from_millis(300)).await;
                                    conn.close(5u32.into(), b"version");
                                    None
                                }
                                Hello::Bad => {
                                    conn.close(2u32.into(), b"bad hello");
                                    None
                                }
                            }
                        })
                        .await
                        .ok()
                        .flatten();
                        lock(&gate).done(&src, hello.is_some(), Instant::now());
                        if let Some((conn, send, recv)) = hello {
                            host_conn(conn, send, recv, out, paths, writers).await;
                        }
                    });
                }
            });
        }
        // outgoing: [to][payload] from the session, sent as [0][payload]
        {
            let writers = writers.clone();
            rt.spawn(async move {
                while let Some(c) = cmd.recv().await {
                    match c {
                        Cmd::Send(reliable, f) => {
                            let Some((&to, payload)) = f.split_first() else { continue };
                            let mut g = Vec::with_capacity(f.len());
                            g.push(0);
                            g.extend_from_slice(payload);
                            let to_whom: Vec<Writer> = lock(&writers).iter().filter(|(s, _)| to == BROADCAST || to == **s).map(|(_, w)| w.clone()).collect();
                            for w in to_whom {
                                w.send(reliable, &g);
                            }
                        }
                        Cmd::Drop(slot) => {
                            if let Some(w) = lock(&writers).get(&slot).cloned() {
                                tokio::spawn(async move {
                                    // time for the last words (the kick's reason) to go out
                                    tokio::time::sleep(Duration::from_millis(400)).await;
                                    w.conn.close(4u32.into(), b"kicked");
                                });
                            }
                        }
                    }
                }
            });
        }
        watch_relays(&rt, &ep, cfg, out);
        let local_port = port_of(&ep);
        Ok(Link { host_id: ep.id().to_string(), rt: Some(rt), tx, rx, sim: sim_of(cfg), paths, ep, local_port })
    }

    pub fn join(keys: &Keys, cfg: &NetConfig) -> Result<Link, String> {
        let rt = runtime()?;
        let host = SecretKey::from_bytes(&keys.host_secret()).public();
        let ep = rt.block_on(async { tokio::time::timeout(Duration::from_secs(10), bind(cfg, SecretKey::generate(), false)).await }).map_err(|_| "the network did not start".to_string())??;
        let (tx, cmd) = unbounded_channel::<Cmd>();
        let (out, rx) = mpsc::channel();
        let paths: Paths = Arc::default();
        let addr = dial_addr(host, cfg);
        {
            let (ep, out, paths, wait, keys, me) = (ep.clone(), out.clone(), paths.clone(), cfg.dial_timeout, keys.clone(), ep.id());
            rt.spawn(async move {
                let conn = match tokio::time::timeout(wait, ep.connect(addr, ALPN)).await {
                    Ok(Ok(c)) => c,
                    Ok(Err(e)) => {
                        let _ = out.send((true, close_frame(&format!("could not reach the host: {e}"))));
                        return;
                    }
                    Err(_) => {
                        let _ = out.send((true, close_frame("no host found with that pass (is the host in a world, with the same pass and the same Altify MP version?)")));
                        return;
                    }
                };
                joiner_conn(conn, cmd, out, paths, keys, me).await;
            });
        }
        watch_relays(&rt, &ep, cfg, out);
        let local_port = port_of(&ep);
        Ok(Link { host_id: host.to_string(), rt: Some(rt), tx, rx, sim: sim_of(cfg), paths, ep, local_port })
    }

    /// A session frame `[to][payload]`, down the reliable lane or as a datagram.
    pub fn send(&self, reliable: bool, frame: Vec<u8>) {
        match &self.sim {
            Some(sim) => lock(sim).hold(false, reliable, frame, Instant::now()),
            None => {
                let _ = self.tx.send(Cmd::Send(reliable, frame));
            }
        }
    }

    /// Frames for the session (never blocks).
    pub fn poll(&self) -> Vec<Vec<u8>> {
        let Some(sim) = &self.sim else { return self.rx.try_iter().map(|f| f.1).collect() };
        let now = Instant::now();
        let mut sim = lock(sim);
        for (reliable, f) in sim.due(false, now, false) {
            let _ = self.tx.send(Cmd::Send(reliable, f));
        }
        for (reliable, f) in self.rx.try_iter() {
            sim.hold(true, reliable, f, now);
        }
        sim.due(true, now, false).into_iter().map(|f| f.1).collect()
    }

    /// Host: closes a joiner's connection (after a kick).
    pub fn drop_slot(&self, slot: u8) {
        let _ = self.tx.send(Cmd::Drop(slot));
    }

    /// The simulated network's counts: frames out, lost out, frames in, lost in.
    pub fn sim_stats(&self) -> Option<[u32; 4]> {
        self.sim.as_ref().map(|s| lock(s).stats)
    }

    pub fn paths(&self) -> BTreeMap<u8, &'static str> {
        lock(&self.paths).iter().map(|(s, p)| (*s, p.0)).collect()
    }

    /// Round trip time per peer, ms.
    pub fn rtts(&self) -> BTreeMap<u8, u32> {
        lock(&self.paths).iter().map(|(s, p)| (*s, p.1)).collect()
    }

    /// Per peer: relayed or not, round trip, packets lost lately (percent). A simulated network
    /// (tests) adds its lag and loss.
    pub fn links(&self) -> BTreeMap<u8, crate::mirror::LinkInfo> {
        let sim = self.sim.as_ref().map(|s| lock(s).cfg);
        lock(&self.paths)
            .iter()
            .map(|(s, p)| {
                let (rtt, loss) = sim.map_or((p.1, p.2), |c| (p.1 + 2 * c.lag_ms + c.jitter_ms, p.2.max(c.loss)));
                (*s, crate::mirror::LinkInfo { relay: p.0 == "relay", rtt_ms: rtt, loss })
            })
            .collect()
    }

    pub fn node_id(&self) -> String {
        self.ep.id().to_string()
    }

    /// Closes every connection and stops the runtime, within about 3 s.
    pub fn close(mut self) {
        // what the simulated network still holds goes out now (the goodbye)
        if let Some(sim) = &self.sim {
            for (reliable, f) in lock(sim).due(false, Instant::now(), true) {
                let _ = self.tx.send(Cmd::Send(reliable, f));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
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

fn sim_of(cfg: &NetConfig) -> Option<Mutex<SimState>> {
    cfg.sim.is_on().then(|| Mutex::new(SimState { cfg: cfg.sim, rng: 0x2545_f491_4f6c_dd1d ^ u64::from(crate::crypto::random_u32()), out: Lane::default(), inn: Lane::default(), stats: [0; 4] }))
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

async fn host_conn(conn: Connection, mut send: SendStream, recv: RecvStream, out: Inbox, paths: Paths, writers: Writers) {
    let (wtx, mut wrx) = channel::<Vec<u8>>(WRITE_QUEUE);
    let me = Writer { tx: wtx, conn: conn.clone() };
    let slot = {
        let mut w = lock(&writers);
        match (1..=MAX_JOINERS).find(|s| !w.contains_key(s)) {
            None => None,
            Some(slot) => {
                // the newcomer learns its slot and who is here; the others learn of it
                me.reliable(vec![CONTROL, C_YOU, slot]);
                me.reliable(vec![CONTROL, C_PRESENT, 0]);
                for (s, o) in w.iter() {
                    me.reliable(vec![CONTROL, C_PRESENT, *s]);
                    o.reliable(vec![CONTROL, C_PRESENT, slot]);
                }
                w.insert(slot, me);
                // told under the lock, as the others are: whoever had this slot before was
                // reported gone under the same lock (below), so "gone" never comes after
                // "present" for a slot that was taken again
                let _ = out.send((true, vec![CONTROL, C_PRESENT, slot]));
                Some(slot)
            }
        }
    };
    let Some(slot) = slot else {
        let _ = tokio::time::timeout(WRITE_LIMIT, write_frame(&mut send, &[CONTROL, C_FULL, 0])).await;
        let _ = send.finish();
        tokio::time::sleep(Duration::from_millis(300)).await;
        conn.close(1u32.into(), b"full");
        return;
    };
    let mut meter = LossMeter::default();
    lock(&paths).insert(slot, report(&conn, &mut meter));
    let mut writer = tokio::spawn(async move {
        while let Some(f) = wrx.recv().await {
            if !write_frame(&mut send, &f).await {
                break;
            }
        }
    });
    let (mut frames, read_task) = reader(recv);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // what one joiner may push at the session, whatever it sends
    let mut rate = crate::session::Bucket::new(PEER_RATE, PEER_BURST, Instant::now());
    // a joiner's frames are payloads; the host's side of the session sees [slot][payload]
    let tagged = |f: &[u8]| {
        let mut g = Vec::with_capacity(f.len() + 1);
        g.push(slot);
        g.extend_from_slice(f);
        g
    };
    loop {
        tokio::select! {
            f = frames.recv() => match f {
                Some(f) => {
                    if rate.take(Instant::now()) && out.send((true, tagged(&f))).is_err() { break; }
                }
                None => break,
            },
            d = conn.read_datagram() => match d {
                Ok(d) => {
                    if !d.is_empty() && d.len() <= MAX_FRAME && rate.take(Instant::now()) && out.send((false, tagged(&d))).is_err() { break; }
                }
                Err(_) => break,
            },
            // the writer ends when the stream breaks
            _ = &mut writer => break,
            _ = tick.tick() => { lock(&paths).insert(slot, report(&conn, &mut meter)); }
        }
    }
    writer.abort();
    read_task.abort();
    lock(&paths).remove(&slot);
    {
        // the slot is given back and reported gone in one step. Were it reported after the lock
        // is let go, a connection that takes the slot in between would be reported present
        // first and gone second: the session and the other joiners would forget the newcomer,
        // and its join would never be answered.
        let mut w = lock(&writers);
        w.remove(&slot);
        for o in w.values() {
            o.reliable(vec![CONTROL, C_GONE, slot]);
        }
        let _ = out.send((true, vec![CONTROL, C_GONE, slot]));
    }
    conn.close(0u32.into(), b"bye");
}

/// A frame from the host's stream as the session may see it. Control frames are three bytes, and
/// a close frame (the host's last words, a version mismatch) is cut short and cleaned, so a host
/// can't put long or odd text in our chat. None: dropped.
fn from_host(f: Vec<u8>) -> Option<Vec<u8>> {
    if f.first() != Some(&CONTROL) {
        return Some(f);
    }
    if let Some(why) = closed_reason(&f) {
        let mut clean: String = why.chars().filter(|c| crate::proto::text_ok(&c.to_string())).collect();
        while clean.len() > MAX_REASON {
            clean.pop();
        }
        return Some(close_frame(&format!("the host closed the connection: {}", clean.trim())));
    }
    (f.len() == 3 && f[1] != C_OLD && f[1] != C_NOTE).then_some(f)
}

async fn joiner_conn(conn: Connection, mut cmd: UnboundedReceiver<Cmd>, out: Inbox, paths: Paths, keys: Keys, me: EndpointId) {
    let Ok((mut send, recv)) = conn.open_bi().await else {
        let _ = out.send((true, close_frame("the host did not open the world")));
        return;
    };
    if !tokio::time::timeout(WRITE_LIMIT, write_frame(&mut send, &hello_frame(&keys, &me, &conn.remote_id()))).await.unwrap_or(false) {
        let _ = out.send((true, close_frame("the host did not open the world")));
        return;
    }
    let mut meter = LossMeter::default();
    lock(&paths).insert(0, report(&conn, &mut meter));
    let (mut frames, read_task) = reader(recv);
    let mut tick = tokio::time::interval(Duration::from_secs(1));
    // what the host may push at our session, whatever it sends
    let mut rate = crate::session::Bucket::new(HOST_RATE, HOST_BURST, Instant::now());
    let gone = |conn: &Connection| {
        let why = conn.close_reason().map(|e| format!(" ({e})")).unwrap_or_default();
        close_frame(&format!("the host left{why}"))
    };
    loop {
        tokio::select! {
            f = frames.recv() => match f {
                Some(f) => {
                    if let Some(f) = from_host(f).filter(|_| rate.take(Instant::now()))
                        && out.send((true, f)).is_err()
                    {
                        break;
                    }
                }
                None => {
                    let _ = out.send((true, gone(&conn)));
                    break;
                }
            },
            d = conn.read_datagram() => match d {
                // control frames only ever come down the stream
                Ok(d) => { if !d.is_empty() && d.len() <= MAX_FRAME && d[0] != CONTROL && rate.take(Instant::now()) && out.send((false, d.to_vec())).is_err() { break; } }
                Err(_) => {
                    let _ = out.send((true, gone(&conn)));
                    break;
                }
            },
            c = cmd.recv() => match c {
                // to the host: the payload only
                Some(Cmd::Send(reliable, f)) => {
                    if f.len() > 1 && (reliable || !datagram(&conn, &f[1..])) {
                        // with a limit: nothing is read from the host while this waits
                        match tokio::time::timeout(WRITE_LIMIT, write_frame(&mut send, &f[1..])).await {
                            Ok(true) => {}
                            Ok(false) => {
                                let _ = out.send((true, gone(&conn)));
                                break;
                            }
                            Err(_) => {
                                let _ = out.send((true, close_frame("the host went quiet (it stopped reading)")));
                                break;
                            }
                        }
                    }
                }
                Some(Cmd::Drop(_)) => {}
                None => break,
            },
            _ = tick.tick() => { lock(&paths).insert(0, report(&conn, &mut meter)); }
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
    fn relay_modes() {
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
        assert!(NetConfig::local_only().loopback && !NetConfig::default().loopback, "tests and bots never listen on the network");
    }

    /// A host that takes the connection and the hello and then reads nothing: the joiner's
    /// writes stop at the flow control limit. The link gives up after WRITE_LIMIT with a reason,
    /// and goes on reporting to its owner meanwhile.
    #[test]
    fn a_host_that_stops_reading_ends_the_link_with_a_reason() {
        let keys = Keys::derive("deaf host pass 1").unwrap();
        let cfg = NetConfig::local_only();
        let rt = runtime().unwrap();
        let ep = rt.block_on(bind(&cfg, SecretKey::from_bytes(&keys.host_secret()), true)).unwrap();
        let port = port_of(&ep);
        let deaf = ep.clone();
        rt.spawn(async move {
            let Some(inc) = deaf.accept().await else { return };
            let Ok(conn) = inc.await else { return };
            let Ok((_send, mut recv)) = conn.accept_bi().await else { return };
            let _ = read_frame(&mut recv).await;
            // everything stays open, nothing more is read
            std::future::pending::<()>().await;
        });
        let mut jc = cfg.clone();
        jc.direct = vec![SocketAddr::from(([127, 0, 0, 1], port))];
        let link = Link::join(&keys, &jc).unwrap();
        let frame = vec![7u8; 8000];
        let (t0, mut sent, mut why) = (Instant::now(), 0, None);
        while why.is_none() && t0.elapsed() < Duration::from_secs(40) {
            // up to 32 MB: far more than goes through unread
            if sent < 4000 {
                (0..20).for_each(|_| link.send(true, frame.clone()));
                sent += 20;
            }
            why = link.poll().iter().find_map(|f| closed_reason(f));
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(why.as_deref(), Some("the host went quiet (it stopped reading)"), "after {:?}, {sent} frames", t0.elapsed());
        assert!(t0.elapsed() < Duration::from_secs(25), "{:?}", t0.elapsed());
        let t1 = Instant::now();
        link.close();
        assert!(t1.elapsed() < Duration::from_secs(5), "closing is bounded: {:?}", t1.elapsed());
        rt.shutdown_timeout(Duration::from_secs(1));
    }

    #[test]
    fn joiners_publish_nothing_and_relay_only_has_no_ip_at_all() {
        let c = NetConfig::default();
        let (h, j) = (plan(&c, true), plan(&c, false));
        assert!(h.dns_publish && h.dht_publish && h.mdns_advertise && h.ip && h.portmap);
        assert!(!j.dns_publish && !j.dht_publish && !j.mdns_advertise, "a joiner is never looked up: {j:?}");
        assert!(j.dns_lookup && j.dht_lookup && j.mdns_lookup && j.ip);
        let ro = NetConfig { relay_only: true, ..NetConfig::default() };
        for p in [plan(&ro, true), plan(&ro, false)] {
            assert!(!p.ip && !p.portmap && !p.mdns_advertise && !p.mdns_lookup, "{p:?}");
        }
        assert!(!plan(&NetConfig::local_only(), true).portmap, "tests never probe the router");
        // a typed or found address is not dialed relay only
        let id = SecretKey::generate().public();
        let mut d = NetConfig { direct: vec![SocketAddr::from(([10, 0, 0, 5], 27015))], ..NetConfig::default() };
        assert_eq!(dial_addr(id, &d).ip_addrs().count(), 1);
        d.relay_only = true;
        assert_eq!(dial_addr(id, &d).ip_addrs().count(), 0);
        // relay only without a relay can't work, and says so
        let none = NetConfig { relay_only: true, ..NetConfig::local_only() };
        assert!(builder(&none, SecretKey::generate(), true).err().is_some_and(|e| e.contains("needs a relay")));
    }

    /// A relay only endpoint (here with a relay on this PC that is not there) has no IP socket:
    /// nothing to hole punch with, no address to give a peer. Nothing listens anywhere.
    #[test]
    fn a_relay_only_endpoint_binds_no_ip_socket() {
        let cfg = NetConfig { relay_only: true, relays: vec!["https://127.0.0.1:9".into()], ..NetConfig::local_only() };
        let rt = runtime().unwrap();
        for host in [true, false] {
            let ep = rt.block_on(bind(&cfg, SecretKey::generate(), host)).unwrap();
            assert!(ep.bound_sockets().is_empty(), "{:?}", ep.bound_sockets());
            assert_eq!(ep.addr().ip_addrs().count(), 0);
            rt.block_on(async { tokio::time::timeout(Duration::from_secs(2), ep.close()).await }).ok();
        }
        rt.shutdown_timeout(Duration::from_secs(1));
    }

    #[test]
    fn loss_is_measured_per_window() {
        let mut m = LossMeter::default();
        assert_eq!(m.update(100, 0), 0.0);
        assert_eq!(m.update(300, 10), 5.0);
        assert_eq!(m.update(305, 15), 5.0, "too few packets to say");
        assert_eq!(m.update(500, 15), 2.5, "the window runs on until there are");
        assert_eq!(m.update(700, 15), 0.0);
    }

    #[test]
    fn relay_settings_read_as_documented() {
        assert_eq!(relay_settings(None, None), (DEFAULT_RELAYS.is_empty(), DEFAULT_RELAYS.iter().map(|u| u.to_string()).collect()));
        assert_eq!(relay_settings(Some("off"), None).0, false);
        assert_eq!(relay_settings(Some("custom"), Some("https://a.example, https://b.example")), (false, vec!["https://a.example".into(), "https://b.example".into()]));
        assert_eq!(relay_settings(Some("default"), Some("https://a.example")), (true, vec!["https://a.example".into()]));
        assert_eq!(relay_settings(None, Some("https://a.example")).0, true, "relays= alone adds to n0's, as before");
        assert_eq!(relay_settings(None, Some("")), (true, vec![]));
    }

    #[test]
    fn no_relay_answering_is_said_once_and_its_return_too() {
        let t = Instant::now();
        let s = |n: u64| t + Duration::from_secs(n);
        let mut w = RelayWatch::default();
        assert_eq!(w.update(true, s(0), "r"), None);
        assert_eq!(w.update(false, s(1), "r"), None, "a blip is not news");
        assert_eq!(w.update(false, s(15), "r"), None);
        let down = w.update(false, s(21), "https://a, https://b").unwrap();
        assert!(down.contains("no relay answers (https://a, https://b)") && down.contains("relays="), "{down}");
        assert_eq!(w.update(false, s(60), "r"), None, "said once");
        assert!(w.update(true, s(61), "r").unwrap().contains("answers again"));
        assert_eq!(w.update(true, s(62), "r"), None);
        let mut c = NetConfig { relays: vec!["https://relay.example.com".into()], ..NetConfig::default() };
        assert_eq!(relay_names(&c), "n0's public relays, https://relay.example.com");
        c.n0_relays = false;
        assert_eq!(relay_names(&c), "https://relay.example.com");
        // our own DNS server: a bad address is said, a good one is used
        let bad = NetConfig { dns_server: Some("not a url".into()), ..NetConfig::default() };
        assert!(builder(&bad, SecretKey::generate(), true).err().is_some_and(|e| e.contains("dns_server")));
        let good = NetConfig { dns_server: Some("https://dns.example.com/pkarr".into()), ..NetConfig::default() };
        assert!(builder(&good, SecretKey::generate(), true).is_ok());
    }

    /// A link whose only relay is not there says so to its player, without anything listening on
    /// the network (a relay URL on this PC with nothing behind it).
    #[test]
    fn a_dead_relay_is_reported_to_the_player() {
        let keys = Keys::derive("dead relay pass").unwrap();
        let mut cfg = NetConfig { relays: vec!["https://127.0.0.1:9".into()], ..NetConfig::local_only() };
        cfg.lan = false;
        let host = Link::host(&keys, &cfg).unwrap();
        let t0 = Instant::now();
        let mut note = None;
        while note.is_none() && t0.elapsed() < RELAY_DOWN_AFTER + Duration::from_secs(15) {
            note = host.poll().into_iter().find(|f| f.len() > 3 && f[0] == CONTROL && f[1] == C_NOTE);
            std::thread::sleep(Duration::from_millis(200));
        }
        let note = String::from_utf8_lossy(&note.expect("told")[3..]).into_owned();
        assert!(note.contains("no relay answers (https://127.0.0.1:9)"), "{note}");
        host.close();
    }

    #[test]
    fn the_hello_proves_the_pass_for_this_connection_only() {
        let (k, w) = (Keys::derive("hello proof pass").unwrap(), Keys::derive("hello wrong pass").unwrap());
        let (j, h, other) = (SecretKey::generate().public(), SecretKey::generate().public(), SecretKey::generate().public());
        let f = hello_frame(&k, &j, &h);
        assert_eq!(check_hello(&k, &f, &j, &h), Hello::Good);
        assert_eq!(check_hello(&w, &f, &j, &h), Hello::Bad, "another pass");
        assert_eq!(check_hello(&k, &hello_frame(&w, &j, &h), &j, &h), Hello::Bad, "made without the pass");
        assert_eq!(check_hello(&k, &f, &other, &h), Hello::Bad, "replayed by another endpoint");
        assert_eq!(check_hello(&k, &f, &j, &other), Hello::Bad, "replayed to another host");
        assert_eq!(check_hello(&k, HELLO, &j, &h), Hello::Version(4), "the hello of protocol 4");
        let mut newer = f.clone();
        newer[3] = crate::proto::VERSION + 1;
        assert_eq!(check_hello(&k, &newer, &j, &h), Hello::Version(crate::proto::VERSION + 1));
        let mut t = f.clone();
        let last = t.len() - 1;
        t[last] ^= 1;
        assert_eq!(check_hello(&k, &t, &j, &h), Hello::Bad);
        for n in 0..f.len() {
            assert_ne!(check_hello(&k, &f[..n], &j, &h), Hello::Good, "cut to {n}");
        }
    }

    #[test]
    fn the_gate_bounds_handshakes_per_source_and_shuts_out_bad_ones() {
        let t = Instant::now();
        let mut g = Gate::default();
        assert!((0..MAX_PENDING_PER_SOURCE).all(|_| g.admit("1.2.3.4", t)));
        assert!(!g.admit("1.2.3.4", t), "one source holds a few places at most");
        assert!(g.admit("5.6.7.8", t), "others still get in");
        g.done("1.2.3.4", true, t);
        assert!(g.admit("1.2.3.4", t), "a finished handshake gives its place back");
        // everything waiting at once is bounded too
        let mut n = 0;
        while g.admit(&format!("10.0.0.{n}"), t) {
            n += 1;
            assert!(n <= MAX_PENDING, "bounded");
        }
        assert_eq!(g.total, MAX_PENDING);
        // a source whose hellos keep failing is shut out for a while, then let in again
        let mut g = Gate::default();
        for _ in 0..MAX_BAD {
            assert!(g.admit("6.6.6.6", t));
            g.done("6.6.6.6", false, t);
        }
        assert!(!g.admit("6.6.6.6", t + Duration::from_secs(1)));
        assert!(g.admit("6.6.6.7", t + Duration::from_secs(1)));
        assert!(g.admit("6.6.6.6", t + BAD_WINDOW + Duration::from_secs(1)));
        // the record of bad sources is bounded
        let mut g = Gate::default();
        for i in 0..3000 {
            let src = format!("bad {i}");
            g.admit(&src, t);
            g.done(&src, false, t);
        }
        assert!(g.bad.len() <= 1024 && g.pending.is_empty() && g.total == 0);
    }

    #[test]
    fn what_a_host_sends_down_the_stream_is_checked() {
        assert_eq!(from_host(vec![3, 1, 2]), Some(vec![3, 1, 2]), "a session frame");
        assert_eq!(from_host(vec![CONTROL, C_PRESENT, 2]), Some(vec![CONTROL, C_PRESENT, 2]));
        assert_eq!(from_host(vec![CONTROL, C_PRESENT, 2, 0]), None, "control frames are three bytes");
        assert_eq!(from_host(vec![CONTROL, C_OLD, 2]), None, "host side only");
        assert_eq!(from_host(note_frame("fake system line")), None, "notes come from our own link only");
        assert_eq!(from_host(vec![CONTROL, C_NOTE, 0]), None);
        let mut long = close_frame(&format!("line\n[MP] fake\u{202e} {}", "x".repeat(5000)));
        long.extend_from_slice(&[0xff, 0xfe]);
        let why = closed_reason(&from_host(long).unwrap()).unwrap();
        assert!(why.starts_with("the host closed the connection: line[MP] fake "), "{why}");
        assert!(why.len() <= MAX_REASON + 40 && crate::proto::text_ok(&why), "{} bytes", why.len());
    }

    /// Someone who knows the host's id but not the pass (the id is public while hosting) dials
    /// it: no place is given, the party is never told, and a real joiner still gets slot 1. A
    /// build of another version is told why in words.
    #[test]
    fn a_connection_without_the_pass_takes_no_place() {
        let keys = Keys::derive("no place pass 1").unwrap();
        let cfg = NetConfig::local_only();
        let host = Link::host(&keys, &cfg).unwrap();
        let addr = SocketAddr::from(([127, 0, 0, 1], host.local_port));
        let host_id: EndpointId = host.ep.id();
        let rt = runtime().unwrap();
        let mut whys = Vec::new();
        for first in [b"not a hello at all".to_vec(), HELLO.to_vec(), hello_frame(&Keys::derive("not the right pass").unwrap(), &host_id, &host_id)] {
            let why = rt.block_on(async {
                let ep = bind(&cfg, SecretKey::generate(), false).await.unwrap();
                let conn = ep.connect(EndpointAddr::new(host_id).with_ip_addr(addr), ALPN).await.unwrap();
                let (mut send, mut recv) = conn.open_bi().await.unwrap();
                write_frame(&mut send, &first).await;
                let said = tokio::time::timeout(Duration::from_secs(5), read_frame(&mut recv)).await.ok().flatten();
                let _ = tokio::time::timeout(Duration::from_secs(5), conn.closed()).await;
                ep.close().await;
                said.and_then(|f| closed_reason(&f))
            });
            whys.push(why);
        }
        assert_eq!(whys[0], None);
        assert!(whys[1].as_deref().is_some_and(|w| w.contains("version mismatch") && w.contains("you run 4")), "{whys:?}");
        assert_eq!(whys[2], None);
        let seen: Vec<Vec<u8>> = host.poll();
        assert!(!seen.iter().any(|f| f.len() == 3 && f[0] == CONTROL && f[1] == C_PRESENT), "nobody was let in: {seen:?}");
        assert!(seen.contains(&vec![CONTROL, C_OLD, 4]), "the host's player is told of the old build");
        // a joiner with the pass gets the first place
        let mut jc = cfg.clone();
        jc.direct = vec![addr];
        let j = Link::join(&keys, &jc).unwrap();
        let t0 = Instant::now();
        let mut got = Vec::new();
        while !got.contains(&vec![CONTROL, C_YOU, 1]) && t0.elapsed() < Duration::from_secs(10) {
            got.extend(j.poll());
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(got.contains(&vec![CONTROL, C_YOU, 1]), "{got:?}");
        j.close();
        host.close();
        rt.shutdown_timeout(Duration::from_secs(1));
    }

    fn sim(cfg: Sim) -> SimState {
        SimState { cfg, rng: 0x1234_5678_9abc_def1, out: Lane::default(), inn: Lane::default(), stats: [0; 4] }
    }

    #[test]
    fn the_simulated_network_delays_loses_and_keeps_reliable_order() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        // lag only: nothing before 100 ms, everything after, in order
        let mut s = sim(Sim { lag_ms: 100, jitter_ms: 0, loss: 0.0 });
        for i in 0..10u8 {
            s.hold(false, i % 2 == 0, vec![i], t);
        }
        assert!(s.due(false, ms(99), false).is_empty());
        assert_eq!(s.due(false, ms(100), false).into_iter().map(|f| f.1[0]).collect::<Vec<_>>(), (0..10).collect::<Vec<_>>());
        // loss and jitter: datagrams go missing, reliable frames all arrive and in order
        let mut s = sim(Sim { lag_ms: 50, jitter_ms: 40, loss: 20.0 });
        for i in 0..200u8 {
            s.hold(true, true, vec![i], ms(u64::from(i) * 5));
            s.hold(true, false, vec![i], ms(u64::from(i) * 5));
        }
        let got = s.due(true, ms(60_000), false);
        let rel: Vec<u8> = got.iter().filter(|f| f.0).map(|f| f.1[0]).collect();
        let unrel = got.iter().filter(|f| !f.0).count();
        assert_eq!(rel, (0..200).collect::<Vec<_>>(), "reliable: all of them, in order");
        assert!((120..190).contains(&unrel), "about a fifth of the datagrams lost: {unrel} left");
        assert!(s.stats[3] > 40, "{:?}", s.stats);
        assert!(!Sim::default().is_on());
    }
}
