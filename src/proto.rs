//! The messages inside a sealed frame, and their strict parser. Data only: positions, names,
//! model ids, chat text. Nothing in a message is ever run, loaded or written to a file.
//!
//! Plaintext: `"AM"`, version, sender session (u32), counter (u64), message type, body. Little
//! endian. The parser checks every length, count, enum, float and string, and refuses trailing
//! bytes.

pub const MAGIC: [u8; 2] = *b"AM";
/// 3: a sender clock in every state and entity frame, movement frames may travel unreliably
/// (their own counter space), and a version mismatch is told apart from a broken frame.
/// 4: a state says whether its player is in the air (the top bit of the move byte).
/// 5: the pass keys come from a stronger Argon2id (crypto::KDF_MIB, salt v2), so a protocol 4
/// player derives another host id from the same pass and the two never meet; the joiner's hello
/// proves the pass before it takes a place; the host's hello carries its instance number.
/// 6: the mirrored world goes to each joiner as its own interest (what is near it), with a mask
/// of what is in that interest, so what left it is removed at once.
pub const VERSION: u8 = 6;
/// The bit of a state's move byte that says "in the air".
const AIR: u8 = 0x80;
/// Counters of frames sent unreliably (states, the mirrored world) have this bit set: they are
/// checked against their own last counter, so a late or lost datagram never blocks the reliable
/// messages, and the other way round.
pub const UNRELIABLE: u64 = 1 << 63;
pub const MAX_PLAIN: usize = 4096;
pub const MAX_NAME: usize = 24;
pub const MAX_MODEL: usize = 32;
pub const MAX_CHAT: usize = 200;
pub const MAX_ANIM: usize = 32;
pub const MAX_WHY: usize = 80;
pub const MAX_PLAYERS: usize = 16;
/// Players per party (the host included): the host refuses more. At most MAX_PLAYERS.
pub const PARTY_CAP: usize = 8;
/// Mirrored entities per frame (a snapshot is split over frames): what the parser accepts, and
/// what the host sends so that a frame fits one datagram (about 1,100 bytes).
pub const MAX_ENTS_PER_FRAME: usize = 32;
pub const PEDS_PER_FRAME: usize = 24;
pub const VEHS_PER_FRAME: usize = 20;
/// Mirrored entity budgets.
pub const MAX_PEDS: usize = 64;
pub const MAX_VEHS: usize = 32;
/// Coordinates beyond this are refused (the map is far smaller).
const WORLD: f32 = 50_000.0;
const MAX_SPEED: f32 = 500.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
#[repr(u8)]
pub enum Move {
    #[default]
    Idle = 0,
    Walk,
    Run,
    Sprint,
    Crouch,
    InVehicle,
}

impl Move {
    fn from_u8(b: u8) -> Option<Move> {
        Some(match b {
            0 => Move::Idle,
            1 => Move::Walk,
            2 => Move::Run,
            3 => Move::Sprint,
            4 => Move::Crouch,
            5 => Move::InVehicle,
            _ => return None,
        })
    }

    /// On foot, from the ground speed (m/s).
    pub fn from_speed(v: f32) -> Move {
        match v {
            v if v < 0.3 => Move::Idle,
            v if v < 2.5 => Move::Walk,
            v if v < 5.5 => Move::Run,
            _ => Move::Sprint,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct PlayerState {
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
    pub mv: Move,
    /// On foot and off the ground (a jump, a fall, a climb, flying). When this is not set the
    /// player stands on ground, so a puppet of it stands on the ground of the world it is in and
    /// the height in `pos` is not forced on it.
    pub air: bool,
    /// joaat of the action or scenario playing, 0 for none.
    pub anim: u32,
    pub health: u16,
    pub weapon: u32,
    /// Model key of the vehicle the player is in, 0 on foot.
    pub vehicle: u64,
    /// The outfit the player wears (the game's outfit hash), 0 unknown.
    pub outfit: u32,
    /// Riding in a streamed car: its stream id + 1 (0 = not in one), and the seat (-1 driver).
    pub ride: u16,
    pub seat: i8,
    /// 0 not aiming, 1 aiming, 2 aiming and firing; and the point aimed at.
    pub aim: u8,
    pub aim_at: [f32; 3],
    /// Shots fired so far (wraps): the others fire as many from the puppet, so a single shot
    /// between two states is not missed.
    pub shots: u8,
    /// The sender's clock when this was read, ms (wraps): receivers space the samples by it, so
    /// network jitter does not shake the puppet.
    pub t: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EntPed {
    pub id: u16,
    pub model: u64,
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
    pub mv: Move,
}

pub const NO_DRIVER: u16 = u16::MAX;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct EntVeh {
    pub id: u16,
    pub model: u64,
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
    /// The mirrored ped driving it, or NO_DRIVER.
    pub driver: u16,
    /// The paint hash, and a second value kept for later (0 = not known).
    pub colour: [u32; 2],
}

#[derive(Clone, Debug, PartialEq)]
pub struct Roster {
    pub slot: u8,
    pub name: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A car the joiner spawned, for the host to make in its world (later phase).
    SpawnCar { model: u64, pos: [f32; 3], heading: f32 },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Msg {
    /// Host, broadcast every 2 s: here is the world. `instance` is random per hosting: two
    /// parties on one pass, or a host that restarted, are told apart by it.
    HostHello { name: String, model: String, instance: u64 },
    /// Joiner to host.
    Join { name: String, model: String },
    /// Host to a joiner: everyone in the world, the host first.
    Welcome { roster: Vec<Roster> },
    Refused { why: String },
    PeerJoin(Roster),
    PeerLeave { slot: u8 },
    Chat { text: String },
    ChatFrom { slot: u8, text: String },
    Skin { model: String },
    SkinOf { slot: u8, model: String },
    /// An action name from the host's `act` list, "" to stop.
    Anim { name: String },
    AnimOf { slot: u8, name: String },
    State(PlayerState),
    States(Vec<(u8, PlayerState)>),
    World { hour: u8, minute: u8, second: u8, weather: u32 },
    /// The host's clock (ms, wraps) when the snapshot was taken, and a part of it.
    Peds(u32, Vec<EntPed>),
    Vehs(u32, Vec<EntVeh>),
    Request(Request),
    Bye,
    /// Joiner (or host) to host: I hit the puppet of `target` for `amount` health.
    Hit { target: u8, amount: u16, weapon: u32 },
    /// Host to a player: `by` hit you for `amount`.
    HitYou { by: u8, amount: u16, weapon: u32 },
    /// Joiner to host: my look (body and face sizes, worn kits: `S=...;K=...`).
    Look { look: String },
    /// Host to all: the look of `slot`.
    LookOf { slot: u8, look: String },
    /// Host to a joiner: the mirrored entities in its interest (a bit per stream id). Any other
    /// mirror it has goes.
    Interest { peds: u64, vehs: u32 },
}

/// Longest look text (sizes and up to 96 kits).
pub const MAX_LOOK: usize = 2048;

/// A look holds only hex digits and the separators of `S=<sizes>;K=<kit:var,...>`.
pub fn look_ok(s: &str) -> bool {
    s.len() <= MAX_LOOK && s.bytes().all(|b| b.is_ascii_hexdigit() || b"SK=;:,/".contains(&b))
}

/// Most health one reported hit may take.
pub const MAX_HIT: u16 = 1000;

#[derive(Clone, Debug, PartialEq)]
pub struct Envelope {
    pub session: u32,
    pub counter: u64,
    pub msg: Msg,
}

// ---------------------------------------------------------------------------------------------
// writing

#[derive(Default)]
struct W(Vec<u8>);

impl W {
    fn u8(&mut self, v: u8) {
        self.0.push(v);
    }
    fn u16(&mut self, v: u16) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u32(&mut self, v: u32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn u64(&mut self, v: u64) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn f32(&mut self, v: f32) {
        self.0.extend_from_slice(&v.to_le_bytes());
    }
    fn v3(&mut self, v: [f32; 3]) {
        v.iter().for_each(|&c| self.f32(c));
    }
    /// Cut to `max` bytes on a char boundary.
    fn str(&mut self, s: &str, max: usize) {
        let mut end = s.len().min(max);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        self.u8(end as u8);
        self.0.extend_from_slice(&s.as_bytes()[..end]);
    }
    /// A long text: u16 length (cut to `max`, ASCII only).
    fn str16(&mut self, s: &str, max: usize) {
        let s = &s.as_bytes()[..s.len().min(max)];
        self.u16(s.len() as u16);
        self.0.extend_from_slice(s);
    }
    fn state(&mut self, s: &PlayerState) {
        self.v3(s.pos);
        self.f32(s.heading);
        self.v3(s.vel);
        self.u8(s.mv as u8 | if s.air { AIR } else { 0 });
        self.u32(s.anim);
        self.u16(s.health);
        self.u32(s.weapon);
        self.u64(s.vehicle);
        self.u32(s.outfit);
        self.u16(s.ride);
        self.u8(s.seat as u8);
        self.u8(s.aim);
        self.v3(s.aim_at);
        self.u8(s.shots);
        self.u32(s.t);
    }
    fn roster(&mut self, r: &Roster) {
        self.u8(r.slot);
        self.str(&r.name, MAX_NAME);
        self.str(&r.model, MAX_MODEL);
    }
}

pub fn encode(e: &Envelope) -> Vec<u8> {
    encode_as(e, VERSION)
}

/// `encode` under another version number (a session that plays a player with another build, for
/// the version mismatch tests; the body is ours whatever the number says).
pub fn encode_as(e: &Envelope, version: u8) -> Vec<u8> {
    let mut w = W::default();
    w.0.extend_from_slice(&MAGIC);
    w.u8(version);
    w.u32(e.session);
    w.u64(e.counter);
    match &e.msg {
        Msg::HostHello { name, model, instance } => {
            w.u8(1);
            w.str(name, MAX_NAME);
            w.str(model, MAX_MODEL);
            w.u64(*instance);
        }
        Msg::Join { name, model } => {
            w.u8(2);
            w.str(name, MAX_NAME);
            w.str(model, MAX_MODEL);
        }
        Msg::Welcome { roster } => {
            w.u8(3);
            w.u8(roster.len().min(MAX_PLAYERS) as u8);
            roster.iter().take(MAX_PLAYERS).for_each(|r| w.roster(r));
        }
        Msg::Refused { why } => {
            w.u8(4);
            w.str(why, MAX_WHY);
        }
        Msg::PeerJoin(r) => {
            w.u8(5);
            w.roster(r);
        }
        Msg::PeerLeave { slot } => {
            w.u8(6);
            w.u8(*slot);
        }
        Msg::Chat { text } => {
            w.u8(7);
            w.str(text, MAX_CHAT);
        }
        Msg::ChatFrom { slot, text } => {
            w.u8(8);
            w.u8(*slot);
            w.str(text, MAX_CHAT);
        }
        Msg::Skin { model } => {
            w.u8(9);
            w.str(model, MAX_MODEL);
        }
        Msg::SkinOf { slot, model } => {
            w.u8(10);
            w.u8(*slot);
            w.str(model, MAX_MODEL);
        }
        Msg::Anim { name } => {
            w.u8(11);
            w.str(name, MAX_ANIM);
        }
        Msg::AnimOf { slot, name } => {
            w.u8(12);
            w.u8(*slot);
            w.str(name, MAX_ANIM);
        }
        Msg::State(s) => {
            w.u8(13);
            w.state(s);
        }
        Msg::States(v) => {
            w.u8(14);
            w.u8(v.len().min(MAX_PLAYERS) as u8);
            for (slot, s) in v.iter().take(MAX_PLAYERS) {
                w.u8(*slot);
                w.state(s);
            }
        }
        Msg::World { hour, minute, second, weather } => {
            w.u8(15);
            w.u8(*hour);
            w.u8(*minute);
            w.u8(*second);
            w.u32(*weather);
        }
        Msg::Peds(t, v) => {
            w.u8(16);
            w.u32(*t);
            w.u8(v.len().min(MAX_ENTS_PER_FRAME) as u8);
            for p in v.iter().take(MAX_ENTS_PER_FRAME) {
                w.u16(p.id);
                w.u64(p.model);
                w.v3(p.pos);
                w.f32(p.heading);
                w.v3(p.vel);
                w.u8(p.mv as u8);
            }
        }
        Msg::Vehs(t, v) => {
            w.u8(17);
            w.u32(*t);
            w.u8(v.len().min(MAX_ENTS_PER_FRAME) as u8);
            for p in v.iter().take(MAX_ENTS_PER_FRAME) {
                w.u16(p.id);
                w.u64(p.model);
                w.v3(p.pos);
                w.f32(p.heading);
                w.v3(p.vel);
                w.u16(p.driver);
                w.u32(p.colour[0]);
                w.u32(p.colour[1]);
            }
        }
        Msg::Request(Request::SpawnCar { model, pos, heading }) => {
            w.u8(18);
            w.u8(1);
            w.u64(*model);
            w.v3(*pos);
            w.f32(*heading);
        }
        Msg::Bye => w.u8(19),
        Msg::Hit { target, amount, weapon } => {
            w.u8(20);
            w.u8(*target);
            w.u16(*amount);
            w.u32(*weapon);
        }
        Msg::Look { look } => {
            w.u8(22);
            w.str16(look, MAX_LOOK);
        }
        Msg::LookOf { slot, look } => {
            w.u8(23);
            w.u8(*slot);
            w.str16(look, MAX_LOOK);
        }
        Msg::Interest { peds, vehs } => {
            w.u8(24);
            w.u64(*peds);
            w.u32(*vehs);
        }
        Msg::HitYou { by, amount, weapon } => {
            w.u8(21);
            w.u8(*by);
            w.u16(*amount);
            w.u32(*weapon);
        }
    }
    w.0
}

// ---------------------------------------------------------------------------------------------
// reading

#[derive(Debug, PartialEq, Eq)]
pub struct Bad(pub &'static str);

/// The protocol version a frame was written in, if it is one of ours at all.
pub fn version_of(b: &[u8]) -> Option<u8> {
    (b.len() >= 3 && b[..2] == MAGIC).then(|| b[2])
}

struct R<'a>(&'a [u8]);

/// Which characters a string field allows.
#[derive(Clone, Copy)]
enum Text {
    /// Names and chat: printable, no control characters.
    Free,
    /// Model ids: ASCII letters, digits, underscore.
    Ident,
}

pub fn text_ok(s: &str) -> bool {
    !s.chars().any(|c| c.is_control() || matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}'))
}

/// An action name: letters, digits, `_` and a variant after `:` (`twerk:3`), or empty (stop).
pub fn anim_ok(s: &str) -> bool {
    s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b':')
}

pub fn ident_ok(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl<'a> R<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], Bad> {
        if self.0.len() < n {
            return Err(Bad("short"));
        }
        let (a, b) = self.0.split_at(n);
        self.0 = b;
        Ok(a)
    }
    fn u8(&mut self) -> Result<u8, Bad> {
        Ok(self.take(1)?[0])
    }
    fn u16(&mut self) -> Result<u16, Bad> {
        Ok(u16::from_le_bytes(self.take(2)?.try_into().unwrap()))
    }
    fn u32(&mut self) -> Result<u32, Bad> {
        Ok(u32::from_le_bytes(self.take(4)?.try_into().unwrap()))
    }
    fn u64(&mut self) -> Result<u64, Bad> {
        Ok(u64::from_le_bytes(self.take(8)?.try_into().unwrap()))
    }
    fn f32(&mut self, lim: f32) -> Result<f32, Bad> {
        let v = f32::from_le_bytes(self.take(4)?.try_into().unwrap());
        if v.is_finite() && v.abs() <= lim { Ok(v) } else { Err(Bad("float")) }
    }
    fn v3(&mut self, lim: f32) -> Result<[f32; 3], Bad> {
        Ok([self.f32(lim)?, self.f32(lim)?, self.f32(lim)?])
    }
    fn heading(&mut self) -> Result<f32, Bad> {
        self.f32(720.0)
    }
    /// A mirrored entity's id: the host numbers them 0..budget, so a joiner never keeps more
    /// mirrors than the budgets, whatever a host sends.
    fn id(&mut self, budget: usize) -> Result<u16, Bad> {
        let v = self.u16()?;
        if usize::from(v) < budget { Ok(v) } else { Err(Bad("id")) }
    }
    fn driver(&mut self) -> Result<u16, Bad> {
        let v = self.u16()?;
        if v == NO_DRIVER || usize::from(v) < MAX_PEDS { Ok(v) } else { Err(Bad("id")) }
    }
    fn mv(&mut self) -> Result<Move, Bad> {
        Move::from_u8(self.u8()?).ok_or(Bad("move"))
    }
    fn slot(&mut self) -> Result<u8, Bad> {
        let s = self.u8()?;
        if usize::from(s) < MAX_PLAYERS { Ok(s) } else { Err(Bad("slot")) }
    }
    fn count(&mut self, max: usize) -> Result<usize, Bad> {
        let n = usize::from(self.u8()?);
        if n <= max { Ok(n) } else { Err(Bad("count")) }
    }
    fn str(&mut self, max: usize, kind: Text, empty_ok: bool) -> Result<String, Bad> {
        let n = usize::from(self.u8()?);
        if n > max {
            return Err(Bad("long string"));
        }
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| Bad("utf8"))?;
        let ok = match kind {
            Text::Free => text_ok(s) && (empty_ok || !s.trim().is_empty()),
            Text::Ident => (empty_ok && s.is_empty()) || ident_ok(s),
        };
        if ok { Ok(s.to_string()) } else { Err(Bad("characters")) }
    }
    fn look(&mut self) -> Result<String, Bad> {
        let n = usize::from(self.u16()?);
        if n > MAX_LOOK {
            return Err(Bad("long string"));
        }
        let s = std::str::from_utf8(self.take(n)?).map_err(|_| Bad("utf8"))?;
        if look_ok(s) { Ok(s.to_string()) } else { Err(Bad("characters")) }
    }
    fn name(&mut self) -> Result<String, Bad> {
        self.str(MAX_NAME, Text::Free, false)
    }
    fn model(&mut self) -> Result<String, Bad> {
        self.str(MAX_MODEL, Text::Ident, false)
    }
    fn state(&mut self) -> Result<PlayerState, Bad> {
        let (pos, heading, vel, m) = (self.v3(WORLD)?, self.heading()?, self.v3(MAX_SPEED)?, self.u8()?);
        Ok(PlayerState { pos, heading, vel, mv: Move::from_u8(m & !AIR).ok_or(Bad("move"))?, air: m & AIR != 0, anim: self.u32()?, health: self.u16()?, weapon: self.u32()?, vehicle: self.u64()?, outfit: self.u32()?, ride: self.u16()?, seat: {
            let s = self.u8()? as i8;
            if (-1..=8).contains(&s) { s } else { return Err(Bad("seat")) }
        }, aim: {
            let a = self.u8()?;
            if a <= 2 { a } else { return Err(Bad("aim")) }
        }, aim_at: self.v3(WORLD)?, shots: self.u8()?, t: self.u32()? })
    }
    fn anim(&mut self) -> Result<String, Bad> {
        let s = self.str(MAX_ANIM, Text::Free, true)?;
        if anim_ok(&s) { Ok(s) } else { Err(Bad("characters")) }
    }
    fn roster(&mut self) -> Result<Roster, Bad> {
        Ok(Roster { slot: self.slot()?, name: self.name()?, model: self.model()? })
    }
}

pub fn decode(b: &[u8]) -> Result<Envelope, Bad> {
    decode_as(b, VERSION)
}

/// `decode` for a session that runs `version` (see `encode_as`).
pub fn decode_as(b: &[u8], version: u8) -> Result<Envelope, Bad> {
    if b.len() > MAX_PLAIN {
        return Err(Bad("too big"));
    }
    let mut r = R(b);
    if r.take(2)? != MAGIC {
        return Err(Bad("magic"));
    }
    if r.u8()? != version {
        return Err(Bad("version"));
    }
    let (session, counter) = (r.u32()?, r.u64()?);
    let t = r.u8()?;
    let msg = match t {
        1 => Msg::HostHello { name: r.name()?, model: r.model()?, instance: r.u64()? },
        2 => Msg::Join { name: r.name()?, model: r.model()? },
        3 => {
            let n = r.count(MAX_PLAYERS)?;
            Msg::Welcome { roster: (0..n).map(|_| r.roster()).collect::<Result<_, _>>()? }
        }
        4 => Msg::Refused { why: r.str(MAX_WHY, Text::Free, true)? },
        5 => Msg::PeerJoin(r.roster()?),
        6 => Msg::PeerLeave { slot: r.slot()? },
        7 => Msg::Chat { text: r.str(MAX_CHAT, Text::Free, false)? },
        8 => Msg::ChatFrom { slot: r.slot()?, text: r.str(MAX_CHAT, Text::Free, false)? },
        9 => Msg::Skin { model: r.model()? },
        10 => Msg::SkinOf { slot: r.slot()?, model: r.model()? },
        11 => Msg::Anim { name: r.anim()? },
        12 => Msg::AnimOf { slot: r.slot()?, name: r.anim()? },
        13 => Msg::State(r.state()?),
        14 => {
            let n = r.count(MAX_PLAYERS)?;
            Msg::States((0..n).map(|_| Ok((r.slot()?, r.state()?))).collect::<Result<_, _>>()?)
        }
        15 => {
            let (hour, minute, second, weather) = (r.u8()?, r.u8()?, r.u8()?, r.u32()?);
            if hour > 23 || minute > 59 || second > 59 {
                return Err(Bad("clock"));
            }
            Msg::World { hour, minute, second, weather }
        }
        16 => {
            let t = r.u32()?;
            let n = r.count(MAX_ENTS_PER_FRAME)?;
            Msg::Peds(t, (0..n).map(|_| Ok(EntPed { id: r.id(MAX_PEDS)?, model: r.u64()?, pos: r.v3(WORLD)?, heading: r.heading()?, vel: r.v3(MAX_SPEED)?, mv: r.mv()? })).collect::<Result<_, _>>()?)
        }
        17 => {
            let t = r.u32()?;
            let n = r.count(MAX_ENTS_PER_FRAME)?;
            Msg::Vehs(t, (0..n).map(|_| Ok(EntVeh { id: r.id(MAX_VEHS)?, model: r.u64()?, pos: r.v3(WORLD)?, heading: r.heading()?, vel: r.v3(MAX_SPEED)?, driver: r.driver()?, colour: [r.u32()?, r.u32()?] })).collect::<Result<_, _>>()?)
        }
        18 => match r.u8()? {
            1 => Msg::Request(Request::SpawnCar { model: r.u64()?, pos: r.v3(WORLD)?, heading: r.heading()? }),
            _ => return Err(Bad("request")),
        },
        19 => Msg::Bye,
        22 => Msg::Look { look: r.look()? },
        23 => Msg::LookOf { slot: r.slot()?, look: r.look()? },
        24 => Msg::Interest { peds: r.u64()?, vehs: r.u32()? },
        20 | 21 => {
            let (slot, amount, weapon) = (r.slot()?, r.u16()?, r.u32()?);
            if amount == 0 || amount > MAX_HIT {
                return Err(Bad("hit"));
            }
            if t == 20 { Msg::Hit { target: slot, amount, weapon } } else { Msg::HitYou { by: slot, amount, weapon } }
        }
        _ => return Err(Bad("type")),
    };
    if !r.0.is_empty() {
        return Err(Bad("trailing bytes"));
    }
    Ok(Envelope { session, counter, msg })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn st() -> PlayerState {
        PlayerState { pos: [1.0, -2.5, 30.0], heading: 90.0, vel: [0.5, 0.0, 0.0], mv: Move::Walk, air: true, anim: 7, health: 200, weapon: 0xdead_beef, vehicle: 0, outfit: 0x1234_5678, ride: 3, seat: 0, aim: 2, aim_at: [4.0, 5.0, 31.0], shots: 200, t: 123_456 }
    }

    fn all() -> Vec<Msg> {
        let r = Roster { slot: 3, name: "Zed ünï".into(), model: "jason".into() };
        vec![
            Msg::HostHello { name: "Host".into(), model: "jason".into(), instance: 0x0123_4567_89ab_cdef },
            Msg::Join { name: "Joe".into(), model: "a_m_y_x".into() },
            Msg::Welcome { roster: vec![r.clone(), Roster { slot: 0, ..r.clone() }] },
            Msg::Refused { why: "full".into() },
            Msg::PeerJoin(r),
            Msg::PeerLeave { slot: 15 },
            Msg::Chat { text: "hi there".into() },
            Msg::ChatFrom { slot: 1, text: "yo".into() },
            Msg::Skin { model: "lucia".into() },
            Msg::SkinOf { slot: 2, model: "lucia".into() },
            Msg::Anim { name: "twerk:3".into() },
            Msg::AnimOf { slot: 2, name: String::new() },
            Msg::State(st()),
            Msg::States(vec![(0, st()), (5, st())]),
            Msg::World { hour: 23, minute: 59, second: 0, weather: 42 },
            Msg::Peds(77, vec![EntPed { id: 9, model: 1, pos: [1.0; 3], heading: 0.0, vel: [0.0; 3], mv: Move::Run }]),
            Msg::Vehs(78, vec![EntVeh { id: 4, model: 2, pos: [1.0; 3], heading: 180.0, vel: [9.0, 0.0, 0.0], driver: 9, colour: [0xff0000, 0x00ff00] }]),
            Msg::Request(Request::SpawnCar { model: 5, pos: [0.0; 3], heading: 1.0 }),
            Msg::Bye,
            Msg::Hit { target: 0, amount: 25, weapon: 7 },
            Msg::HitYou { by: 3, amount: 1000, weapon: 0 },
            Msg::Look { look: format!("S=7444/5555;K={}", vec!["1a:2"; 96].join(",")) },
            Msg::LookOf { slot: 2, look: "K=".into() },
            Msg::Interest { peds: 1 << 63 | 5, vehs: 1 << 31 },
        ]
    }

    #[test]
    fn every_message_round_trips() {
        for (i, msg) in all().into_iter().enumerate() {
            let e = Envelope { session: 0x1234_5678, counter: i as u64 + 1, msg };
            assert_eq!(decode(&encode(&e)), Ok(e));
        }
    }

    #[test]
    fn every_truncation_and_extension_is_refused() {
        for msg in all() {
            let b = encode(&Envelope { session: 1, counter: 1, msg });
            for n in 0..b.len() {
                assert!(decode(&b[..n]).is_err(), "truncated to {n}");
            }
            let mut long = b.clone();
            long.push(0);
            assert_eq!(decode(&long), Err(Bad("trailing bytes")));
        }
    }

    fn with(msg: Msg, patch: impl FnOnce(&mut Vec<u8>)) -> Result<Envelope, Bad> {
        let mut b = encode(&Envelope { session: 1, counter: 1, msg });
        patch(&mut b);
        decode(&b)
    }

    #[test]
    fn bad_fields_are_refused() {
        const H: usize = 2 + 1 + 4 + 8; // header before the type byte
        assert_eq!(with(Msg::Bye, |b| b[0] = b'X'), Err(Bad("magic")));
        assert_eq!(with(Msg::Bye, |b| b[2] = 9), Err(Bad("version")));
        assert_eq!(with(Msg::Bye, |b| b[H] = 200), Err(Bad("type")));
        assert_eq!(with(Msg::PeerLeave { slot: 1 }, |b| b[H + 1] = 16), Err(Bad("slot")));
        // NaN x in a state
        assert_eq!(with(Msg::State(st()), |b| b[H + 1..H + 5].copy_from_slice(&f32::NAN.to_le_bytes())), Err(Bad("float")));
        assert_eq!(with(Msg::State(st()), |b| b[H + 1..H + 5].copy_from_slice(&1e9f32.to_le_bytes())), Err(Bad("float")));
        // move state byte is after pos, heading, vel
        assert_eq!(with(Msg::State(st()), |b| b[H + 1 + 28] = 6), Err(Bad("move")));
        assert_eq!(with(Msg::State(st()), |b| b[H + 1 + 28] = 0x86), Err(Bad("move")), "in the air, and no such move");
        // the same byte carries "in the air" in its top bit
        let grounded = with(Msg::State(st()), |b| b[H + 1 + 28] &= 0x7f).unwrap();
        assert_eq!(grounded.msg, Msg::State(PlayerState { air: false, ..st() }));
        assert_eq!(with(Msg::World { hour: 1, minute: 2, second: 3, weather: 0 }, |b| b[H + 1] = 24), Err(Bad("clock")));
        assert_eq!(with(Msg::States(vec![]), |b| b[H + 1] = 17), Err(Bad("count")));
        assert_eq!(with(Msg::Peds(0, vec![]), |b| b[H + 5] = 33), Err(Bad("count")));
        let ped = EntPed { id: 1, ..EntPed::default() };
        assert_eq!(with(Msg::Peds(0, vec![ped]), |b| b[H + 6..H + 8].copy_from_slice(&(MAX_PEDS as u16).to_le_bytes())), Err(Bad("id")), "ids stay in the budget");
        let veh = EntVeh { id: 1, driver: NO_DRIVER, ..EntVeh::default() };
        assert_eq!(with(Msg::Vehs(0, vec![veh]), |b| b[H + 6..H + 8].copy_from_slice(&(MAX_VEHS as u16).to_le_bytes())), Err(Bad("id")));
        assert_eq!(with(Msg::Vehs(0, vec![veh]), |b| b[H + 6 + 2 + 8 + 28..H + 6 + 2 + 8 + 30].copy_from_slice(&(MAX_PEDS as u16).to_le_bytes())), Err(Bad("id")), "a driver out of the budget");
        assert_eq!(with(Msg::Chat { text: "a".into() }, |b| b[H + 2] = 0x07), Err(Bad("characters")), "control char");
        assert_eq!(with(Msg::Chat { text: "a".into() }, |b| b[H + 2] = 0xff), Err(Bad("utf8")));
        assert_eq!(with(Msg::Chat { text: " ".into() }, |_| {}), Err(Bad("characters")), "blank chat");
        assert_eq!(with(Msg::Skin { model: "ab".into() }, |b| b[H + 2] = b'/'), Err(Bad("characters")), "model path");
        assert_eq!(with(Msg::Skin { model: "ab".into() }, |b| b[H + 1] = 33), Err(Bad("long string")));
        assert_eq!(with(Msg::Request(Request::SpawnCar { model: 1, pos: [0.0; 3], heading: 0.0 }), |b| b[H + 1] = 2), Err(Bad("request")));
        assert_eq!(decode(&vec![0; MAX_PLAIN + 1]), Err(Bad("too big")));
        assert_eq!(with(Msg::Hit { target: 1, amount: 5, weapon: 0 }, |b| b[H + 2..H + 4].copy_from_slice(&0u16.to_le_bytes())), Err(Bad("hit")), "no damage");
        assert_eq!(with(Msg::Look { look: "K=1:1".into() }, |b| b[H + 3] = b'<'), Err(Bad("characters")), "look text checked");
        assert_eq!(with(Msg::Hit { target: 1, amount: 5, weapon: 0 }, |b| b[H + 2..H + 4].copy_from_slice(&5000u16.to_le_bytes())), Err(Bad("hit")), "too much");
    }

    /// A small deterministic generator (tests only).
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
    }

    #[test]
    fn random_and_mutated_frames_never_panic_and_never_parse_loosely() {
        let mut r = Rng(0x9e37_79b9_7f4a_7c15);
        // pure noise, with and without a valid header
        for i in 0..20_000 {
            let n = (r.next() % 300) as usize;
            let mut b: Vec<u8> = (0..n).map(|_| r.next() as u8).collect();
            if i % 2 == 0 && n >= 16 {
                b[..2].copy_from_slice(&MAGIC);
                b[2] = VERSION;
                b[15] = (r.next() % 27) as u8;
            }
            if let Ok(e) = decode(&b) {
                // whatever parses must be exactly what its own encoding says
                assert_eq!(encode(&e), b, "a frame that parses re-encodes to itself");
            }
        }
        // every message with one to three bytes changed
        for msg in all() {
            let good = encode(&Envelope { session: 9, counter: 9, msg });
            for _ in 0..2_000 {
                let mut b = good.clone();
                for _ in 0..1 + r.next() % 3 {
                    let i = (r.next() as usize) % b.len();
                    b[i] = r.next() as u8;
                }
                if let Ok(e) = decode(&b) {
                    assert_eq!(decode(&encode(&e)), Ok(e), "a changed frame that parses is still a clean message");
                }
            }
        }
    }

    #[test]
    fn frames_sent_as_datagrams_fit_one() {
        let peds = (0..PEDS_PER_FRAME as u16).map(|id| EntPed { id, ..EntPed::default() }).collect();
        let vehs = (0..VEHS_PER_FRAME as u16).map(|id| EntVeh { id, ..EntVeh::default() }).collect();
        let states = (0..PARTY_CAP as u8).map(|s| (s, st())).collect();
        for msg in [Msg::Peds(1, peds), Msg::Vehs(1, vehs), Msg::States(states)] {
            let n = encode(&Envelope { session: 1, counter: 1, msg }).len() + crate::crypto::OVERHEAD + 1;
            assert!(n <= 1100, "{n} bytes");
        }
    }

    #[test]
    fn the_version_of_a_frame_is_readable_whatever_it_is() {
        let mut b = encode(&Envelope { session: 1, counter: 1, msg: Msg::Bye });
        assert_eq!(version_of(&b), Some(VERSION));
        b[2] = 9;
        assert_eq!(version_of(&b), Some(9));
        assert_eq!(decode(&b), Err(Bad("version")));
        assert_eq!(version_of(b"XY\x03"), None);
        assert_eq!(version_of(b"AM"), None);
    }

    #[test]
    fn long_text_is_cut_on_a_char_boundary() {
        let e = Envelope { session: 1, counter: 1, msg: Msg::Chat { text: "é".repeat(150) } };
        let Msg::Chat { text } = decode(&encode(&e)).unwrap().msg else { panic!() };
        assert_eq!(text, "é".repeat(100));
        assert!(!text_ok("bidi \u{202e}trick"));
    }

    #[test]
    fn full_frames_fit() {
        let peds = (0..MAX_ENTS_PER_FRAME as u16).map(|id| EntPed { id, ..EntPed::default() }).collect();
        let vehs = (0..MAX_ENTS_PER_FRAME as u16).map(|id| EntVeh { id, ..EntVeh::default() }).collect();
        let states = (0..MAX_PLAYERS as u8).map(|s| (s, st())).collect();
        for msg in [Msg::Peds(1, peds), Msg::Vehs(1, vehs), Msg::States(states)] {
            let n = encode(&Envelope { session: 1, counter: 1, msg }).len();
            assert!(n + crate::crypto::OVERHEAD + 1 < 4200, "{n} bytes");
        }
        assert_eq!(Move::from_speed(0.0), Move::Idle);
        assert_eq!(Move::from_speed(1.5), Move::Walk);
        assert_eq!(Move::from_speed(4.0), Move::Run);
        assert_eq!(Move::from_speed(7.0), Move::Sprint);
    }
}
