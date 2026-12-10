//! One player's side of a room, without sockets: relay frames in, relay frames and events out.
//!
//! Slots are the relay's. The host is the authority: joiners talk only to the host, the host
//! keeps the roster, relays chat, skins and actions, batches everyone's state and streams the
//! world. Every frame is sealed with the pass key and carries the sender's session id and a
//! counter that must rise, so a relay replaying old frames gets nowhere.

use crate::crypto::{Keys, random_u32};
use crate::proto::*;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub const BROADCAST: u8 = 0xff;
pub const CONTROL: u8 = 0xfe;
pub const C_YOU: u8 = 0;
pub const C_PRESENT: u8 = 1;
pub const C_GONE: u8 = 2;
pub const C_FULL: u8 = 3;
/// Host: the link refused a hello of another protocol version (the version in the slot byte).
pub const C_OLD: u8 = 4;
/// A joiner says something to the host at least this often.
const KEEPALIVE: Duration = Duration::from_secs(1);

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
    Request { slot: u8, req: Request },
    /// A player's look changed (sizes and clothes).
    Look { slot: u8, look: String },
    /// Someone hit our puppet in their world: our player takes `amount`.
    Hurt { by: u8, amount: u16, weapon: u32 },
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
    /// Host: the player's last look, for newcomers.
    look: Option<String>,
}

impl Peer {
    fn new(now: Instant) -> Self {
        Peer { seen: None, info: None, heard: now, state: None, chat: Bucket::new(1.0, 5.0, now), misc: Bucket::new(2.0, 4.0, now), states: Bucket::new(40.0, 60.0, now), hits: Bucket::new(15.0, 30.0, now), look: None, kicked: false, odd_version: false, idle_since: now, closing: false, cars: Bucket::new(0.2, 2.0, now) }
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
    /// Host: a hello of another version was already reported.
    told_old: bool,
    /// The hosting's instance number: ours (host), the host's from its hello (joiner, 0 before).
    instance: u64,
    /// Frames for the link: (reliable, `[to][sealed]`).
    out: Vec<(bool, Vec<u8>)>,
    events: Vec<Event>,
    /// Host: slots dropped for silence whose connections the link should close.
    gone: Vec<u8>,
}

/// Movement and the mirrored world are sent again all the time: a lost one is not worth waiting
/// for, so they travel as datagrams when the link has them.
fn reliable(msg: &Msg) -> bool {
    !matches!(msg, Msg::State(_) | Msg::States(_) | Msg::Peds(..) | Msg::Vehs(..))
}

/// Cleans a name for the roster: printable, trimmed, at most MAX_NAME bytes.
pub fn clean_name(s: &str) -> String {
    let s: String = s.chars().filter(|c| !c.is_control()).collect();
    let s = s.trim();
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
            told_old: false,
            instance: if role == Role::Host { crate::crypto::random_u64() } else { 0 },
            out: Vec::new(),
            events: Vec::new(),
            gone: Vec::new(),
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
        self.own = Some(s);
        if self.role == Role::Joiner {
            self.last_states = Instant::now();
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

    /// Host: the mirrored ambient world as it was at `t` (our clock, ms), split into frames.
    pub fn send_entities(&mut self, t: u32, peds: &[EntPed], vehs: &[EntVeh]) {
        if self.role != Role::Host || !self.ready || self.joined().next().is_none() {
            return;
        }
        for c in peds.chunks(PEDS_PER_FRAME).take(MAX_PEDS.div_ceil(PEDS_PER_FRAME)) {
            self.send(BROADCAST, Msg::Peds(t, c.to_vec()));
        }
        for c in vehs.chunks(VEHS_PER_FRAME).take(MAX_VEHS.div_ceil(VEHS_PER_FRAME)) {
            self.send(BROADCAST, Msg::Vehs(t, c.to_vec()));
        }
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
            return;
        };
        let env = match decode_as(&plain, self.version) {
            Ok(e) => e,
            Err(Bad(why)) => {
                self.refused += 1;
                match version_of(&plain) {
                    Some(v) if v != self.version => self.other_version(from, v),
                    _ => self.events.push(Event::Note(format!("refused a frame from #{from}: {why}"))),
                }
                return;
            }
        };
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
            Role::Joiner => self.joiner_msg(from, env.msg),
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
                if p.misc.take(now) {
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
            Msg::Request(req) => {
                // a car at most every few seconds per player (each one costs the host a spawn)
                if p.cars.take(now) {
                    self.events.push(Event::Request { slot: from, req });
                }
            }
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
                if Some(target) == self.me {
                    self.events.push(Event::Hurt { by: from, amount, weapon });
                } else if self.peers.get(&target).is_some_and(|t| t.info.is_some()) {
                    self.send(target, Msg::HitYou { by: from, amount, weapon });
                }
            }
            Msg::Bye => self.drop_peer(from, true),
            Msg::HostHello { .. } => self.events.push(Event::Note(format!("#{from} also claims to host this room: ignored"))),
            // host-only messages from a joiner
            _ => self.refused += 1,
        }
    }

    fn joiner_msg(&mut self, from: u8, msg: Msg) {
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
                if let Some(i) = self.peers.get_mut(&slot).and_then(|p| p.info.as_mut()) {
                    i.model = model.clone();
                }
                self.events.push(Event::Skin { slot, model });
            }
            Msg::AnimOf { slot, name } if Some(slot) != self.me => self.events.push(Event::Anim { slot, name }),
            Msg::States(v) => {
                for (slot, state) in v.into_iter().filter(|s| Some(s.0) != self.me) {
                    if self.peers.get(&slot).is_some_and(|p| p.info.is_some()) {
                        self.events.push(Event::State { slot, state });
                    }
                }
            }
            Msg::World { hour, minute, second, weather } => self.events.push(Event::World { hour, minute, second, weather }),
            Msg::HitYou { by, amount, weapon } if by != self.me.unwrap_or(u8::MAX) => self.events.push(Event::Hurt { by, amount, weapon }),
            Msg::LookOf { slot, look } if Some(slot) != self.me => self.events.push(Event::Look { slot, look }),
            Msg::Peds(t, v) => self.events.push(Event::Peds(t, v)),
            Msg::Vehs(t, v) => self.events.push(Event::Vehs(t, v)),
            Msg::Bye => self.close("the host closed the world"),
            _ => {}
        }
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
    fn hits_reach_the_player_hit() {
        let t = Instant::now();
        let mut room = Room::new(vec![Session::new(keys(), Role::Host, "H", "jason", t), Session::new(keys(), Role::Joiner, "J", "jason", t), Session::new(keys(), Role::Joiner, "K", "jason", t)], t);
        room.pump(t);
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
    }
}
