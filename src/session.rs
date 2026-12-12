//! One player's side of a room, without sockets: relay frames in, relay frames and events out.
//!
//! Slots are the relay's. The host is the authority: joiners talk only to the host, the host
//! keeps the roster, relays chat, skins and actions, batches everyone's state and streams the
//! world. Every frame is sealed with the pass key and carries the sender's session id and a
//! counter that must rise, so a relay replaying old frames gets nowhere.

use crate::crypto::{Keys, random_u32};
use crate::mirror::{Inbound, LinkInfo, MirrorConfig, Quality, View};
use crate::proto::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const BROADCAST: u8 = 0xff;
/// Dev link messages a player may send: a second, and at once (a diagnostic snapshot's parts).
pub const DEV_RATE: f64 = 5.0;
pub const DEV_BURST: f64 = 10.0;
pub const CONTROL: u8 = 0xfe;
pub const C_YOU: u8 = 0;
pub const C_PRESENT: u8 = 1;
pub const C_GONE: u8 = 2;
pub const C_FULL: u8 = 3;
/// Host: the link refused a hello of another protocol version (the version in the slot byte).
pub const C_OLD: u8 = 4;
/// A line for the player from our own link (no relay answers...): `[CONTROL, C_NOTE, 0, text]`.
/// 9 is the link's "closed" (net::C_CLOSED).
pub const C_NOTE: u8 = 10;
/// A joiner says something to the host at least this often.
const KEEPALIVE: Duration = Duration::from_secs(1);
/// A joiner acknowledges the mirror frames it got at most this often (each says the last 33).
const ACK_EVERY: Duration = Duration::from_millis(200);
/// A player's aim point is at most this far (m) from where it stands (the game aims 40 m out from
/// the camera); further, the aim is dropped, so a puppet never shoots across the map.
pub const AIM_RANGE: f32 = 80.0;
/// A hit is passed on only between players this close (m) by their last states.
pub const HIT_RANGE: f32 = 1000.0;
/// A car is asked for at most this far (m) from the player asking.
pub const CAR_REACH: f32 = 30.0;

/// What QUIC, UDP and IP add to a frame on the wire, about (bytes): for the estimate only.
pub const WIRE_EXTRA: f32 = 48.0;

/// Bytes a second on one link over the last second, by kind: player states, the mirrored world
/// (frames and acknowledgements), everything else. Sealed frame bytes; `wire_*` adds an estimate
/// of what QUIC, UDP and IP put around each frame.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rates {
    pub out: [f32; 3],
    pub inn: [f32; 3],
    pub frames_out: f32,
    pub frames_in: f32,
}

impl Rates {
    pub fn out_total(&self) -> f32 {
        self.out.iter().sum()
    }
    pub fn in_total(&self) -> f32 {
        self.inn.iter().sum()
    }
    pub fn wire_out(&self) -> f32 {
        self.out_total() + self.frames_out * WIRE_EXTRA
    }
    pub fn wire_in(&self) -> f32 {
        self.in_total() + self.frames_in * WIRE_EXTRA
    }
    /// One line for /mpdebug and the bot's log.
    pub fn line(&self, slot: u8, path: &str) -> String {
        let k = |b: f32| b / 1000.0;
        format!(
            "#{slot} {path}: out {:.1} KB/s (player {:.1}, world {:.1}, other {:.1}; about {:.1} on the wire), in {:.1} KB/s (player {:.1}, world {:.1}, other {:.1}; about {:.1})",
            k(self.out_total()),
            k(self.out[0]),
            k(self.out[1]),
            k(self.out[2]),
            k(self.wire_out()),
            k(self.in_total()),
            k(self.inn[0]),
            k(self.inn[1]),
            k(self.inn[2]),
            k(self.wire_in())
        )
    }
}

/// Which count a message goes to: player states, the mirrored world, the rest.
fn kind(msg: &Msg) -> usize {
    match msg {
        Msg::State(_) | Msg::States(_) => 0,
        Msg::Mirror(_) | Msg::MirrorAck { .. } => 1,
        _ => 2,
    }
}

/// Bytes and frames counted per link since the last reading.
#[derive(Debug, Default)]
struct Counts {
    out: [u64; 3],
    inn: [u64; 3],
    frames_out: u64,
    frames_in: u64,
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// A state as it may reach the game. The vehicle, outfit and weapon each cost the receiving game a
/// spawn or a slow change of its puppet, so a player switching them on every state (20 a second)
/// would have every other game spawn and delete all the time: changes beyond `changes` keep the
/// last values. An aim point far from the player is dropped.
pub fn tame(prev: Option<&PlayerState>, mut s: PlayerState, changes: &mut Bucket, now: Instant) -> PlayerState {
    if s.aim != 0 && dist(s.aim_at, s.pos) > AIM_RANGE {
        s.aim = 0;
        s.aim_at = [0.0; 3];
    }
    if let Some(p) = prev
        && (p.vehicle != s.vehicle || p.outfit != s.outfit || p.weapon != s.weapon)
        && !changes.take(now)
    {
        s.vehicle = p.vehicle;
        s.outfit = p.outfit;
        s.weapon = p.weapon;
    }
    s
}

/// A token bucket (rate limits per peer).
#[derive(Debug)]
pub struct Bucket {
    tokens: f64,
    rate: f64,
    burst: f64,
    at: Instant,
}

impl Bucket {
    pub fn new(rate: f64, burst: f64, now: Instant) -> Self {
        Bucket { tokens: burst, rate, burst, at: now }
    }
    pub fn take(&mut self, now: Instant) -> bool {
        let dt = now.saturating_duration_since(self.at).as_secs_f64();
        self.at = now;
        self.tokens = (self.tokens + dt * self.rate).min(self.burst);
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            true
        } else {
            false
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Host,
    Joiner,
}

#[derive(Clone, Debug)]
pub struct Timing {
    pub hello_every: Duration,
    pub join_every: Duration,
    /// A joiner gives up when no host answers in this long.
    pub no_host: Duration,
    /// Nothing from the host (joiner) or a joiner (host) for this long: gone.
    pub silence: Duration,
    pub state_every: Duration,
    /// Host: a connection that is not in the party this long after it came (or after it left
    /// the party) is closed. It holds one of the places a joiner needs to get in.
    pub join_within: Duration,
}

impl Default for Timing {
    fn default() -> Self {
        Timing { hello_every: Duration::from_secs(2), join_every: Duration::from_secs(1), no_host: Duration::from_secs(30), silence: Duration::from_secs(8), state_every: Duration::from_millis(50), join_within: Duration::from_secs(20) }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Joiner: the host took us in. Host: the room is open. `slot` is ours.
    Ready { slot: u8 },
    Joined(Roster),
    Left { slot: u8, name: String },
    Chat { slot: u8, name: String, text: String },
    Skin { slot: u8, model: String },
    Anim { slot: u8, name: String },
    State { slot: u8, state: PlayerState },
    World { hour: u8, minute: u8, second: u8, weather: u32 },
    /// The host's clock (ms) of the snapshot, and a part of it.
    Peds(u32, Vec<EntPed>),
    Vehs(u32, Vec<EntVeh>),
    /// The mirrored entities in our interest now: any other mirror goes.
    Interest { peds: u64, vehs: u32 },
    Request { slot: u8, req: Request },
    /// A joiner made a car in its own world: the host must make it too.
    ShareCar { slot: u8, id: u16, model: u64, pos: [f32; 3], heading: f32 },
    /// A shared car is gone from its owner's world.
    UnshareCar { slot: u8, id: u16 },
    /// Host: the host's copy of our shared car is gone (destroyed), so ours goes too.
    SharedCarGone { id: u16 },
    /// A player's look changed (sizes and clothes).
    Look { slot: u8, look: String },
    /// Someone hit our puppet in their world: our player takes `amount`.
    Hurt { by: u8, amount: u16, weapon: u32 },
    /// A dev link text for us (or everyone) from `dev.from`, whose name is `name`. Data only.
    Dev { name: String, dev: Dev },
    /// Not fatal (a refused frame, a second host): for the log.
    Note(String),
    /// Not fatal, but the player should read it (someone with another version tried to join).
    Notice(String),
    /// The session is over.
    Closed(String),
}

#[derive(Debug)]
struct Peer {
    /// The sender's (session, last reliable counter, last unreliable counter), the session fixed
    /// by its first good frame.
    seen: Option<(u32, u64, u64)>,
    /// Host: kicked, so a new Join on this connection is refused.
    kicked: bool,
    /// A frame in another protocol version was already reported for this peer.
    odd_version: bool,
    /// Host: since when it is here without being in the party, and whether the link was already
    /// told to close its connection.
    idle_since: Instant,
    closing: bool,
    cars: Bucket,
    /// In the roster (host: after Join; joiner: from the host's roster).
    info: Option<Roster>,
    heard: Instant,
    state: Option<PlayerState>,
    chat: Bucket,
    misc: Bucket,
    states: Bucket,
    hits: Bucket,
    /// Automatic shared cars: a trainer spawn costs a spawn in the host's world.
    shares: Bucket,
    /// Changes of vehicle, outfit or weapon (each costs the others a spawn or a slow change).
    changes: Bucket,
    /// Skin changes (each respawns the puppet in every other game).
    skins: Bucket,
    /// Lines for the log about this peer (refused frames): a flood of bad frames is not a flood
    /// of log lines.
    notes: Bucket,
    /// Dev link messages from this player (5 a second, 10 at once; the excess is dropped).
    dev: Bucket,
    /// Host: the player's last look, for newcomers.
    look: Option<String>,
}

impl Peer {
    fn new(now: Instant) -> Self {
        Peer { seen: None, info: None, heard: now, state: None, chat: Bucket::new(1.0, 5.0, now), misc: Bucket::new(2.0, 4.0, now), states: Bucket::new(40.0, 60.0, now), hits: Bucket::new(15.0, 30.0, now), shares: Bucket::new(1.0, 3.0, now), look: None, kicked: false, odd_version: false, idle_since: now, closing: false, cars: Bucket::new(0.2, 2.0, now), changes: Bucket::new(1.0, 4.0, now), skins: Bucket::new(0.2, 3.0, now), notes: Bucket::new(0.2, 5.0, now), dev: Bucket::new(DEV_RATE, DEV_BURST, now) }
    }
}

pub struct Session {
    keys: Keys,
    pub role: Role,
    pub timing: Timing,
    name: String,
    model: String,
    me: Option<u8>,
    host: Option<u8>,
    ready: bool,
    closed: bool,
    sid: u32,
    /// The protocol version we write and accept (ours, except in the version mismatch tests).
    version: u8,
    counter: u64,
    /// The counter of frames sent unreliably (its own space, see proto::UNRELIABLE).
    ucounter: u64,
    /// Relay slots present, with what we know of them.
    peers: BTreeMap<u8, Peer>,
    own: Option<PlayerState>,
    own_look: Option<String>,
    started: Instant,
    last_hello: Option<Instant>,
    last_states: Instant,
    /// Frames that failed to open or parse.
    pub refused: u32,
    /// Dev link messages over a sender's rate (5 a second), dropped.
    pub dev_dropped: u32,
    /// Host: a hello of another version was already reported.
    told_old: bool,
    /// The hosting's instance number: ours (host), the host's from its hello (joiner, 0 before).
    instance: u64,
    /// Frames for the link: (reliable, `[to][sealed]`).
    out: Vec<(bool, Vec<u8>)>,
    events: Vec<Event>,
    /// Host: slots dropped for silence whose connections the link should close.
    gone: Vec<u8>,
    /// Host: each joiner's side of the mirrored world.
    views: BTreeMap<u8, View>,
    /// Host: mirror rates and budget, and what the link says of each joiner.
    pub mirror: MirrorConfig,
    links: BTreeMap<u8, LinkInfo>,
    /// Host: the link quality rule per joiner (poor or not, with hysteresis).
    quality: BTreeMap<u8, Quality>,
    /// Bytes per link and kind: counted since `counted_at`, and the rates of the last second.
    counts: BTreeMap<u8, Counts>,
    counted_at: Instant,
    rates: BTreeMap<u8, Rates>,
    /// Joiner: the mirrored world between frames, and when we last acknowledged frames.
    inbound: Inbound,
    last_ack: Option<Instant>,
}

/// Movement and the mirrored world are sent again all the time: a lost one is not worth waiting
/// for, so they travel as datagrams when the link has them.
fn reliable(msg: &Msg) -> bool {
    !matches!(msg, Msg::State(_) | Msg::States(_) | Msg::Mirror(_) | Msg::MirrorAck { .. })
}

/// Cleans a name for the roster: printable, trimmed, at most MAX_NAME bytes.
pub fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    // never like a command, or like the plugin's own lines
    let mut s = s.trim().trim_start_matches(['/', '!', '.']).trim();
    while s.get(..4).is_some_and(|p| p.eq_ignore_ascii_case("[mp]")) {
        s = s[4..].trim_start();
    }
    let mut end = s.len().min(MAX_NAME);
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    let s = s[..end].trim();
    if s.is_empty() || !text_ok(s) { "Player".into() } else { s.into() }
}

impl Session {
    pub fn new(keys: Keys, role: Role, name: &str, model: &str, now: Instant) -> Self {
        let model = if ident_ok(model) && model.len() <= MAX_MODEL { model.to_string() } else { crate::DEFAULT_MODEL.to_string() };
        Session {
            keys,
            role,
            timing: Timing::default(),
            name: clean_name(name),
            model,
            me: None,
            host: None,
            ready: false,
            closed: false,
            sid: random_u32(),
            version: VERSION,
            counter: 0,
            ucounter: 0,
            peers: BTreeMap::new(),
            own: None,
            own_look: None,
            started: now,
            last_hello: None,
            last_states: now,
            refused: 0,
            dev_dropped: 0,
            told_old: false,
            instance: if role == Role::Host { crate::crypto::random_u64() } else { 0 },
            out: Vec::new(),
            events: Vec::new(),
            gone: Vec::new(),
            views: BTreeMap::new(),
            mirror: MirrorConfig::default(),
            links: BTreeMap::new(),
            quality: BTreeMap::new(),
            counts: BTreeMap::new(),
            counted_at: now,
            rates: BTreeMap::new(),
            inbound: Inbound::default(),
            last_ack: None,
        }
    }

    pub fn room(&self) -> String {
        self.keys.room()
    }
    /// Tests: this session plays a player whose build has another protocol number.
    #[doc(hidden)]
    pub fn pretend_version(&mut self, v: u8) {
        self.version = v;
    }
    /// The instance number of the hosting we are in (0: no host heard yet).
    pub fn instance(&self) -> u64 {
        self.instance
    }
    pub fn me(&self) -> Option<u8> {
        self.me
    }
    pub fn is_ready(&self) -> bool {
        self.ready
    }
    pub fn is_closed(&self) -> bool {
        self.closed
    }
    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Everyone in the world (us included), slot order.
    pub fn roster(&self) -> Vec<Roster> {
        let mut v: Vec<Roster> = self.peers.values().filter_map(|p| p.info.clone()).collect();
        if let Some(me) = self.me.filter(|_| self.ready) {
            v.push(Roster { slot: me, name: self.name.clone(), model: self.model.clone() });
        }
        v.sort_by_key(|r| r.slot);
        v
    }

    /// Frames for the link: (reliable, `[to][sealed]`).
    pub fn take_out(&mut self) -> Vec<(bool, Vec<u8>)> {
        std::mem::take(&mut self.out)
    }
    /// Host: the slots whose connections the link should close, since the last call: dropped for
    /// silence, another version, or never in the party.
    pub fn take_gone(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.gone)
    }
    pub fn take_events(&mut self) -> Vec<Event> {
        std::mem::take(&mut self.events)
    }

    fn send(&mut self, to: u8, msg: Msg) {
        if self.closed {
            return;
        }
        let rel = reliable(&msg);
        let k = kind(&msg);
        let counter = if rel {
            self.counter += 1;
            self.counter
        } else {
            self.ucounter += 1;
            self.ucounter | UNRELIABLE
        };
        let plain = encode_as(&Envelope { session: self.sid, counter, msg }, self.version);
        let mut f = Vec::with_capacity(plain.len() + 64);
        f.push(to);
        f.extend_from_slice(&self.keys.seal(&plain));
        // counted per link it goes down: a broadcast goes to every connection
        let n = (f.len() - 1) as u64;
        let to_whom: Vec<u8> = if to == BROADCAST { self.peers.keys().copied().collect() } else { vec![to] };
        for s in to_whom {
            let c = self.counts.entry(s).or_default();
            c.out[k] += n;
            c.frames_out += 1;
        }
        self.out.push((rel, f));
    }

    fn close(&mut self, why: &str) {
        if !self.closed {
            self.closed = true;
            self.events.push(Event::Closed(why.into()));
        }
    }

    fn joined(&self) -> impl Iterator<Item = u8> + '_ {
        self.peers.iter().filter(|p| p.1.info.is_some()).map(|p| *p.0)
    }

    /// Host: `name`, or `name (2)`... when someone in the world already has it (two players
    /// called "Player" would be told apart by nothing in the chat and the list).
    fn free_name(&self, name: &str) -> String {
        let taken = |n: &str| self.name.eq_ignore_ascii_case(n) || self.peers.values().any(|p| p.info.as_ref().is_some_and(|r| r.name.eq_ignore_ascii_case(n)));
        if !taken(name) {
            return name.to_string();
        }
        (2..=MAX_PLAYERS + 1)
            .map(|i| {
                let tail = format!(" ({i})");
                let mut end = name.len().min(MAX_NAME - tail.len());
                while !name.is_char_boundary(end) {
                    end -= 1;
                }
                format!("{}{tail}", &name[..end])
            })
            .find(|n| !taken(n))
            .unwrap_or_else(|| name.to_string())
    }

    fn name_of(&self, slot: u8) -> String {
        if Some(slot) == self.me {
            return self.name.clone();
        }
        self.peers.get(&slot).and_then(|p| p.info.as_ref()).map_or_else(|| format!("#{slot}"), |r| r.name.clone())
    }

    // ---- what the game sends ----

    /// Our latest state; the joiner sends it at once, the host batches it.
    pub fn set_state(&mut self, s: PlayerState) {
        self.set_state_at(s, Instant::now());
    }

    /// `set_state` on a clock of the caller's (tests that run faster than real time).
    pub fn set_state_at(&mut self, s: PlayerState, now: Instant) {
        self.own = Some(s);
        if self.role == Role::Joiner {
            self.last_states = now;
        }
        if self.role == Role::Joiner
            && self.ready
            && let Some(h) = self.host
        {
            self.send(h, Msg::State(s));
        }
    }

    pub fn chat(&mut self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() || !text_ok(text) {
            return Err("nothing to send".into());
        }
        if !self.ready {
            return Err("not connected".into());
        }
        match (self.role, self.host) {
            (Role::Host, _) => {
                let slot = self.me.unwrap_or(0);
                self.send(BROADCAST, Msg::ChatFrom { slot, text: text.into() });
            }
            (Role::Joiner, Some(h)) => self.send(h, Msg::Chat { text: text.into() }),
            _ => return Err("no host".into()),
        }
        Ok(())
    }

    pub fn set_skin(&mut self, model: &str) -> Result<(), String> {
        if !ident_ok(model) || model.len() > MAX_MODEL {
            return Err("a model id is letters, digits and _".into());
        }
        self.model = model.into();
        if self.ready {
            match (self.role, self.host) {
                (Role::Host, _) => {
                    let slot = self.me.unwrap_or(0);
                    self.send(BROADCAST, Msg::SkinOf { slot, model: model.into() });
                }
                (Role::Joiner, Some(h)) => self.send(h, Msg::Skin { model: model.into() }),
                _ => {}
            }
        }
        Ok(())
    }

    pub fn set_anim(&mut self, name: &str) -> Result<(), String> {
        if !crate::proto::anim_ok(name) || name.len() > MAX_ANIM {
            return Err("an action name is letters, digits and _, with a variant after : (twerk:3)".into());
        }
        match (self.role, self.host) {
            (Role::Host, _) if self.ready => {
                let slot = self.me.unwrap_or(0);
                self.send(BROADCAST, Msg::AnimOf { slot, name: name.into() });
            }
            (Role::Joiner, Some(h)) if self.ready => self.send(h, Msg::Anim { name: name.into() }),
            _ => return Err("not connected".into()),
        }
        Ok(())
    }

    /// Host: the clock and weather, to everyone.
    pub fn send_world(&mut self, hour: u8, minute: u8, second: u8, weather: u32) {
        if self.role == Role::Host && self.ready && hour < 24 && minute < 60 && second < 60 {
            self.send(BROADCAST, Msg::World { hour, minute, second, weather });
        }
    }

    /// Host: the mirrored ambient world as it was at `t` (our clock, ms). Each joiner gets what is
    /// in its interest (mirror.rs), in frames that each fit a datagram, and the mask of it.
    pub fn send_entities(&mut self, t: u32, peds: &[EntPed], vehs: &[EntVeh]) {
        if self.role != Role::Host || !self.ready {
            return;
        }
        let peds = &peds[..peds.len().min(MAX_PEDS)];
        let vehs = &vehs[..vehs.len().min(MAX_VEHS)];
        let joiners: Vec<(u8, [f32; 3])> = self.peers.iter().filter(|p| p.1.info.is_some()).filter_map(|(s, p)| Some((*s, p.state?.pos))).collect();
        self.views.retain(|s, _| joiners.iter().any(|j| j.0 == *s));
        for (slot, at) in joiners {
            // A car a joiner made is already in its own world. Do not mirror the host's copy back
            // to it: that would be two cars in the same place. Every other joiner gets it.
            let visible: Vec<EntVeh> = vehs.iter().copied().filter(|v| v.owner != Some(slot)).collect();
            let (rate, budget) = (self.mirror_rate_of(slot), self.mirror.budget);
            for f in self.views.entry(slot).or_default().plan(t, at, peds, &visible, rate, budget) {
                self.send(slot, Msg::Mirror(f));
            }
        }
    }

    /// What the link says of each peer now (relayed, round trip, loss): the host lowers the mirror
    /// rate on relayed and poor links.
    pub fn set_links(&mut self, links: BTreeMap<u8, LinkInfo>) {
        self.set_links_at(links, Instant::now());
    }

    /// `set_links` on a clock of the caller's. The rule sees each link as `MirrorConfig::seen`
    /// makes it (the test settings `sim_link_loss`, `sim_link_rtt` on top of the measurement).
    pub fn set_links_at(&mut self, links: BTreeMap<u8, LinkInfo>, now: Instant) {
        self.links = links.into_iter().map(|(s, l)| (s, self.mirror.seen(l))).collect();
        self.quality.retain(|s, _| self.links.contains_key(s));
        for (s, l) in &self.links {
            self.quality.entry(*s).or_default().update(l, now);
        }
    }

    /// A peer's link as the rate rule sees it: relayed or not, round trip, loss.
    pub fn link_of(&self, slot: u8) -> Option<LinkInfo> {
        self.links.get(&slot).copied()
    }

    /// Our own latest state.
    pub fn own(&self) -> Option<PlayerState> {
        self.own
    }

    /// Bytes a second per link over the last second (sealed frames, by kind).
    pub fn bandwidth(&self) -> &BTreeMap<u8, Rates> {
        &self.rates
    }

    fn count_in(&mut self, from: u8, k: usize, n: usize) {
        let c = self.counts.entry(from).or_default();
        c.inn[k] += n as u64;
        c.frames_in += 1;
    }

    /// The mirror rate a joiner gets now (samples a second near it).
    pub fn mirror_rate_of(&self, slot: u8) -> f32 {
        self.mirror.rate(self.quality.get(&slot).is_some_and(|q| q.poor))
    }

    /// Host: removes a player (they are told why and leave; their frames are ignored).
    pub fn kick(&mut self, slot: u8) -> bool {
        if self.role != Role::Host || !self.peers.get(&slot).is_some_and(|p| p.info.is_some()) {
            return false;
        }
        self.send(slot, Msg::Refused { why: "kicked by the host".into() });
        self.drop_peer(slot, true);
        if let Some(p) = self.peers.get_mut(&slot) {
            p.kicked = true;
        }
        true
    }

    /// The slot of a player by name (case ignored).
    pub fn slot_of(&self, name: &str) -> Option<u8> {
        self.peers.iter().find(|(_, p)| p.info.as_ref().is_some_and(|r| r.name.eq_ignore_ascii_case(name.trim()))).map(|(s, _)| *s)
    }

    /// Our look (sizes and clothes); sent now and to everyone who joins later.
    pub fn set_look(&mut self, look: &str) {
        if !look_ok(look) || self.own_look.as_deref() == Some(look) {
            return;
        }
        self.own_look = Some(look.to_string());
        if !self.ready {
            return;
        }
        match (self.role, self.host) {
            (Role::Host, _) => {
                let slot = self.me.unwrap_or(0);
                self.send(BROADCAST, Msg::LookOf { slot, look: look.to_string() });
            }
            (Role::Joiner, Some(h)) => self.send(h, Msg::Look { look: look.to_string() }),
            _ => {}
        }
    }

    /// We hit `target`'s puppet in our world. The host passes it on to that player (or takes it).
    pub fn report_hit(&mut self, target: u8, amount: u16, weapon: u32) {
        if !self.ready || amount == 0 || Some(target) == self.me {
            return;
        }
        let amount = amount.min(MAX_HIT);
        match (self.role, self.host) {
            (Role::Host, _) => {
                let by = self.me.unwrap_or(0);
                self.send(target, Msg::HitYou { by, amount, weapon });
            }
            (Role::Joiner, Some(h)) => self.send(h, Msg::Hit { target, amount, weapon }),
            _ => {}
        }
    }

    /// Host: tell a joiner that its shared car is gone in the host's world.
    pub fn shared_car_gone(&mut self, slot: u8, id: u16) {
        if self.role == Role::Host && self.ready {
            self.send(slot, Msg::SharedCarGone { id });
        }
    }

    /// Joiner: ask the host for something.
    pub fn request(&mut self, req: Request) {
        if let (Role::Joiner, Some(h), true) = (self.role, self.host, self.ready) {
            self.send(h, Msg::Request(req));
        }
    }

    pub fn leave(&mut self) {
        if self.ready {
            self.send(BROADCAST, Msg::Bye);
        }
        self.close("you left");
    }

    /// Timers: hellos, join retries, state batches, timeouts.
    pub fn tick(&mut self, now: Instant) {
        let dt = now.saturating_duration_since(self.counted_at).as_secs_f32();
        if dt >= 1.0 {
            self.counted_at = now;
            let peers: Vec<u8> = self.peers.keys().copied().collect();
            self.rates = peers
                .into_iter()
                .map(|s| {
                    let c = self.counts.remove(&s).unwrap_or_default();
                    let r = |v: u64| v as f32 / dt;
                    (s, Rates { out: c.out.map(r), inn: c.inn.map(r), frames_out: r(c.frames_out), frames_in: r(c.frames_in) })
                })
                .collect();
            self.counts.clear();
        }
        if self.closed || self.me.is_none() {
            if !self.closed && now.duration_since(self.started) > self.timing.no_host {
                self.close("could not reach a host with that pass");
            }
            return;
        }
        match self.role {
            Role::Host => {
                if self.last_hello.is_none_or(|t| now.duration_since(t) >= self.timing.hello_every) {
                    self.last_hello = Some(now);
                    let (name, model) = (self.name.clone(), self.model.clone());
                    let instance = self.instance;
                    self.send(BROADCAST, Msg::HostHello { name, model, instance });
                }
                if now.duration_since(self.last_states) >= self.timing.state_every {
                    self.last_states = now;
                    let mut v: Vec<(u8, PlayerState)> = self.peers.iter().filter(|p| p.1.info.is_some()).filter_map(|(s, p)| p.state.map(|st| (*s, st))).collect();
                    if let (Some(me), Some(st)) = (self.me, self.own) {
                        v.push((me, st));
                    }
                    if !v.is_empty() && self.joined().next().is_some() {
                        self.send(BROADCAST, Msg::States(v));
                    }
                }
                let silent: Vec<u8> = self.peers.iter().filter(|p| p.1.info.is_some() && now.duration_since(p.1.heard) > self.timing.silence).map(|p| *p.0).collect();
                for s in silent {
                    // told in case it is still there (it can join again), then its connection
                    // goes, so a crashed game does not hold its place in the party
                    self.send(s, Msg::Refused { why: "timed out (nothing heard from you for a while)".into() });
                    self.drop_peer(s, true);
                    self.gone.push(s);
                    if let Some(p) = self.peers.get_mut(&s) {
                        p.closing = true;
                    }
                }
                // connected but not in the party for too long (it never asked to join, it left
                // and stayed, a build that cannot talk to us): each holds one of the places a
                // joiner needs, and enough of them would have everyone told "the party is full"
                let limit = self.timing.join_within;
                for (s, p) in self.peers.iter_mut() {
                    if p.info.is_none() && !p.closing && now.duration_since(p.idle_since) > limit {
                        p.closing = true;
                        self.gone.push(*s);
                    }
                }
            }
            Role::Joiner => {
                if !self.ready {
                    if now.duration_since(self.started) > self.timing.no_host {
                        self.close("no host answered with that pass");
                        return;
                    }
                    if let Some(h) = self.host
                        && self.last_hello.is_none_or(|t| now.duration_since(t) >= self.timing.join_every)
                    {
                        self.last_hello = Some(now);
                        let (name, model) = (self.name.clone(), self.model.clone());
                        self.send(h, Msg::Join { name, model });
                    }
                } else if self.host.and_then(|h| self.peers.get(&h)).is_none_or(|p| now.duration_since(p.heard) > self.timing.silence) {
                    self.close("the host went quiet");
                } else if let Some(h) = self.host
                    && self.last_ack.is_none_or(|t| now.duration_since(t) >= ACK_EVERY)
                    && let Some((seq, bits)) = self.inbound.ack()
                {
                    // the mirror frames we got, so the host sends only what we lack
                    self.last_ack = Some(now);
                    self.send(h, Msg::MirrorAck { seq, bits });
                } else if let Some(h) = self.host
                    && now.duration_since(self.last_states) >= KEEPALIVE
                {
                    // quiet for a second (a stalled game, no state yet): the host must not take
                    // us for gone. Our last state again, or a repeated Join (answered with the roster).
                    self.last_states = now;
                    let msg = match self.own {
                        Some(s) => Msg::State(s),
                        None => Msg::Join { name: self.name.clone(), model: self.model.clone() },
                    };
                    self.send(h, msg);
                }
            }
        }
    }

    /// Host: a joiner is gone; tell the others.
    fn drop_peer(&mut self, slot: u8, tell: bool) {
        self.views.remove(&slot);
        let Some(p) = self.peers.get_mut(&slot) else { return };
        p.seen = None;
        p.state = None;
        let Some(info) = p.info.take() else { return };
        // out of the party from its last word on
        p.idle_since = p.heard;
        self.events.push(Event::Left { slot, name: info.name });
        if tell && self.role == Role::Host {
            self.send(BROADCAST, Msg::PeerLeave { slot });
        }
    }

    /// A frame from the relay (`[from][payload]`).
    pub fn on_frame(&mut self, frame: &[u8], now: Instant) {
        if self.closed {
            return;
        }
        let Some((&from, body)) = frame.split_first() else { return };
        if from == CONTROL {
            if let Some(why) = crate::net::closed_reason(frame) {
                self.close(&why);
                return;
            }
            if let [C_NOTE, _, text @ ..] = body {
                let text = String::from_utf8_lossy(text);
                if !text.trim().is_empty() && text_ok(&text) {
                    self.events.push(Event::Notice(text.into_owned()));
                }
                return;
            }
            if let [C_OLD, v] = *body {
                if self.role == Role::Host && !std::mem::replace(&mut self.told_old, true) {
                    let fix = if v > self.version { "update your Altify MP to play with them" } else { "they need to update" };
                    self.events.push(Event::Notice(format!("a player with another Altify MP version tried to join (protocol {v}, yours is {}): {fix}", self.version)));
                }
                return;
            }
            if let [kind, slot] = *body
                && usize::from(slot) < MAX_PLAYERS
            {
                self.on_control(kind, slot, now);
            }
            return;
        }
        if usize::from(from) >= MAX_PLAYERS || Some(from) == self.me || !self.peers.contains_key(&from) {
            return;
        }
        let Some(plain) = self.keys.open(body) else {
            self.refused += 1;
            self.count_in(from, 2, body.len());
            return;
        };
        let env = match decode_as(&plain, self.version) {
            Ok(e) => e,
            Err(Bad(why)) => {
                self.refused += 1;
                self.count_in(from, 2, body.len());
                match version_of(&plain) {
                    Some(v) if v != self.version => self.other_version(from, v),
                    _ => {
                        if self.peers.get_mut(&from).is_some_and(|p| p.notes.take(now)) {
                            self.events.push(Event::Note(format!("refused a frame from #{from}: {why}")));
                        }
                    }
                }
                return;
            }
        };
        self.count_in(from, kind(&env.msg), body.len());
        let Some(p) = self.peers.get_mut(&from) else { return };
        // reliable and unreliable frames count separately: each must rise within its own space
        let (unrel, n) = (env.counter & UNRELIABLE != 0, env.counter & !UNRELIABLE);
        match p.seen {
            Some((sid, rel, un)) if sid != env.session || n <= if unrel { un } else { rel } => {
                // a replay, or a datagram overtaken by a newer one: dropped
                self.refused += u32::from(!unrel || sid != env.session);
                return;
            }
            Some((sid, rel, un)) => p.seen = Some(if unrel { (sid, rel, n) } else { (sid, n, un) }),
            None => p.seen = Some(if unrel { (env.session, 0, n) } else { (env.session, n, 0) }),
        }
        p.heard = now;
        match self.role {
            Role::Host => self.host_msg(from, env.msg, now),
            Role::Joiner => self.joiner_msg(from, env.msg, now),
        }
    }

    /// A frame sealed with our pass but written in another protocol version.
    fn other_version(&mut self, from: u8, v: u8) {
        let who = |newer: bool, a: &str, b: &str| if newer { a.to_string() } else { b.to_string() };
        let ours = self.version;
        match self.role {
            // only the host talks to a joiner: its version is not ours, so this world is closed to us
            Role::Joiner => {
                let fix = who(v > ours, "update your Altify MP", "the host needs to update Altify MP");
                // our hello goes out once all the same: live, the joiner gave up on the host's
                // first frame before it had said anything, so the host was never told
                let (name, model) = (self.name.clone(), self.model.clone());
                self.send(from, Msg::Join { name, model });
                self.close(&format!("version mismatch: the host runs protocol {v}, you run {ours} ({fix})"));
            }
            Role::Host => {
                let Some(p) = self.peers.get_mut(&from) else { return };
                if !std::mem::replace(&mut p.odd_version, true) {
                    let fix = who(v > ours, "update your Altify MP to play with them", "they need to update");
                    self.events.push(Event::Notice(format!("a player with another Altify MP version tried to join (protocol {v}, yours is {ours}): {fix}")));
                }
                // it can never join: its connection goes, so it does not keep a place
                if !std::mem::replace(&mut p.closing, true) {
                    self.gone.push(from);
                }
            }
        }
    }

    fn on_control(&mut self, kind: u8, slot: u8, now: Instant) {
        match kind {
            C_YOU => {
                self.me = Some(slot);
                if self.role == Role::Host {
                    self.ready = true;
                    self.host = Some(slot);
                    self.events.push(Event::Ready { slot });
                }
            }
            C_PRESENT if Some(slot) != self.me => {
                self.peers.insert(slot, Peer::new(now));
            }
            C_FULL => self.close(&format!("the party is full ({PARTY_CAP} players)")),
            C_GONE => {
                if self.role == Role::Joiner && Some(slot) == self.host {
                    self.close("the host left");
                    return;
                }
                self.drop_peer(slot, true);
                self.peers.remove(&slot);
            }
            _ => {}
        }
    }

    fn host_msg(&mut self, from: u8, msg: Msg, now: Instant) {
        let joined = self.peers.get(&from).is_some_and(|p| p.info.is_some());
        let Some(p) = self.peers.get_mut(&from) else { return };
        match msg {
            Msg::Join { .. } if p.kicked => {
                if p.misc.take(now) {
                    self.send(from, Msg::Refused { why: "kicked by the host".into() });
                }
            }
            Msg::Join { name, model } if !joined => {
                if !p.misc.take(now) {
                    return;
                }
                if self.joined().count() + 1 >= PARTY_CAP {
                    self.send(from, Msg::Refused { why: format!("the party is full ({PARTY_CAP} players)") });
                    return;
                }
                let r = Roster { slot: from, name: self.free_name(&clean_name(&name)), model };
                let Some(p) = self.peers.get_mut(&from) else { return };
                p.info = Some(r.clone());
                let roster = self.roster();
                self.send(from, Msg::Welcome { roster });
                self.send(BROADCAST, Msg::PeerJoin(r.clone()));
                // everyone's look so far, ours included
                let looks: Vec<(u8, String)> = self.peers.iter().filter_map(|(s, p)| Some((*s, p.look.clone()?))).chain(self.own_look.clone().map(|l| (self.me.unwrap_or(0), l))).collect();
                for (slot, look) in looks {
                    self.send(from, Msg::LookOf { slot, look });
                }
                self.events.push(Event::Joined(r));
            }
            Msg::Join { .. } => {
                // our welcome was lost or it retried early: send the roster again
                if p.misc.take(now) {
                    let roster = self.roster();
                    self.send(from, Msg::Welcome { roster });
                }
            }
            Msg::Bye if !joined => {}
            _ if !joined => {
                // it thinks it is in, but we dropped it (silent for too long): it is told, so it
                // can join again instead of walking around unseen
                if !p.kicked && p.misc.take(now) {
                    self.send(from, Msg::Refused { why: "timed out (nothing heard from you for a while)".into() });
                }
            }
            Msg::State(s) => {
                if p.states.take(now) {
                    let s = tame(p.state.as_ref(), s, &mut p.changes, now);
                    p.state = Some(s);
                    self.events.push(Event::State { slot: from, state: s });
                }
            }
            Msg::Chat { text } => {
                if p.chat.take(now) {
                    self.events.push(Event::Chat { slot: from, name: self.name_of(from), text: text.clone() });
                    self.send(BROADCAST, Msg::ChatFrom { slot: from, text });
                }
            }
            Msg::Skin { model } => {
                if p.skins.take(now) {
                    if let Some(i) = p.info.as_mut() {
                        i.model = model.clone();
                    }
                    self.events.push(Event::Skin { slot: from, model: model.clone() });
                    self.send(BROADCAST, Msg::SkinOf { slot: from, model });
                }
            }
            Msg::Anim { name } => {
                if p.misc.take(now) {
                    self.events.push(Event::Anim { slot: from, name: name.clone() });
                    self.send(BROADCAST, Msg::AnimOf { slot: from, name });
                }
            }
            Msg::Request(req) => match req {
                // a car at most every few seconds per player (each one costs the host a spawn), and
                // only next to the player asking: nobody drops cars on others across the map
                Request::SpawnCar { pos, .. } => {
                    let near = p.state.is_some_and(|s| dist(s.pos, pos) <= CAR_REACH);
                    if near && p.cars.take(now) {
                        self.events.push(Event::Request { slot: from, req });
                    } else if !near && p.notes.take(now) {
                        self.events.push(Event::Note(format!("#{from} asked for a car away from itself: refused")));
                    }
                }
                // one a second, three at most in a burst: a trainer spawn is rare, and every one
                // is a blocking spawn in the host's world
                Request::ShareCar { id, model, pos, heading } => {
                    let near = p.state.is_some_and(|s| dist(s.pos, pos) <= CAR_REACH);
                    if near && p.shares.take(now) {
                        self.events.push(Event::ShareCar { slot: from, id, model, pos, heading });
                    } else if !near && p.notes.take(now) {
                        self.events.push(Event::Note(format!("#{from} shared a car away from itself: refused")));
                    }
                }
                // A removal is not rate limited: a dropped removal would leave the host's copy
                // on every other screen. It costs the host no spawn.
                Request::UnshareCar { id } => self.events.push(Event::UnshareCar { slot: from, id }),
            },
            Msg::Look { look } => {
                if p.misc.take(now) {
                    p.look = Some(look.clone());
                    self.events.push(Event::Look { slot: from, look: look.clone() });
                    self.send(BROADCAST, Msg::LookOf { slot: from, look });
                }
            }
            Msg::Hit { target, amount, weapon } => {
                if !p.hits.take(now) || target == from {
                    return;
                }
                // only between players near each other: no hits from across the map
                let at = p.state.map(|s| s.pos);
                let target_at = if Some(target) == self.me { self.own.map(|s| s.pos) } else { self.peers.get(&target).and_then(|t| t.state.map(|s| s.pos)) };
                if !at.zip(target_at).is_some_and(|(a, b)| dist(a, b) <= HIT_RANGE) {
                    return;
                }
                if Some(target) == self.me {
                    self.events.push(Event::Hurt { by: from, amount, weapon });
                } else if self.peers.get(&target).is_some_and(|t| t.info.is_some()) {
                    self.send(target, Msg::HitYou { by: from, amount, weapon });
                }
            }
            Msg::MirrorAck { seq, bits } => {
                if p.states.take(now)
                    && let Some(v) = self.views.get_mut(&from)
                {
                    v.ack(seq, bits);
                }
            }
            Msg::Bye => self.drop_peer(from, true),
            Msg::Dev(mut d) => {
                // it comes from whoever's connection it came on, whatever it says
                d.from = from;
                if !p.dev.take(now) {
                    self.dev_dropped += 1;
                    return;
                }
                let me = self.me.unwrap_or(0);
                if d.to == DEV_ALL || d.to == me {
                    self.events.push(Event::Dev { name: self.name_of(from), dev: d.clone() });
                }
                if d.to == DEV_ALL {
                    self.send(BROADCAST, Msg::Dev(d));
                } else if d.to != me && d.to != from && self.peers.get(&d.to).is_some_and(|t| t.info.is_some()) {
                    let to = d.to;
                    self.send(to, Msg::Dev(d));
                }
            }
            Msg::HostHello { .. } => {
                if p.notes.take(now) {
                    self.events.push(Event::Note(format!("#{from} also claims to host this room: ignored")));
                }
            }
            // host-only messages from a joiner
            _ => self.refused += 1,
        }
    }

    fn joiner_msg(&mut self, from: u8, msg: Msg, now: Instant) {
        if let Msg::HostHello { instance, .. } = msg {
            if self.host.is_none() {
                self.host = Some(from);
                self.last_hello = None;
                self.instance = instance;
            }
            return;
        }
        if Some(from) != self.host {
            // joiners never talk to each other
            self.refused += 1;
            return;
        }
        match msg {
            Msg::Welcome { roster } => {
                let Some(me) = self.me else { return };
                for r in roster.into_iter().filter(|r| r.slot != me) {
                    if let Some(p) = self.peers.get_mut(&r.slot)
                        && p.info.is_none()
                    {
                        p.info = Some(r.clone());
                        self.events.push(Event::Joined(r));
                    }
                }
                if !self.ready {
                    self.ready = true;
                    self.events.push(Event::Ready { slot: me });
                    if let (Some(l), Some(h)) = (self.own_look.clone(), self.host) {
                        self.send(h, Msg::Look { look: l });
                    }
                }
            }
            // said plainly, as the link says it when it has no connection left to give
            Msg::Refused { why } if why.starts_with("the party is full") => self.close(&why),
            Msg::Refused { why } => self.close(&format!("the host refused: {why}")),
            Msg::PeerJoin(r) if Some(r.slot) != self.me => {
                if let Some(p) = self.peers.get_mut(&r.slot) {
                    p.info = Some(r.clone());
                    self.events.push(Event::Joined(r));
                }
            }
            Msg::PeerLeave { slot } if Some(slot) != self.me => self.drop_peer(slot, false),
            Msg::ChatFrom { slot, text } if Some(slot) != self.me => {
                let name = self.name_of(slot);
                self.events.push(Event::Chat { slot, name, text });
            }
            Msg::SkinOf { slot, model } if Some(slot) != self.me => {
                let Some(p) = self.peers.get_mut(&slot) else { return };
                if !p.skins.take(now) {
                    return;
                }
                if let Some(i) = p.info.as_mut() {
                    i.model = model.clone();
                }
                self.events.push(Event::Skin { slot, model });
            }
            Msg::AnimOf { slot, name } if Some(slot) != self.me => self.events.push(Event::Anim { slot, name }),
            Msg::States(v) => {
                for (slot, state) in v.into_iter().filter(|s| Some(s.0) != self.me) {
                    if let Some(p) = self.peers.get_mut(&slot).filter(|p| p.info.is_some()) {
                        let state = tame(p.state.as_ref(), state, &mut p.changes, now);
                        p.state = Some(state);
                        self.events.push(Event::State { slot, state });
                    }
                }
            }
            Msg::World { hour, minute, second, weather } => self.events.push(Event::World { hour, minute, second, weather }),
            Msg::HitYou { by, amount, weapon } if by != self.me.unwrap_or(u8::MAX) => {
                // a hit from someone far from us by what we last saw of them is not taken
                let by_at = self.peers.get(&by).and_then(|p| p.state.map(|s| s.pos));
                if by_at.zip(self.own.map(|s| s.pos)).is_none_or(|(a, b)| dist(a, b) <= HIT_RANGE) {
                    self.events.push(Event::Hurt { by, amount, weapon });
                }
            }
            Msg::LookOf { slot, look } if Some(slot) != self.me => self.events.push(Event::Look { slot, look }),
            Msg::Mirror(f) => {
                let (mask, peds, vehs) = self.inbound.take(&f);
                self.events.push(Event::Interest { peds: mask.peds, vehs: mask.vehs });
                if !peds.is_empty() {
                    self.events.push(Event::Peds(f.t, peds));
                }
                if !vehs.is_empty() {
                    self.events.push(Event::Vehs(f.t, vehs));
                }
            }
            Msg::SharedCarGone { id } => self.events.push(Event::SharedCarGone { id }),
            Msg::Bye => self.close("the host closed the world"),
            Msg::Dev(d) => {
                // for us or for everyone, and from a player in the world (the host or one it relays)
                if Some(d.from) == self.me {
                    return; // our own, back from the host's broadcast
                }
                let origin_known = d.from == from || self.peers.get(&d.from).is_some_and(|p| p.info.is_some());
                if (d.to != DEV_ALL && Some(d.to) != self.me) || !origin_known {
                    self.refused += 1;
                    return;
                }
                if !self.peers.get_mut(&d.from).is_some_and(|p| p.dev.take(now)) {
                    self.dev_dropped += 1;
                    return;
                }
                let name = self.name_of(d.from);
                self.events.push(Event::Dev { name, dev: d });
            }
            _ => {}
        }
    }

    /// Sends a dev link text (`DEV_ALL` or a slot). Data for the other side's log, nothing else.
    pub fn dev(&mut self, to: u8, kind: DevKind, id: u16, part: u8, parts: u8, text: &str) -> Result<(), String> {
        if !dev_text_ok(text) || parts == 0 || parts > MAX_DEV_PARTS || part >= parts {
            return Err("not a dev link text".into());
        }
        if !self.ready {
            return Err("not connected".into());
        }
        let Some(me) = self.me else { return Err("not connected".into()) };
        let d = Dev { to, from: me, kind, id, part, parts, text: text.into() };
        match (self.role, self.host) {
            (Role::Host, _) if to == DEV_ALL => self.send(BROADCAST, Msg::Dev(d)),
            (Role::Host, _) if self.peers.get(&to).is_some_and(|p| p.info.is_some()) => self.send(to, Msg::Dev(d)),
            (Role::Host, _) => return Err("no such player".into()),
            (Role::Joiner, Some(h)) => self.send(h, Msg::Dev(d)),
            _ => return Err("no host".into()),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A relay in memory: routes `[to][payload]` between sessions by slot.
    struct Room {
        s: Vec<Session>,
    }

    impl Room {
        fn new(s: Vec<Session>, now: Instant) -> Room {
            let mut r = Room { s };
            for i in 0..r.s.len() {
                r.s[i].on_frame(&[CONTROL, C_YOU, i as u8], now);
                for j in 0..r.s.len() {
                    if j != i {
                        r.s[i].on_frame(&[CONTROL, C_PRESENT, j as u8], now);
                    }
                }
            }
            r
        }
        fn pump(&mut self, now: Instant) {
            for _ in 0..10 {
                let mut moved = false;
                for i in 0..self.s.len() {
                    self.s[i].tick(now);
                    for (_, f) in self.s[i].take_out() {
                        moved = true;
                        for j in 0..self.s.len() {
                            if j != i && (f[0] == BROADCAST || f[0] as usize == j) {
                                let mut g = vec![i as u8];
                                g.extend_from_slice(&f[1..]);
                                self.s[j].on_frame(&g, now);
                            }
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
        }
    }

    fn keys() -> Keys {
        Keys::derive("test pass 123").unwrap()
    }

    #[test]
    fn join_chat_state_and_leave_in_memory() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "Hosty", "jason", t), Session::new(keys(), Role::Joiner, "Joe", "lucia", t)], t);
        room.pump(t);
        let ev = room.s[1].take_events();
        assert!(ev.contains(&Event::Ready { slot: 1 }), "{ev:?}");
        assert!(ev.contains(&Event::Joined(Roster { slot: 0, name: "Hosty".into(), model: "jason".into() })));
        assert!(room.s[0].take_events().iter().any(|e| matches!(e, Event::Joined(r) if r.name == "Joe")));
        assert!(room.s[0].instance() != 0 && room.s[1].instance() == room.s[0].instance(), "the joiner knows which hosting it is in");
        assert_ne!(Session::new(keys(), Role::Host, "Other", "jason", t).instance(), room.s[0].instance(), "another hosting on the same pass");
        room.s[1].chat("hello").unwrap();
        room.s[1].set_state(PlayerState { health: 150, ..PlayerState::default() });
        room.s[0].set_state(PlayerState { health: 99, ..PlayerState::default() });
        room.pump(t + Duration::from_millis(60));
        let host_ev = room.s[0].take_events();
        assert!(host_ev.contains(&Event::Chat { slot: 1, name: "Joe".into(), text: "hello".into() }));
        assert!(host_ev.iter().any(|e| matches!(e, Event::State { slot: 1, state } if state.health == 150)));
        let ev = room.s[1].take_events();
        assert!(ev.iter().any(|e| matches!(e, Event::State { slot: 0, state } if state.health == 99)), "{ev:?}");
        assert!(!ev.iter().any(|e| matches!(e, Event::Chat { .. })), "no echo of our own chat");
        room.s[1].leave();
        room.pump(t + Duration::from_millis(100));
        assert!(room.s[0].take_events().iter().any(|e| matches!(e, Event::Left { slot: 1, .. })));
    }

    fn devs(ev: Vec<Event>) -> Vec<(String, Dev)> {
        ev.into_iter().filter_map(|e| if let Event::Dev { name, dev } = e { Some((name, dev)) } else { None }).collect()
    }

    #[test]
    fn dev_link_texts_are_relayed_addressed_and_owned_by_their_connection() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        // a note from J reaches H and K, not J again
        room.s[1].dev(DEV_ALL, DevKind::Note, 1, 0, 1, "hello\nworld").unwrap();
        room.pump(t);
        let at_h = devs(room.s[0].take_events());
        let at_k = devs(room.s[2].take_events());
        assert_eq!(at_h.len(), 1);
        assert_eq!((at_h[0].0.as_str(), at_h[0].1.from, at_h[0].1.text.as_str()), ("J", 1, "hello\nworld"));
        assert_eq!(at_k, at_h, "relayed as it came");
        assert!(devs(room.s[1].take_events()).is_empty(), "no echo");
        // addressed: K's answer goes to J only, through the host
        room.s[2].dev(1, DevKind::Diag, 9, 0, 2, "part one").unwrap();
        room.pump(t);
        assert!(devs(room.s[0].take_events()).is_empty(), "the host only relays it");
        let at_j = devs(room.s[1].take_events());
        assert_eq!(at_j.len(), 1);
        assert_eq!((at_j[0].1.from, at_j[0].1.to, at_j[0].1.kind, at_j[0].1.id, at_j[0].1.parts), (2, 1, DevKind::Diag, 9, 2));
        // the host to one joiner
        room.s[0].dev(2, DevKind::Build, 0, 0, 1, "Altify MP 0.2.4 protocol 6 dll x").unwrap();
        room.pump(t);
        assert_eq!(devs(room.s[2].take_events()).len(), 1);
        assert!(devs(room.s[1].take_events()).is_empty());
        // a joiner claiming another sender is put right by the host
        room.s[1].counter += 1;
        let forged = Dev { to: DEV_ALL, from: 2, kind: DevKind::Note, id: 1, part: 0, parts: 1, text: "I am K".into() };
        let plain = encode(&Envelope { session: room.s[1].sid, counter: room.s[1].counter, msg: Msg::Dev(forged) });
        let mut g = vec![0u8];
        g.extend_from_slice(&room.s[1].keys.seal(&plain));
        room.s[1].out.push((true, g));
        room.pump(t);
        let at_h = devs(room.s[0].take_events());
        assert_eq!((at_h[0].0.as_str(), at_h[0].1.from), ("J", 1), "the host says who really sent it");
        assert_eq!(devs(room.s[2].take_events())[0].1.from, 1);
        // a bad text or part is refused before it is sent
        assert!(room.s[1].dev(DEV_ALL, DevKind::Note, 1, 0, 1, "bell\x07").is_err());
        assert!(room.s[1].dev(DEV_ALL, DevKind::Note, 1, 1, 1, "x").is_err());
        assert!(room.s[0].dev(7, DevKind::Note, 1, 0, 1, "x").is_err(), "nobody in slot 7");
    }

    #[test]
    fn dev_link_flooding_is_dropped_and_counted_per_sender() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.pump(t);
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        for i in 0..40 {
            room.s[1].dev(DEV_ALL, DevKind::Note, i, 0, 1, "spam").unwrap();
        }
        room.pump(t);
        let got = devs(room.s[0].take_events()).len();
        assert_eq!(got, DEV_BURST as usize, "a burst at once, the rest dropped");
        assert_eq!(room.s[0].dev_dropped, 40 - DEV_BURST as u32);
        // a second later, DEV_RATE more get through
        for i in 0..20 {
            room.s[1].dev(DEV_ALL, DevKind::Note, i, 0, 1, "spam").unwrap();
        }
        room.pump(t + Duration::from_secs(1));
        assert_eq!(devs(room.s[0].take_events()).len(), DEV_RATE as usize);
        // and the host's own flood is held by the joiner the same way
        for i in 0..30 {
            room.s[0].dev(DEV_ALL, DevKind::Note, i, 0, 1, "spam").unwrap();
        }
        room.pump(t + Duration::from_secs(1));
        assert_eq!(devs(room.s[1].take_events()).len(), DEV_BURST as usize);
        assert_eq!(room.s[1].dev_dropped, 30 - DEV_BURST as u32);
    }

    #[test]
    fn replays_and_joiner_forgeries_are_refused() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        // J sends a chat; capture its frame and replay it to the host
        room.s[1].chat("once").unwrap();
        let f = room.s[1].take_out().pop().unwrap().1;
        let mut g = vec![1u8];
        g.extend_from_slice(&f[1..]);
        room.s[0].on_frame(&g, t);
        room.s[0].on_frame(&g, t);
        let chats = room.s[0].take_events().into_iter().filter(|e| matches!(e, Event::Chat { .. })).count();
        assert_eq!(chats, 1, "the replay is dropped");
        // J pretends to be the host towards K: K only listens to the host
        let before = room.s[2].refused;
        room.s[1].counter += 1;
        let plain = encode(&Envelope { session: room.s[1].sid, counter: room.s[1].counter, msg: Msg::ChatFrom { slot: 0, text: "fake".into() } });
        let mut g = vec![1u8];
        g.extend_from_slice(&room.s[1].keys.seal(&plain));
        room.s[2].on_frame(&g, t);
        assert_eq!(room.s[2].refused, before + 1);
        assert!(room.s[2].take_events().is_empty());
    }

    #[test]
    fn a_joiner_without_a_host_gives_up() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.s[0].timing.no_host = Duration::from_secs(5);
        room.pump(t + Duration::from_secs(6));
        assert!(room.s[0].is_closed());
        assert!(matches!(room.s[0].take_events().last(), Some(Event::Closed(w)) if w.contains("no host")));
    }

    #[test]
    fn the_host_can_kick() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "Joe", "jason", t)], t);
        room.pump(t);
        let slot = room.s[0].slot_of("joe").expect("found by name");
        assert!(room.s[0].kick(slot));
        room.pump(t);
        assert!(matches!(room.s[1].take_events().last(), Some(Event::Closed(w)) if w.contains("kicked")));
        assert_eq!(room.s[0].roster().len(), 1);
        assert!(!room.s[1].kick(0), "only the host kicks");
    }

    #[test]
    fn looks_reach_everyone_and_newcomers() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.s[0].set_look("S=7/5;K=1:2");
        room.pump(t);
        assert!(room.s[1].take_events().contains(&Event::Look { slot: 0, look: "S=7/5;K=1:2".into() }), "a newcomer gets the host's look");
        room.s[1].set_look("K=3:4");
        room.pump(t);
        assert!(room.s[0].take_events().contains(&Event::Look { slot: 1, look: "K=3:4".into() }));
        room.s[1].set_look("K=<script>");
        room.pump(t);
        assert!(!room.s[0].take_events().iter().any(|e| matches!(e, Event::Look { .. })), "bad text never sent");
    }

    #[test]
    fn actions_reach_the_other_players() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.pump(t);
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        room.s[0].set_anim("wave").unwrap();
        room.pump(t);
        assert!(room.s[1].take_events().contains(&Event::Anim { slot: 0, name: "wave".into() }));
        room.s[1].set_anim("twerk:2").unwrap();
        room.pump(t);
        assert!(room.s[0].take_events().contains(&Event::Anim { slot: 1, name: "twerk:2".into() }));
    }

    #[test]
    fn empty_cars_reach_the_other_players_and_leave_with_their_owner() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
        for s in &mut room.s {
            s.take_events();
        }
        for s in room.s.iter_mut().skip(1) {
            s.set_state(PlayerState::default());
        }
        room.pump(t + Duration::from_millis(10));
        room.s[1].request(Request::ShareCar { id: 7, model: 0xabc, pos: [2.0, 0.0, 0.0], heading: 0.0 });
        room.pump(t + Duration::from_millis(20));
        assert!(room.s[0].take_events().contains(&Event::ShareCar { slot: 1, id: 7, model: 0xabc, pos: [2.0, 0.0, 0.0], heading: 0.0 }));

        // The host's own empty car, and its copy of J's car. J must not get its own copy back.
        let own = EntVeh { id: 1, model: 0x111, pos: [4.0, 0.0, 0.0], heading: 0.0, owner: None, ..EntVeh::default() };
        let shared = EntVeh { id: 2, model: 0xabc, pos: [2.0, 0.0, 0.0], heading: 0.0, owner: Some(1), ..EntVeh::default() };
        room.s[0].send_entities(0, &[], &[own, shared]);
        room.pump(t + Duration::from_millis(30));
        let k = room.s[2].take_events();
        assert!(k.iter().any(|e| matches!(e, Event::Vehs(_, v) if v.iter().any(|c| c.id == 1))), "K gets the host's empty car: {k:?}");
        assert!(k.iter().any(|e| matches!(e, Event::Vehs(_, v) if v.iter().any(|c| c.id == 2 && c.model == 0xabc && c.pos[0] == 2.0))), "K gets J's car, model and place: {k:?}");
        let j = room.s[1].take_events();
        assert!(j.iter().any(|e| matches!(e, Event::Vehs(_, v) if v.iter().any(|c| c.id == 1))), "J gets the host's car");
        assert!(!j.iter().any(|e| matches!(e, Event::Vehs(_, v) if v.iter().any(|c| c.id == 2))), "J does not get its own copy back: {j:?}");

        // The owner removes its car: the host is told, and can remove its copy.
        room.s[1].request(Request::UnshareCar { id: 7 });
        room.pump(t + Duration::from_millis(40));
        assert!(room.s[0].take_events().contains(&Event::UnshareCar { slot: 1, id: 7 }));
        room.s[0].shared_car_gone(1, 7);
        room.pump(t + Duration::from_millis(50));
        assert!(room.s[1].take_events().contains(&Event::SharedCarGone { id: 7 }), "the owner is told if the host's copy was destroyed");

        // Both cars leave: the next interest names neither, so the games delete them.
        room.s[0].send_entities(4000, &[], &[]);
        room.pump(t + Duration::from_millis(4000));
        let k = room.s[2].take_events();
        let Some(Event::Interest { vehs, .. }) = k.iter().rev().find(|e| matches!(e, Event::Interest { .. })) else { panic!("K: no interest: {k:?}") };
        assert_eq!(vehs & 0b11, 0, "both cars left: {k:?}");
    }

    #[test]
    fn hits_reach_the_player_hit() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
        // everyone near everyone (hits are passed on only between players near each other)
        for s in room.s.iter_mut() {
            s.set_state(PlayerState::default());
        }
        room.pump(t + Duration::from_millis(60));
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        room.s[1].report_hit(2, 40, 9); // J hits K's puppet
        room.s[1].report_hit(0, 10, 0); // J hits the host's puppet
        room.s[0].report_hit(1, 5, 0); // the host hits J's puppet
        room.pump(t);
        assert!(room.s[2].take_events().contains(&Event::Hurt { by: 1, amount: 40, weapon: 9 }));
        assert!(room.s[0].take_events().contains(&Event::Hurt { by: 1, amount: 10, weapon: 0 }));
        assert!(room.s[1].take_events().contains(&Event::Hurt { by: 0, amount: 5, weapon: 0 }));
    }

    #[test]
    fn the_party_is_capped() {
        let t = Instant::now();
        let n = PARTY_CAP + 1;
        let mut s = vec![Session::new(keys(), Role::Host, "H", "jason", t)];
        s.extend((1..n).map(|i| Session::new(keys(), Role::Joiner, &format!("J{i}"), "jason", t)));
        let mut room = Room::new(s, t);
        room.pump(t);
        room.pump(t + Duration::from_secs(1));
        assert_eq!(room.s[0].roster().len(), PARTY_CAP);
        let last = room.s[n - 1].take_events();
        assert!(matches!(last.last(), Some(Event::Closed(w)) if w.contains("party is full")), "{last:?}");
    }

    /// A frame as `from` would send it, in protocol version `v`.
    fn frame_in_version(from: &Session, slot: u8, v: u8, msg: Msg) -> Vec<u8> {
        let mut plain = encode(&Envelope { session: from.sid, counter: from.counter + 100, msg });
        plain[2] = v;
        let mut g = vec![slot];
        g.extend_from_slice(&from.keys.seal(&plain));
        g
    }

    #[test]
    fn another_version_is_named_not_just_refused() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        // the host's hello in a newer version reaches the joiner: it gives up at once and says why
        let f = frame_in_version(&room.s[0], 0, VERSION + 1, Msg::HostHello { name: "H".into(), model: "jason".into(), instance: 1 });
        room.s[1].take_out();
        room.s[1].on_frame(&f, t);
        assert!(room.s[1].is_closed());
        assert_eq!(room.s[1].take_out().len(), 1, "its own hello still goes out, so the host hears of the other version");
        let ev = room.s[1].take_events();
        assert!(matches!(ev.last(), Some(Event::Closed(w)) if w.contains("version mismatch") && w.contains(&format!("protocol {}", VERSION + 1)) && w.contains("update your Altify MP")), "{ev:?}");
        // an older joiner's Join reaches the host: the host is told once, nobody joins, nothing breaks
        let f = frame_in_version(&room.s[1], 1, VERSION - 1, Msg::Join { name: "J".into(), model: "jason".into() });
        room.s[0].on_frame(&f, t);
        room.s[0].on_frame(&f, t);
        let ev = room.s[0].take_events();
        assert_eq!(ev.iter().filter(|e| matches!(e, Event::Notice(w) if w.contains("another Altify MP version") && w.contains("they need to update"))).count(), 1, "{ev:?}");
        assert!(!room.s[0].is_closed());
        assert_eq!(room.s[0].roster().len(), 1);
        assert_eq!(room.s[0].take_gone(), [1], "its connection is to be closed, once: it can never join");
        // an older host: the joiner is told the host must update
        let mut j = Session::new(keys(), Role::Joiner, "J", "jason", t);
        j.on_frame(&[CONTROL, C_YOU, 1], t);
        j.on_frame(&[CONTROL, C_PRESENT, 0], t);
        j.on_frame(&frame_in_version(&room.s[0], 0, VERSION - 1, Msg::HostHello { name: "H".into(), model: "jason".into(), instance: 1 }), t);
        assert!(matches!(j.take_events().last(), Some(Event::Closed(w)) if w.contains("the host needs to update")));
        // the link refused a hello of another version: the host's player is told once
        let mut h = Session::new(keys(), Role::Host, "H", "jason", t);
        h.on_frame(&[CONTROL, C_YOU, 0], t);
        h.take_events();
        h.on_frame(&[CONTROL, C_OLD, 4], t);
        h.on_frame(&[CONTROL, C_OLD, 4], t);
        let ev = h.take_events();
        assert_eq!(ev.len(), 1, "{ev:?}");
        assert!(matches!(&ev[0], Event::Notice(w) if w.contains("protocol 4") && w.contains("they need to update")));
        // a line from our own link (no relay answers): said; an empty or odd one is not
        h.on_frame(&[&[CONTROL, C_NOTE, 0][..], b"no relay answers"].concat(), t);
        h.on_frame(&[CONTROL, C_NOTE, 0], t);
        h.on_frame(&[&[CONTROL, C_NOTE, 0][..], b"a\nb"].concat(), t);
        assert_eq!(h.take_events(), [Event::Notice("no relay answers".into())]);
    }

    #[test]
    fn a_connection_that_is_not_in_the_party_is_closed_after_a_while() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "A", "jason", t), Session::new(keys(), Role::Joiner, "B", "jason", t)], t);
        room.pump(t);
        assert_eq!(room.s[0].roster().len(), 3);
        // a third connection says hello to the link and then nothing to us
        room.s[0].on_frame(&[CONTROL, C_PRESENT, 3], t);
        // B says goodbye but keeps its connection
        room.s[2].leave();
        room.pump(at(1));
        assert_eq!(room.s[0].roster().len(), 2);
        // A keeps playing
        let mut gone = Vec::new();
        for s in 2..=45 {
            room.s[1].set_state(PlayerState::default());
            room.pump(at(s));
            gone.extend(room.s[0].take_gone().into_iter().map(|slot| (slot, s)));
        }
        // 20 s after it came, and 20 s after it left the party: each once, and never the player
        assert_eq!(gone, [(3, 21), (2, 22)], "{gone:?}");
        assert_eq!(room.s[0].roster().len(), 2);
        // a joiner's own side never closes anything
        assert!(room.s[1].take_gone().is_empty());
    }

    #[test]
    fn datagrams_and_reliable_frames_count_apart() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.pump(t);
        room.s[0].take_events();
        let st = |h: u16| PlayerState { health: h, ..PlayerState::default() };
        // three states and a chat leave the joiner; the network delivers state 3, the chat, then
        // the late states 1 and 2
        for h in 1..=3 {
            room.s[1].set_state(st(h));
        }
        room.s[1].chat("still here").unwrap();
        let out = room.s[1].take_out();
        assert_eq!(out.iter().map(|f| f.0).collect::<Vec<_>>(), [false, false, false, true], "states unreliable, chat reliable");
        let frame = |i: usize| {
            let mut g = vec![1u8];
            g.extend_from_slice(&out[i].1[1..]);
            g
        };
        for i in [2, 3, 0, 1] {
            room.s[0].on_frame(&frame(i), t);
        }
        let ev = room.s[0].take_events();
        let states: Vec<u16> = ev.iter().filter_map(|e| if let Event::State { state, .. } = e { Some(state.health) } else { None }).collect();
        assert_eq!(states, [3], "the newest state only: late ones are dropped, not shown out of order");
        assert!(ev.iter().any(|e| matches!(e, Event::Chat { text, .. } if text == "still here")), "a datagram ahead does not block the chat behind it");
        // and a replayed chat is still refused
        let before = room.s[0].refused;
        room.s[0].on_frame(&frame(3), t);
        assert_eq!(room.s[0].refused, before + 1);
    }

    #[test]
    fn a_kicked_player_stays_out_and_names_are_told_apart() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "Player", "jason", t), Session::new(keys(), Role::Joiner, "Player", "jason", t), Session::new(keys(), Role::Joiner, "player", "jason", t)], t);
        room.pump(t);
        let names: Vec<String> = room.s[0].roster().into_iter().map(|r| r.name).collect();
        assert_eq!(names, ["Player", "Player (2)", "player (3)"]);
        assert!(room.s[0].kick(1));
        room.pump(t);
        assert!(room.s[1].is_closed());
        // the same connection asks again (a changed client): refused, not let back in
        let mut again = Session::new(keys(), Role::Joiner, "Back", "jason", t);
        again.on_frame(&[CONTROL, C_YOU, 1], t);
        again.on_frame(&[CONTROL, C_PRESENT, 0], t);
        room.s[1] = again;
        // a new session id on the old slot is not accepted either: the host fixed it at the first frame
        room.pump(t + Duration::from_secs(3));
        room.pump(t + Duration::from_secs(5));
        assert_eq!(room.s[0].roster().len(), 2, "{:?}", room.s[0].roster());
    }

    #[test]
    fn garbage_frames_never_panic_a_session() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.pump(t);
        let mut x = 0x2545_f491_4f6c_dd1du64;
        let mut rnd = || {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x
        };
        for i in 0..5_000 {
            let n = (rnd() % 120) as usize;
            let mut f: Vec<u8> = (0..n).map(|_| rnd() as u8).collect();
            if !f.is_empty() && i % 3 == 0 {
                f[0] = [0, 1, CONTROL, BROADCAST, 15, 16][(rnd() % 6) as usize];
            }
            // a control frame with a made-up kind or slot, or a closed-reason frame, included
            if i % 50 != 0 || f.first() != Some(&CONTROL) || f.get(1) != Some(&crate::net::C_CLOSED) {
                for s in room.s.iter_mut() {
                    if f.first() == Some(&CONTROL) && f.get(1) == Some(&crate::net::C_CLOSED) {
                        continue;
                    }
                    s.on_frame(&f, t);
                }
            }
        }
        // sealed with the pass but nonsense inside: refused and counted
        let before = room.s[0].refused;
        let mut g = vec![1u8];
        g.extend_from_slice(&keys().seal(b"AM\x03 not a message at all"));
        room.s[0].on_frame(&g, t);
        assert_eq!(room.s[0].refused, before + 1);
        assert!(!room.s[0].is_closed());
    }

    #[test]
    fn a_player_dropped_for_silence_is_told_when_it_speaks_again() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t)], t);
        room.pump(t);
        // the joiner's link stalls: the host hears nothing for longer than the silence limit
        let later = t + Duration::from_secs(20);
        room.s[0].tick(later);
        assert!(room.s[0].take_events().iter().any(|e| matches!(e, Event::Left { slot: 1, .. })));
        room.s[0].take_out();
        // the joiner comes back with a state, as if nothing happened
        room.s[1].set_state(PlayerState::default());
        for (_, f) in room.s[1].take_out() {
            let mut g = vec![1u8];
            g.extend_from_slice(&f[1..]);
            room.s[0].on_frame(&g, later);
        }
        for (_, f) in room.s[0].take_out() {
            let mut g = vec![0u8];
            g.extend_from_slice(&f[1..]);
            room.s[1].on_frame(&g, later);
        }
        assert!(matches!(room.s[1].take_events().last(), Some(Event::Closed(w)) if w.contains("timed out")), "told, so it can rejoin");
    }

    #[test]
    fn bucket_limits_the_rate() {
        let t = Instant::now();
        let mut b = Bucket::new(10.0, 3.0, t);
        assert!((0..3).all(|_| b.take(t)));
        assert!(!b.take(t));
        assert!(b.take(t + Duration::from_millis(120)));
    }

    #[test]
    fn names_are_cleaned() {
        assert_eq!(clean_name("  Bob\u{7}  "), "Bob");
        assert_eq!(clean_name(""), "Player");
        assert_eq!(clean_name(&"é".repeat(30)).len(), 24);
        assert_eq!(clean_name("/host evil"), "host evil", "never like a command");
        assert_eq!(clean_name("[MP] [mp] Bob"), "Bob", "never like the plugin's own lines");
        assert_eq!(clean_name("///"), "Player");
    }

    /// A frame as joiner `i` of the room would send it: a counter that rises, sealed with the pass.
    fn forge(room: &mut Room, i: usize, msg: Msg) -> Vec<u8> {
        let s = &mut room.s[i];
        let unrel = !reliable(&msg);
        let counter = if unrel {
            s.ucounter += 1;
            s.ucounter | UNRELIABLE
        } else {
            s.counter += 1;
            s.counter
        };
        let mut g = vec![i as u8];
        g.extend_from_slice(&s.keys.seal(&encode(&Envelope { session: s.sid, counter, msg })));
        g
    }

    fn at(x: f32) -> PlayerState {
        PlayerState { pos: [x, 0.0, 0.0], ..PlayerState::default() }
    }

    #[test]
    fn a_hostile_joiner_reaches_only_its_own_puppet_and_only_so_often() {
        let t = Instant::now();
        let ms = |n: u64| t + Duration::from_millis(n);
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "Eve", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
        room.s[0].set_state(at(0.0));
        room.s[2].set_state(at(5000.0));
        room.pump(ms(60));
        room.s.iter_mut().for_each(|s| {
            s.take_events();
        });
        // Eve switches cars and clothes on every state: the others' games see a change a second
        let mut seen = Vec::new();
        for i in 0..100u64 {
            let s = PlayerState { vehicle: 1 + i % 2, outfit: i as u32, aim: 2, aim_at: [3000.0, 0.0, 0.0], ..at(10.0) };
            let f = forge(&mut room, 1, Msg::State(s));
            room.s[0].on_frame(&f, ms(100 + i * 50));
            seen.extend(room.s[0].take_events().into_iter().filter_map(|e| if let Event::State { slot: 1, state } = e { Some(state) } else { None }));
        }
        let changes = seen.windows(2).filter(|w| w[0].vehicle != w[1].vehicle || w[0].outfit != w[1].outfit).count();
        assert!(seen.len() >= 90 && changes <= 4 + 5 + 1, "{} states, {changes} changes in 5 s", seen.len());
        assert!(seen.iter().all(|s| s.aim == 0 && s.aim_at == [0.0; 3]), "an aim across the map is dropped");
        // what the host passes on is the tamed state
        room.pump(ms(5200));
        assert!(room.s[2].take_events().iter().all(|e| !matches!(e, Event::State { slot: 1, state } if state.aim != 0)));
        // a car dropped on someone else, far from Eve: refused; next to Eve: asked for
        let far = forge(&mut room, 1, Msg::Request(Request::SpawnCar { model: 1, pos: [5000.0, 0.0, 0.0], heading: 0.0 }));
        let near = forge(&mut room, 1, Msg::Request(Request::SpawnCar { model: 1, pos: [12.0, 0.0, 0.0], heading: 0.0 }));
        room.s[0].on_frame(&far, ms(5300));
        room.s[0].on_frame(&near, ms(5300));
        let reqs: Vec<Request> = room.s[0].take_events().into_iter().filter_map(|e| if let Event::Request { slot: 1, req } = e { Some(req) } else { None }).collect();
        assert_eq!(reqs, [Request::SpawnCar { model: 1, pos: [12.0, 0.0, 0.0], heading: 0.0 }]);
        // hits: K is 5 km away, the host 10 m
        let f = forge(&mut room, 1, Msg::Hit { target: 2, amount: 1000, weapon: 0 });
        room.s[0].on_frame(&f, ms(5400));
        let f = forge(&mut room, 1, Msg::Hit { target: 0, amount: 50, weapon: 0 });
        room.s[0].on_frame(&f, ms(5400));
        let hurt: Vec<Event> = room.s[0].take_events().into_iter().filter(|e| matches!(e, Event::Hurt { .. })).collect();
        assert_eq!(hurt, [Event::Hurt { by: 1, amount: 50, weapon: 0 }]);
        assert!(!room.s[0].take_out().iter().any(|f| f.0 && f.1[0] == 2), "nothing to K");
        // skins: each respawns a puppet everywhere, a few at most
        let mut skins = 0;
        for i in 0..50u64 {
            let f = forge(&mut room, 1, Msg::Skin { model: format!("m{i}") });
            room.s[0].on_frame(&f, ms(6000 + i * 20));
            skins += room.s[0].take_events().iter().filter(|e| matches!(e, Event::Skin { .. })).count();
        }
        assert!(skins <= 3, "{skins}");
        // garbage sealed with the pass: refused and counted, and the log hears of it a few times only
        let mut notes = 0;
        for i in 0..500u64 {
            let mut g = vec![1u8];
            g.extend_from_slice(&keys().seal(b"AM\x05 not a message"));
            room.s[0].on_frame(&g, ms(7000 + i));
            notes += room.s[0].take_events().iter().filter(|e| matches!(e, Event::Note(_))).count();
        }
        assert!(notes <= 6, "{notes}");
    }

    /// Seven joiners each send as much as the link lets through (net::PEER_RATE, 300 frames a
    /// second) for ten seconds, the worst of every kind: the host's work and what it sends on stay
    /// bounded, whatever they send.
    #[test]
    fn a_full_party_at_the_rate_limit_costs_the_host_a_bounded_amount() {
        let t = Instant::now();
        let mut s = vec![Session::new(keys(), Role::Host, "H", "jason", t)];
        s.extend((1..PARTY_CAP).map(|i| Session::new(keys(), Role::Joiner, &format!("J{i}"), "jason", t)));
        let mut room = Room::new(s, t);
        room.pump(t);
        room.s[0].set_state(PlayerState::default());
        room.s.iter_mut().for_each(|s| {
            s.take_events();
            s.take_out();
        });
        let look = format!("S=7444/5555;K={}", vec!["1a:2"; 96].join(","));
        let (mut out_frames, mut out_bytes, mut events) = (0usize, 0usize, 0usize);
        let clock = Instant::now();
        const SECS: u64 = 10;
        for step in 0..SECS * 300 {
            let now = t + Duration::from_micros(step * 1_000_000 / 300);
            for j in 1..PARTY_CAP {
                let msg = match step % 6 {
                    0 => Msg::Chat { text: "x".repeat(MAX_CHAT) },
                    1 => Msg::Look { look: look.clone() },
                    2 => Msg::Skin { model: format!("m{step}") },
                    3 => Msg::Hit { target: 0, amount: MAX_HIT, weapon: 0 },
                    4 => Msg::Anim { name: "twerk".into() },
                    _ => Msg::State(PlayerState { vehicle: step, ..PlayerState::default() }),
                };
                let f = forge(&mut room, j, msg);
                room.s[0].on_frame(&f, now);
            }
            room.s[0].tick(now);
            events += room.s[0].take_events().len();
            for (_, f) in room.s[0].take_out() {
                // a broadcast goes to every joiner
                let n = if f[0] == BROADCAST { PARTY_CAP - 1 } else { 1 };
                out_frames += n;
                out_bytes += n * f.len();
            }
        }
        let spent = clock.elapsed();
        let (fps, bps) = (out_frames as u64 / SECS, out_bytes as u64 / SECS);
        eprintln!("host under a full party at the limit: {fps} frames and {bps} bytes a second out, {} events a second, {spent:?} for {} frames in", events as u64 / SECS, SECS * 300 * (PARTY_CAP as u64 - 1));
        // per second at most: states 20, hellos, and per joiner 1 chat, 2 looks or anims, 0.2
        // skins, all to the 7 others; hits go to one player
        assert!(fps < 600, "{fps} frames a second out");
        assert!(bps < 400_000, "{bps} bytes a second out");
        assert!(events as u64 / SECS < 1000, "{events} events");
        assert!(spent < Duration::from_secs(20), "21,000 frames took {spent:?}");
    }

    /// The party of the bandwidth numbers: the host and three joiners in one part of town, four
    /// joiners a kilometre away, 64 people (a quarter of them standing) and 32 cars (a fifth parked)
    /// spread over both places. Where everything is at `secs`. `dense`: the worst case instead,
    /// everyone within 10 m of one spot and every person and car moving within 35 m of it.
    fn town(secs: f64, dense: bool) -> (Vec<[f32; 3]>, Vec<EntPed>, Vec<EntVeh>) {
        if dense {
            let players = (0..PARTY_CAP).map(|i| [(i as f32 * 1.3).cos() * 8.0, (i as f32 * 1.3).sin() * 8.0, 30.0]).collect();
            let peds = (0..MAX_PEDS)
                .map(|i| {
                    let (r, a) = (3.0 + (i * 37 % 30) as f32, (secs as f32) * 0.3 + i as f32);
                    EntPed { id: i as u16, model: 0x1000 + i as u64, pos: [r * a.cos(), r * a.sin(), 30.0], heading: (a.to_degrees() + 90.0).rem_euclid(360.0), vel: [-0.3 * r * a.sin(), 0.3 * r * a.cos(), 0.0], mv: Move::Walk }
                })
                .collect();
            let vehs = (0..MAX_VEHS)
                .map(|j| {
                    let (r, a) = (10.0 + (j % 25) as f32, (secs as f32) * 0.8 + j as f32);
                    EntVeh { id: j as u16, model: 0x2000 + j as u64, pos: [r * a.cos(), r * a.sin(), 30.0], heading: (a.to_degrees() + 90.0).rem_euclid(360.0), vel: [-0.8 * r * a.sin(), 0.8 * r * a.cos(), 0.0], driver: NO_DRIVER, colour: [1, 0], owner: None }
                })
                .collect();
            return (players, peds, vehs);
        }
        let players = vec![[0.0, 0.0, 30.0], [5.0, 0.0, 30.0], [60.0, 20.0, 30.0], [-90.0, 40.0, 30.0], [1000.0, 0.0, 30.0], [1010.0, 5.0, 30.0], [960.0, -30.0, 30.0], [1080.0, 60.0, 30.0]];
        let around = |r: f32, a: f32, cx: f32| [cx + r * a.cos(), r * a.sin(), 30.0];
        let peds = (0..MAX_PEDS)
            .map(|i| {
                let cx = if i < 40 { 0.0 } else { 1000.0 };
                let base = around(10.0 + (i * 37 % 130) as f32, i as f32 * 2.4, cx);
                let (pos, vel, heading) = if i % 4 == 0 {
                    (base, [0.0; 3], (i * 40 % 360) as f32)
                } else {
                    let w = 1.4 / 5.0;
                    let a = (secs as f32) * w + i as f32;
                    ([base[0] + 5.0 * a.cos(), base[1] + 5.0 * a.sin(), 30.0], [-1.4 * a.sin(), 1.4 * a.cos(), 0.0], (a.to_degrees() + 180.0).rem_euclid(360.0))
                };
                EntPed { id: i as u16, model: 0x1000 + i as u64, pos, heading, vel, mv: Move::from_speed(vel[0].hypot(vel[1])) }
            })
            .collect();
        let vehs = (0..MAX_VEHS)
            .map(|j| {
                let cx = if j < 20 { 0.0 } else { 1000.0 };
                let r = 30.0 + (j * 23 % 100) as f32;
                let (pos, vel, heading) = if j % 5 == 0 {
                    (around(r, j as f32, cx), [0.0; 3], 90.0)
                } else {
                    let a = (secs as f32) * 12.0 / r + j as f32;
                    (around(r, a, cx), [-12.0 * a.sin(), 12.0 * a.cos(), 0.0], a.to_degrees().rem_euclid(360.0))
                };
                EntVeh { id: j as u16, model: 0x2000 + j as u64, pos, heading, vel, driver: if j < 8 { j as u16 } else { NO_DRIVER }, colour: [0xff00 + j as u32, 0], owner: None }
            })
            .collect();
        (players, peds, vehs)
    }

    /// What the host sends each joiner and hears back over `secs` of play in `town`, in bytes a
    /// second of sealed frames: per joiner (player states to it, mirrored world to it, everything
    /// from it). Mirror frames from the host are lost at `loss` (0..1).
    fn party_traffic(secs: u64, loss: f64, links: &[LinkInfo], dense: bool, budget: u32) -> (Vec<[f64; 3]>, Room) {
        let t = Instant::now();
        let mut s = vec![Session::new(keys(), Role::Host, "H", "jason", t)];
        s.extend((1..PARTY_CAP).map(|i| Session::new(keys(), Role::Joiner, &format!("J{i}"), "jason", t)));
        let mut room = Room::new(s, t);
        room.s[0].set_links(links.iter().enumerate().map(|(i, l)| (i as u8 + 1, *l)).collect());
        room.s[0].mirror.budget = budget;
        room.pump(t);
        let k = keys();
        let mut rng = 0x9e37_79b9_7f4a_7c15u64;
        let mut per = vec![[0f64; 3]; PARTY_CAP];
        let steps = secs * 20;
        for step in 0..steps {
            let now = t + Duration::from_millis(50 * step);
            let (players, peds, vehs) = town(step as f64 * 0.05, dense);
            for (i, p) in players.iter().enumerate() {
                room.s[i].set_state_at(PlayerState { pos: *p, t: (step * 50) as u32, health: 200, outfit: 7, ..PlayerState::default() }, now);
            }
            if step % 2 == 0 {
                room.s[0].send_entities((step * 50) as u32, &peds, &vehs);
            }
            for _ in 0..4 {
                let mut moved = false;
                for i in 0..room.s.len() {
                    room.s[i].tick(now);
                    for (_, f) in room.s[i].take_out() {
                        moved = true;
                        let kind = k.open(&f[1..]).and_then(|p| decode(&p).ok()).map(|e| e.msg);
                        let mirror = matches!(kind, Some(Msg::Mirror(_)));
                        let player = matches!(kind, Some(Msg::States(_)));
                        for j in 0..room.s.len() {
                            if j == i || !(f[0] == BROADCAST || f[0] as usize == j) {
                                continue;
                            }
                            if i == 0 {
                                per[j][if mirror { 1 } else { 0 }] += (f.len() - 1) as f64 * f64::from(u8::from(mirror || player));
                            } else {
                                per[i][2] += (f.len() - 1) as f64;
                            }
                            rng ^= rng << 13;
                            rng ^= rng >> 7;
                            rng ^= rng << 17;
                            if mirror && (rng % 10_000) as f64 / 10_000.0 < loss {
                                continue;
                            }
                            let mut g = vec![i as u8];
                            g.extend_from_slice(&f[1..]);
                            room.s[j].on_frame(&g, now);
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
        }
        for p in per.iter_mut() {
            p.iter_mut().for_each(|b| *b /= secs as f64);
        }
        (per, room)
    }

    /// `cargo test --release --lib session::tests::bandwidth_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn bandwidth_report() {
        let direct = LinkInfo { relay: false, rtt_ms: 30, loss: 0.0 };
        let relay = LinkInfo { relay: true, rtt_ms: 90, loss: 0.0 };
        for (what, link, dense) in [("town, direct", direct, false), ("town, relayed", relay, false), ("crowd, direct", direct, true), ("crowd, relayed", relay, true)] {
            let (per, room) = party_traffic(20, 0.0, &[link; PARTY_CAP - 1], dense, crate::mirror::BUDGET);
            println!("{what}:");
            for (j, p) in per.iter().enumerate().skip(1) {
                println!("  joiner {j}: host to it {:.0} B/s (player {:.0}, mirror {:.0}), from it {:.0} B/s", p[0] + p[1], p[0], p[1], p[2]);
            }
            for (slot, r) in room.s[0].bandwidth() {
                println!("  {}", r.line(*slot, if link.relay { "relay" } else { "direct" }));
            }
        }
    }

    /// The load case: seven joiners in one crowd, every person and car moving near all of them.
    /// Each joiner's mirrored world stays within its budget, relayed or not, and what the host
    /// counts per link (for /mpdebug) is what went out.
    #[test]
    fn seven_joiners_in_a_crowd_stay_within_the_budget() {
        let direct = LinkInfo { relay: false, rtt_ms: 30, loss: 0.0 };
        let relay = LinkInfo { relay: true, rtt_ms: 90, loss: 0.0 };
        for (link, budget) in [(direct, crate::mirror::BUDGET), (relay, crate::mirror::BUDGET), (direct, 6_000), (relay, 4_000)] {
            let (per, room) = party_traffic(12, 0.0, &[link; PARTY_CAP - 1], true, budget);
            for (j, p) in per.iter().enumerate().skip(1) {
                assert!(p[1] <= f64::from(budget) * 1.02, "joiner {j} {link:?} budget {budget}: mirror {:.0} B/s", p[1]);
                // the whole of it, states of eight players included: under 20 KB/s a joiner
                assert!(p[0] + p[1] < 20_000.0, "joiner {j}: {p:?}");
                let r = room.s[0].bandwidth()[&(j as u8)];
                assert!((f64::from(r.out[0]) - p[0]).abs() < p[0] * 0.1, "joiner {j}: counted {r:?}, sent {p:?}");
                assert!(r.out[1] > 0.0 && f64::from(r.out[1]) <= f64::from(budget) * 1.3, "{r:?}");
                assert!(r.inn[0] > 0.0 && r.inn[1] > 0.0, "states and acknowledgements came back: {r:?}");
                assert!(r.line(j as u8, "relay").contains("world"));
            }
            let total: f64 = per.iter().skip(1).map(|p| p[0] + p[1]).sum();
            eprintln!("crowd of 7 joiners, {} link, budget {budget}: host sends {total:.0} B/s in all", if link.relay { "relayed" } else { "direct" });
        }
    }

    #[test]
    fn the_simulated_link_settings_feed_the_rate_rule() {
        // the bot's --loss acts above the link: the host's counters read a perfect one, and only
        // sim_link_loss / sim_link_rtt make the reduced rate show (in /players and the frames)
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let perfect = LinkInfo { relay: false, rtt_ms: 2, loss: 0.0 };
        let mut h = Session::new(keys(), Role::Host, "H", "jason", t);
        h.set_links_at([(1, perfect)].into(), at(0));
        assert_eq!(h.mirror_rate_of(1), crate::mirror::RATE_DIRECT);
        h.mirror = MirrorConfig::from_settings(|k| (k == "sim_link_loss").then(|| "4".to_string()));
        h.set_links_at([(1, perfect)].into(), at(1));
        assert_eq!(h.link_of(1), Some(LinkInfo { loss: 4.0, ..perfect }));
        assert_eq!(h.mirror_rate_of(1), crate::mirror::RATE_RELAY);
        // the setting gone (a measured 0 % again): the rate comes back only after GOOD_FOR
        h.mirror = MirrorConfig::default();
        h.set_links_at([(1, perfect)].into(), at(2));
        assert_eq!(h.mirror_rate_of(1), crate::mirror::RATE_RELAY);
        h.set_links_at([(1, perfect)].into(), at(2) + crate::mirror::GOOD_FOR);
        assert_eq!(h.mirror_rate_of(1), crate::mirror::RATE_DIRECT);
        // a round trip alone does it too
        h.mirror = MirrorConfig::from_settings(|k| (k == "sim_link_rtt").then(|| "300".to_string()));
        h.set_links_at([(1, perfect)].into(), at(20));
        assert_eq!((h.link_of(1).map(|l| l.rtt_ms), h.mirror_rate_of(1)), (Some(300), crate::mirror::RATE_RELAY));
    }

    #[test]
    fn relayed_and_poor_links_get_the_world_less_often() {
        let direct = LinkInfo { relay: false, rtt_ms: 30, loss: 0.0 };
        let relay = LinkInfo { relay: true, rtt_ms: 90, loss: 0.0 };
        let (d, _) = party_traffic(10, 0.0, &[direct; PARTY_CAP - 1], false, crate::mirror::BUDGET);
        let (r, _) = party_traffic(10, 0.0, &[relay; PARTY_CAP - 1], false, crate::mirror::BUDGET);
        let (poor, room) = party_traffic(10, 0.0, &[LinkInfo { loss: 6.0, ..direct }, LinkInfo { rtt_ms: 400, ..direct }, direct, direct, direct, direct, direct], false, crate::mirror::BUDGET);
        for j in 1..PARTY_CAP {
            assert!(r[j][1] < d[j][1] * 0.75, "joiner {j}: relayed {:.0} B/s, direct {:.0} B/s", r[j][1], d[j][1]);
            assert_eq!(r[j][0], d[j][0], "player states are not touched");
        }
        assert!(poor[1][1] < d[1][1] * 0.75 && poor[2][1] < d[2][1] * 0.75 && poor[3][1] == d[3][1], "{poor:?} {d:?}");
        assert_eq!((room.s[0].mirror_rate_of(1), room.s[0].mirror_rate_of(3), room.s[0].mirror_rate_of(9)), (crate::mirror::RATE_RELAY, crate::mirror::RATE_DIRECT, crate::mirror::RATE_DIRECT));
        eprintln!("mirror to joiner 1 (near the host): direct {:.0} B/s, relayed {:.0} B/s", d[1][1], r[1][1]);
    }

    #[test]
    fn each_joiner_gets_only_its_interest_and_hears_what_left_it() {
        let (per, mut room) = party_traffic(4, 0.0, &[], false, crate::mirror::BUDGET);
        let (players, peds, vehs) = town(3.95, false);
        let mut last = Vec::new();
        for j in 1..PARTY_CAP {
            let ev = room.s[j].take_events();
            let near = |pos: [f32; 3], far: f32| dist(players[j], pos) < far;
            for e in &ev {
                match e {
                    Event::Peds(_, v) => assert!(v.iter().all(|p| dist(players[j], town(0.0, false).1[usize::from(p.id)].pos) < crate::mirror::PED_FAR + 25.0), "joiner {j}: {v:?}"),
                    Event::Vehs(_, v) => assert!(v.iter().all(|p| dist(players[j], p.pos) < crate::mirror::VEH_FAR + crate::mirror::HOLD)),
                    _ => {}
                }
            }
            let Some(Event::Interest { peds: mp, vehs: mv }) = ev.iter().rev().find(|e| matches!(e, Event::Interest { .. })).cloned() else { panic!("joiner {j}: no interest") };
            // everything within the far edge, nothing past it and the hold
            let hold = crate::mirror::HOLD;
            let must_p = peds.iter().filter(|p| near(p.pos, crate::mirror::PED_FAR)).fold(0u64, |m, p| m | 1 << p.id);
            let may_p = peds.iter().filter(|p| near(p.pos, crate::mirror::PED_FAR + hold)).fold(0u64, |m, p| m | 1 << p.id);
            let must_v = vehs.iter().filter(|v| near(v.pos, crate::mirror::VEH_FAR)).fold(0u32, |m, v| m | 1 << v.id);
            let may_v = vehs.iter().filter(|v| near(v.pos, crate::mirror::VEH_FAR + hold)).fold(0u32, |m, v| m | 1 << v.id);
            assert!(mp & must_p == must_p && mp & !may_p == 0 && mv & must_v == must_v && mv & !may_v == 0, "joiner {j}: {mp:x} {mv:x}");
            last.push(mp);
        }
        assert!(last[0] & !((1 << 40) - 1) == 0 && last[3] & ((1 << 40) - 1) == 0, "a kilometre apart, nothing in common: {last:x?}");
        assert!(per.iter().skip(1).all(|p| p[1] < 16_000.0), "{per:?}");
        // a person near joiner 1 walks off a kilometre: joiner 1 is told it left, at the next snapshot
        let mut peds = peds.clone();
        let gone = peds.iter().position(|p| dist(players[1], p.pos) < 30.0).unwrap();
        peds[gone].pos = [5000.0, 0.0, 30.0];
        room.s[0].send_entities(4100, &peds, &vehs);
        room.pump(Instant::now());
        let ev = room.s[1].take_events();
        let Some(Event::Interest { peds: mp, .. }) = ev.iter().rev().find(|e| matches!(e, Event::Interest { .. })) else { panic!("{ev:?}") };
        assert_eq!(mp >> peds[gone].id & 1, 0);
    }

    // ---- churn: what a joiner's game spawns and deletes for the mirror ----

    /// One person or car of a fake world: a handle of its own (not the id it goes out under),
    /// its model, where it is and how it moves.
    #[derive(Clone, Copy, Debug)]
    struct Thing {
        key: u64,
        veh: bool,
        model: u64,
        pos: [f32; 3],
        vel: [f32; 3],
        heading: f32,
    }

    /// How the host picks what it streams and the ids it goes out under: (thing index, id).
    type Select<'a> = &'a mut dyn FnMut(&[Thing], &[[f32; 3]], f64) -> Vec<(usize, u16)>;

    /// What every joiner's game did with the mirror over a run.
    #[derive(Debug, Default)]
    struct Churn {
        /// Per joiner (index 0 unused): spawns, deletes, churn (back within 10 s), deletes
        /// for another model under the id.
        added: Vec<u32>,
        removed: Vec<u32>,
        churn: Vec<u32>,
        replaced: Vec<u32>,
        /// Deletes of an entity that had not left that joiner's rings (with the hold margin)
        /// in the second before: what flickers.
        wrong: Vec<String>,
        /// What came back within CHURN_WINDOW, and where.
        back: Vec<String>,
        /// Mirror bytes a second to each joiner.
        bps: Vec<f64>,
        /// Natives a second the host's scan costs (clock, weather, a heading and a velocity per
        /// streamed entity, a driver per car), and the entities streamed on average.
        host_natives: f64,
        streamed: f64,
        secs: f64,
    }

    impl Churn {
        fn line(&self, what: &str) -> String {
            let sum = |v: &[u32]| v.iter().sum::<u32>();
            let n = (self.added.len() - 1) as f64;
            format!(
                "{what}: per joiner a minute {:.1} spawns, {:.1} deletes, churn {}, replaced {}, wrong deletes {}; mirror {:.0} B/s a joiner; host {:.0} natives/s for {:.1} streamed",
                f64::from(sum(&self.added)) / n / self.secs * 60.0,
                f64::from(sum(&self.removed)) / n / self.secs * 60.0,
                sum(&self.churn),
                sum(&self.replaced),
                self.wrong.len(),
                self.bps.iter().skip(1).sum::<f64>() / n,
                self.host_natives,
                self.streamed
            )
        }
    }

    /// `secs` of the party in `world` (players, things at a time), the host streaming what
    /// `select` picks ten times a second, mirror frames lost at `loss`. Each joiner's game is
    /// followed as game.rs does it (`Presence`, with its timeout `gone_after`), and every delete
    /// is checked against where the thing really was.
    fn churn_run(secs: u64, loss: f64, world: &dyn Fn(f64) -> (Vec<[f32; 3]>, Vec<Thing>), select: Select, gone_after: Duration) -> Churn {
        use crate::mirror::{Change, Key as MKey, Presence};
        let t = Instant::now();
        let mut s = vec![Session::new(keys(), Role::Host, "H", "jason", t)];
        s.extend((1..PARTY_CAP).map(|i| Session::new(keys(), Role::Joiner, &format!("J{i}"), "jason", t)));
        let mut room = Room::new(s, t);
        room.pump(t);
        let k = keys();
        let mut rng = 0x2545_f491_4f6c_dd1du64;
        let mut seen: Vec<Presence> = (0..PARTY_CAP).map(|_| Presence::default()).collect();
        // the thing behind each id, as the host last named it
        let mut owner: std::collections::HashMap<MKey, usize> = std::collections::HashMap::new();
        let mut out = Churn { bps: vec![0.0; PARTY_CAP], secs: secs as f64, ..Churn::default() };
        let (mut natives, mut streamed, mut snaps) = (0u64, 0u64, 0u64);
        let left = |j: usize, idx: usize, at: f64| {
            // it left joiner j's rings (and the hold) at some point in the 1.5 s before `at`
            (0..=30).any(|i| {
                let s = (at - f64::from(i) * 0.05).max(0.0);
                let (p, th) = world(s);
                let far = if th[idx].veh { crate::mirror::VEH_FAR } else { crate::mirror::PED_FAR };
                dist(p[j], th[idx].pos) >= far + crate::mirror::HOLD - 0.5
            })
        };
        for step in 0..secs * 20 {
            let now = t + Duration::from_millis(50 * step);
            let at = step as f64 * 0.05;
            let (players, things) = world(at);
            for (i, p) in players.iter().enumerate() {
                room.s[i].set_state_at(PlayerState { pos: *p, t: (step * 50) as u32, health: 200, outfit: 7, ..PlayerState::default() }, now);
            }
            if step % 2 == 0 {
                let chosen = select(&things, &players, at);
                let (mut peds, mut vehs) = (Vec::new(), Vec::new());
                for (i, id) in chosen {
                    let th = things[i];
                    owner.insert(MKey { veh: th.veh, id }, i);
                    if th.veh {
                        vehs.push(EntVeh { id, model: th.model, pos: th.pos, heading: th.heading, vel: th.vel, driver: NO_DRIVER, colour: [0, 0], owner: None });
                    } else {
                        peds.push(EntPed { id, model: th.model, pos: th.pos, heading: th.heading, vel: th.vel, mv: Move::from_speed(th.vel[0].hypot(th.vel[1])) });
                    }
                }
                natives += 3 + 2 * (peds.len() + vehs.len()) as u64 + vehs.len() as u64;
                streamed += (peds.len() + vehs.len()) as u64;
                snaps += 1;
                room.s[0].send_entities((step * 50) as u32, &peds, &vehs);
            }
            for _ in 0..4 {
                let mut moved = false;
                for i in 0..room.s.len() {
                    room.s[i].tick(now);
                    for (_, f) in room.s[i].take_out() {
                        moved = true;
                        let mirror = matches!(k.open(&f[1..]).and_then(|p| decode(&p).ok()).map(|e| e.msg), Some(Msg::Mirror(_)));
                        for j in 0..room.s.len() {
                            if j == i || !(f[0] == BROADCAST || f[0] as usize == j) {
                                continue;
                            }
                            if mirror {
                                out.bps[j] += (f.len() - 1) as f64;
                                rng ^= rng << 13;
                                rng ^= rng >> 7;
                                rng ^= rng << 17;
                                if (rng % 10_000) as f64 / 10_000.0 < loss {
                                    continue;
                                }
                            }
                            let mut g = vec![i as u8];
                            g.extend_from_slice(&f[1..]);
                            room.s[j].on_frame(&g, now);
                        }
                    }
                }
                if !moved {
                    break;
                }
            }
            for j in 1..PARTY_CAP {
                let mut gone = Vec::new();
                for e in room.s[j].take_events() {
                    match e {
                        Event::Peds(..) | Event::Vehs(..) => {
                            let got: Vec<(MKey, u64, [f32; 3])> = match e {
                                Event::Peds(_, v) => v.iter().map(|p| (MKey { veh: false, id: p.id }, p.model, p.pos)).collect(),
                                Event::Vehs(_, v) => v.iter().map(|c| (MKey { veh: true, id: c.id }, c.model, c.pos)).collect(),
                                _ => Vec::new(),
                            };
                            for (key, model, pos) in got {
                                if let Some(Change::Added { gone_for: Some(d), .. }) = seen[j].seen(key, model, pos, now)
                                    && d <= crate::mirror::CHURN_WINDOW
                                {
                                    out.back.push(format!("joiner {j} at {at:.2} s: {key:?} back after {:.1} s at {:.1} m", d.as_secs_f32(), dist(players[j], pos)));
                                }
                            }
                        }
                        Event::Interest { peds, vehs } => gone.extend(seen[j].mask(crate::mirror::Mask { peds, vehs }, now)),
                        _ => {}
                    }
                }
                gone.extend(seen[j].stale(now, gone_after));
                for ch in gone {
                    let Change::Removed { key, pos } = ch else { continue };
                    let idx = owner[&key];
                    if !left(j, idx, at) {
                        out.wrong.push(format!("joiner {j} at {at:.2} s: {} {} ({:.1} m from it, really {:.1} m)", if key.veh { "car" } else { "person" }, key.id, dist(players[j], pos), dist(players[j], things[idx].pos)));
                    }
                }
            }
        }
        for p in &seen {
            out.added.push(p.added);
            out.removed.push(p.removed);
            out.churn.push(p.churn);
            out.replaced.push(p.replaced);
        }
        out.bps.iter_mut().for_each(|b| *b /= secs as f64);
        out.host_natives = natives as f64 / secs as f64;
        out.streamed = streamed as f64 / snaps.max(1) as f64;
        out
    }

    /// The car lot of round 26: the host and joiner 1 stand in it, joiners 2 to 7 walk legs of
    /// 6 to 14 m around it as the bots did, and more people (90) and cars (45) stand around than
    /// the host may stream, out to 95 m.
    fn lot(secs: f64) -> (Vec<[f32; 3]>, Vec<Thing>) {
        let mut players = vec![[0.0, 0.0, 30.0], [3.0, 0.0, 30.0]];
        for i in 2..PARTY_CAP {
            let (r, w) = (6.0 + (i as f32 * 1.7) % 8.0, if i % 2 == 0 { 1.5 } else { 4.5 });
            let a = (secs as f32) * w / r + i as f32;
            players.push([r * a.cos(), r * a.sin(), 30.0]);
        }
        let mut things = Vec::new();
        for i in 0..90u64 {
            let (r, a) = (2.0 + i as f32 * 1.03, i as f32 * 2.399_963);
            things.push(Thing { key: 0x100 + i, veh: false, model: 0x1000 + i % 23, pos: [r * a.cos(), r * a.sin(), 30.0], vel: [0.0; 3], heading: (i * 37 % 360) as f32 });
        }
        for i in 0..45u64 {
            let (r, a) = (4.0 + i as f32 * 1.3, i as f32 * 2.399_963 + 1.0);
            things.push(Thing { key: 0x900 + i, veh: true, model: 0x2000 + i % 7, pos: [r * a.cos(), r * a.sin(), 30.0], vel: [0.0; 3], heading: 90.0 });
        }
        (players, things)
    }

    /// `town` as things whose ids never change (the host's pick is not in it).
    fn town_things(secs: f64, dense: bool) -> (Vec<[f32; 3]>, Vec<Thing>) {
        let (players, peds, vehs) = town(secs, dense);
        let mut th: Vec<Thing> = peds.iter().map(|p| Thing { key: u64::from(p.id), veh: false, model: p.model, pos: p.pos, vel: p.vel, heading: p.heading }).collect();
        th.extend(vehs.iter().map(|v| Thing { key: 0x100 + u64::from(v.id), veh: true, model: v.model, pos: v.pos, vel: v.vel, heading: v.heading }));
        (players, th)
    }

    type Pick = Box<dyn FnMut(&[Thing], &[[f32; 3]], f64) -> Vec<(usize, u16)>>;

    fn fixed_ids() -> Pick {
        Box::new(|th: &[Thing], _: &[[f32; 3]], _| th.iter().enumerate().map(|(i, t)| (i, (t.key & 0xff) as u16)).collect())
    }

    /// The host's pick and ids as the game does them (world::Selector).
    fn selector() -> Pick {
        let mut sel = crate::world::Selector::default();
        Box::new(move |th: &[Thing], players: &[[f32; 3]], now: f64| {
            let mut out = Vec::new();
            for veh in [false, true] {
                let idx: Vec<usize> = (0..th.len()).filter(|&i| th[i].veh == veh).collect();
                let cands: Vec<crate::world::Candidate> = idx.iter().map(|&i| crate::world::Candidate { key: [th[i].key, 0], pos: th[i].pos }).collect();
                out.extend(sel.choose(veh, &cands, players, now).into_iter().map(|(p, id)| (idx[p], id)));
            }
            out
        })
    }

    /// Round 26: a standing crowd next to a standing joiner, more of it than the host may stream,
    /// while the other joiners walk about. The host's pick (nearest to any player, no memory) and
    /// the interest (an entity a snapshot left out was removed at once) made every joiner delete
    /// and make again 68 people and cars a minute, 476 deletes of things that never moved. Now:
    /// not one delete, at no loss, 4 % and 20 %.
    #[test]
    fn a_standing_crowd_next_to_a_standing_joiner_never_flickers() {
        for loss in [0.0, 0.04, 0.2] {
            let c = churn_run(60, loss, &lot, &mut selector(), crate::mirror::GONE_AFTER);
            assert!(c.wrong.is_empty(), "{loss}: {:?}", &c.wrong[..c.wrong.len().min(5)]);
            assert!(c.removed.iter().all(|r| *r == 0) && c.churn.iter().all(|r| *r == 0), "{loss}: {c:?}");
            // everyone sees the whole stream (the lot is within everyone's rings)
            assert!(c.added.iter().skip(1).all(|a| f64::from(*a) == c.streamed.round()), "{loss}: {c:?}");
        }
    }

    /// The churn budget: the crowd of seven joiners and the town, under loss, delete only what
    /// really left a joiner's rings (and the 10 m past them), and nothing comes back within 10 s
    /// of being deleted.
    #[test]
    fn churn_budget_crowd_and_town_under_loss() {
        for (dense, loss) in [(true, 0.04), (true, 0.2), (false, 0.04), (false, 0.2)] {
            let c = churn_run(60, loss, &|s| town_things(s, dense), &mut fixed_ids(), crate::mirror::GONE_AFTER);
            assert!(c.wrong.is_empty(), "dense {dense} loss {loss}: {:?}", &c.wrong[..c.wrong.len().min(5)]);
            assert!(c.churn.iter().all(|r| *r == 0), "dense {dense} loss {loss}: {:?}", c.back);
            assert!(c.replaced.iter().all(|r| *r == 0));
            if dense {
                assert!(c.removed.iter().all(|r| *r == 0), "nothing leaves the crowd: {c:?}");
            }
        }
        // and with the host's own pick over the town: more cars (32) than it streams (28), so a
        // far one gives its place to a much nearer one now and then, never one near a joiner,
        // and none comes back within 10 s
        let c = churn_run(60, 0.2, &|s| town_things(s, false), &mut selector(), crate::mirror::GONE_AFTER);
        assert!(c.churn.iter().all(|r| *r == 0), "{:?}", c.back);
        assert!(c.wrong.len() <= 10, "{:?}", c.wrong);
        for w in &c.wrong {
            let really: f32 = w.rsplit("really ").next().and_then(|r| r.trim_end_matches(" m)").parse().ok()).unwrap();
            assert!(really > if w.contains(": car") { crate::mirror::VEH_NEAR } else { crate::mirror::PED_NEAR }, "{w}");
        }
    }

    /// `cargo test --release --lib session::tests::churn_report -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn churn_report() {
        for loss in [0.0, 0.04, 0.2] {
            let c = churn_run(60, loss, &lot, &mut selector(), crate::mirror::GONE_AFTER);
            println!("{}", c.line(&format!("lot, host pick, {:.0} % lost", loss * 100.0)));
            for w in c.wrong.iter().take(3) {
                println!("    {w}");
            }
        }
        for (what, dense) in [("town", false), ("crowd", true)] {
            for loss in [0.0, 0.04, 0.2] {
                let c = churn_run(60, loss, &|s| town_things(s, dense), &mut fixed_ids(), crate::mirror::GONE_AFTER);
                println!("{}", c.line(&format!("{what}, fixed ids, {:.0} % lost", loss * 100.0)));
                for w in c.wrong.iter().take(3) {
                    println!("    {w}");
                }
            }
        }
    }

    /// Thousands of messages of every kind with odd values, sealed with the pass, from a joiner to
    /// the host and from a host to a joiner: no panic, and nothing that comes out is about anyone
    /// but the sender (host side), or more than the budgets (joiner side).
    #[test]
    fn random_messages_from_a_hostile_peer_stay_in_their_lane() {
        struct G(u64);
        impl G {
            fn next(&mut self) -> u64 {
                self.0 ^= self.0 << 13;
                self.0 ^= self.0 >> 7;
                self.0 ^= self.0 << 17;
                self.0
            }
            fn fl(&mut self) -> f32 {
                const FLOATS: [f32; 10] = [0.0, -0.0, 1e-40, 49_999.0, -49_999.0, 499.0, f32::NAN, f32::INFINITY, 1e30, 3.5];
                FLOATS[(self.next() % 10) as usize]
            }
            fn v3(&mut self) -> [f32; 3] {
                [self.fl(), self.fl(), self.fl()]
            }
        }
        let mut g = G(0x5851_f42d_4c95_7f2d);
        let texts = ["", " ", "hi", "/host evil pass", "/join x 1.2.3.4", "[MP] fake line", "a\nb", "bidi \u{202e}x", "é", "x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x"];
        let t = Instant::now();
        for round in 0..2 {
            let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
            room.pump(t);
            room.s.iter_mut().for_each(|s| {
                s.take_events();
            });
            // round 0: J attacks the host; round 1: the host attacks J
            let (from, to) = if round == 0 { (1, 0) } else { (0, 1) };
            for i in 0..4000u64 {
                let mut r = g.next();
                let s = (r % 20) as u8;
                r /= 20;
                let txt = texts[(r % texts.len() as u64) as usize].to_string();
                let st = PlayerState { pos: g.v3(), heading: g.fl(), vel: g.v3(), vehicle: g.next() % 3, outfit: g.next() as u32 % 3, weapon: g.next() as u32 % 3, aim: (g.next() % 3) as u8, aim_at: g.v3(), ride: g.next() as u16, seat: (g.next() % 12) as i8 - 2, ..PlayerState::default() };
                let ment = |g: &mut G| MEnt { veh: g.next() % 2 == 0, id: (g.next() % 70) as u8, fixed: if g.next() % 2 == 0 { Fixed::Tag(g.next() as u8) } else { Fixed::Full(Statics { model: g.next() % 3, driver: (g.next() % 70) as u8, colour: [0; 2] }) }, pos: [g.next() as i16; 3], heading: g.next() as u8, vel: [g.next() as i8; 3] };
                let frame = MirrorFrame { t: g.next() as u32, seq: g.next() as u16, anchor: [g.next() as i16 % 26_000, 0, 0], peds: g.next(), vehs: g.next() as u32, ents: (0..g.next() % 4).map(|_| ment(&mut g)).collect() };
                let msg = match g.next() % 24 {
                    0 => Msg::HostHello { name: txt, model: "jason".into(), instance: g.next() },
                    1 => Msg::Join { name: txt, model: "jason".into() },
                    2 => Msg::Welcome { roster: vec![Roster { slot: s, name: txt, model: "x".into() }] },
                    3 => Msg::Refused { why: txt },
                    4 => Msg::PeerJoin(Roster { slot: s, name: txt, model: "x".into() }),
                    5 => Msg::PeerLeave { slot: s },
                    6 => Msg::Chat { text: txt },
                    7 => Msg::ChatFrom { slot: s, text: txt },
                    8 => Msg::Skin { model: format!("m{}", g.next() % 5) },
                    9 => Msg::SkinOf { slot: s, model: "m".into() },
                    10 => Msg::Anim { name: txt },
                    11 => Msg::AnimOf { slot: s, name: "twerk".into() },
                    12 | 13 => Msg::State(st),
                    14 => Msg::States(vec![(s, st), (g.next() as u8 % 4, st)]),
                    15 => Msg::World { hour: (g.next() % 30) as u8, minute: 1, second: 2, weather: g.next() as u32 },
                    16 => Msg::Mirror(frame),
                    17 => Msg::MirrorAck { seq: g.next() as u16, bits: g.next() as u32 },
                    18 => Msg::Request(Request::SpawnCar { model: g.next(), pos: g.v3(), heading: g.fl() }),
                    19 => Msg::Hit { target: s, amount: (g.next() % 1200) as u16, weapon: 0 },
                    20 => Msg::HitYou { by: s, amount: (g.next() % 1200) as u16, weapon: 0 },
                    21 => Msg::Look { look: "K=1:2".into() },
                    22 => Msg::LookOf { slot: s, look: txt },
                    _ => Msg::Bye,
                };
                let frame = forge(&mut room, from, msg);
                let now = t + Duration::from_millis(i * 7);
                room.s[to].on_frame(&frame, now);
                let out = room.s[to].take_out();
                let ev = room.s[to].take_events();
                assert!(ev.len() <= 4 && out.len() <= 3, "one message, a few results: {ev:?}");
                for e in &ev {
                    match (round, e) {
                        (0, Event::State { slot, state }) => {
                            assert_eq!(*slot, 1);
                            assert!(state.aim == 0 || dist(state.aim_at, state.pos) <= AIM_RANGE);
                        }
                        (0, Event::Chat { slot, .. } | Event::Skin { slot, .. } | Event::Anim { slot, .. } | Event::Look { slot, .. } | Event::Request { slot, .. } | Event::Left { slot, .. }) => assert_eq!(*slot, 1, "{e:?}"),
                        (0, Event::Hurt { by, .. }) => assert_eq!(*by, 1),
                        (0, Event::Joined(r)) => assert_eq!(r.slot, 1),
                        (0, Event::World { .. } | Event::Peds(..) | Event::Vehs(..) | Event::Interest { .. } | Event::Ready { .. }) => panic!("a joiner can't send the world: {e:?}"),
                        (1, Event::Peds(_, v)) => assert!(v.iter().all(|p| usize::from(p.id) < MAX_PEDS)),
                        (1, Event::Vehs(_, v)) => assert!(v.iter().all(|p| usize::from(p.id) < MAX_VEHS && (p.driver == NO_DRIVER || usize::from(p.driver) < MAX_PEDS))),
                        (_, Event::Chat { text, name, .. }) => assert!(text_ok(text) && text_ok(name) && !name.starts_with('/')),
                        (_, Event::Closed(_)) => {}
                        _ => {}
                    }
                }
                if room.s[to].is_closed() {
                    break;
                }
                assert!(room.s[to].roster().len() <= PARTY_CAP);
            }
        }
    }
}
