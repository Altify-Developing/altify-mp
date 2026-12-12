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
/// of what is in that interest, so what left it is removed at once; mirror frames are quantised
/// (positions from an anchor in each frame, small integers for heading and speed), an entity's
/// model, driver and paint go until the joiner has acknowledged them, and unchanged entities are
/// left out (`Mirror`, `MirrorAck` replace `Peds`, `Vehs`). Player states are quantised too
/// (`W::state`): position in 1/128 m, heading in 65536ths of a turn, velocity in 1/64 m/s, the
/// aim point from the position, and fields that are zero left out behind a flags byte.
/// 7: a joiner can share a car it made, with a stable id, and say when that car is gone. The
/// host keeps the owner's copy out of the mirror it sends back to that owner.
pub const VERSION: u8 = 7;
/// The bit of a state's move byte that says "in the air".
const AIR: u8 = 0x80;
/// A state's position steps a metre (in 24 bits each: up to 65 km), velocity and aim point steps.
const STATE_POS: f32 = 128.0;
const STATE_VEL: f32 = 64.0;
const STATE_AIM: f32 = 64.0;
/// Which of a state's fields follow (the others are zero).
const S_ANIM: u8 = 1;
const S_WEAPON: u8 = 2;
const S_VEHICLE: u8 = 4;
const S_OUTFIT: u8 = 8;
const S_RIDE: u8 = 16;
const S_AIM: u8 = 32;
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
/// Mirrored entities per frame at most (what the parser accepts). The host fills a frame up to
/// MIRROR_BYTES of entities, so a frame fits one datagram (about 1,100 bytes).
pub const MAX_ENTS_PER_FRAME: usize = 64;
pub const MIRROR_BYTES: usize = 900;
/// Mirror positions are in 1/POS_UNIT m from the frame's anchor, which is in ANCHOR_UNIT m.
pub const POS_UNIT: f32 = 64.0;
pub const ANCHOR_UNIT: i32 = 2;
/// A mirrored car without a mirrored driver (in a mirror frame).
pub const NO_SEAT: u8 = 0xff;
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
    /// The joiner that made this car, when the host made it for a shared car. Not on the wire:
    /// it keeps the host from sending a car back to the player that already has it.
    pub owner: Option<u8>,
}

/// What does not change while an entity is mirrored: its model, and for a car its mirrored driver
/// (NO_SEAT for none) and paint. A person has NO_SEAT and no paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Statics {
    pub model: u64,
    pub driver: u8,
    pub colour: [u32; 2],
}

/// An entity's fixed part, or a check byte of it (the joiner has it already).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fixed {
    Full(Statics),
    Tag(u8),
}

/// The check byte of a model: a joiner drops a sample whose model is not the one it holds.
pub fn tag_of(model: u64) -> u8 {
    model.to_le_bytes().iter().fold(0x5a, |a, b| a.rotate_left(1) ^ b)
}

/// One mirrored entity in a frame, quantised: position from the frame's anchor (1/POS_UNIT m),
/// heading in 256ths of a turn, velocity in steps of 1/8 m/s (people) or 1/2 m/s (cars).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MEnt {
    pub veh: bool,
    pub id: u8,
    pub fixed: Fixed,
    pub pos: [i16; 3],
    pub heading: u8,
    pub vel: [i8; 3],
}

/// A part of the mirrored world for one joiner, readable on its own: its clock and number, the
/// anchor, the joiner's whole interest (a bit per stream id), and the entities in it that changed.
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct MirrorFrame {
    /// The host's clock (ms, wraps) of the snapshot.
    pub t: u32,
    pub seq: u16,
    /// In ANCHOR_UNIT m.
    pub anchor: [i16; 3],
    pub peds: u64,
    pub vehs: u32,
    pub ents: Vec<MEnt>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Roster {
    pub slot: u8,
    pub name: String,
    pub model: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// A car the joiner asked for with `/mpcar`, for the host to make in its world.
    SpawnCar { model: u64, pos: [f32; 3], heading: f32 },
    /// A car the joiner made in its own world (the trainer spawns it), which the host makes too.
    /// `id` is stable for that car for this session.
    ShareCar { id: u16, model: u64, pos: [f32; 3], heading: f32 },
    /// The car with that id is gone (removed, destroyed, or the player got in it).
    UnshareCar { id: u16 },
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
    /// Host to a joiner: a part of the mirrored world (its whole interest in the mask).
    Mirror(MirrorFrame),
    /// Joiner to host: the newest mirror frame it got, and which of the 32 before it.
    MirrorAck { seq: u16, bits: u32 },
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
    /// Host to a joiner: the shared car `id` is gone, so the joiner's own copy goes too.
    SharedCarGone { id: u16 },
    /// The dev link (`/mpdev`, `/mpdiag`, the build line on join): text for the maintainers'
    /// logs, relayed by the host. Never a command: the receiver only writes it down. A new type
    /// (28) in protocol 7: an older build refuses it as an unknown type and logs one line.
    Dev(Dev),
}

/// What a dev link message is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DevKind {
    /// `/mpdev <text>`: a note for everyone's dev link log.
    Note = 1,
    /// `/mpdiag`: please send me your diagnostic snapshot.
    Ask = 2,
    /// A part of a diagnostic snapshot (answer to `Ask`).
    Diag = 3,
    /// On join: the sender's build (version, protocol, DLL hash prefix).
    Build = 4,
}

impl DevKind {
    pub fn from_u8(v: u8) -> Option<Self> {
        Some(match v {
            1 => DevKind::Note,
            2 => DevKind::Ask,
            3 => DevKind::Diag,
            4 => DevKind::Build,
            _ => return None,
        })
    }
}

/// Longest text in one dev link message (a frame stays well under MAX_PLAIN).
pub const MAX_DEV: usize = 3000;
/// Most parts of one dev link text (a diagnostic snapshot): MAX_DEV_PARTS * MAX_DEV bytes.
pub const MAX_DEV_PARTS: u8 = 16;
/// `Dev::to` for everyone.
pub const DEV_ALL: u8 = 0xff;

#[derive(Clone, Debug, PartialEq)]
pub struct Dev {
    /// A slot, or DEV_ALL.
    pub to: u8,
    /// The sender's slot. The host sets it from the connection it came on, whatever it says.
    pub from: u8,
    pub kind: DevKind,
    /// Which text the part belongs to (a snapshot number), and the part of how many.
    pub id: u16,
    pub part: u8,
    pub parts: u8,
    pub text: String,
}

/// Dev link text: printable, line breaks allowed, no other control or direction characters.
pub fn dev_text_ok(s: &str) -> bool {
    s.len() <= MAX_DEV && s.split('\n').all(text_ok)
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
    /// A player state, quantised (see VERSION 6): about 30 bytes for a player walking, 72 before.
    fn state(&mut self, s: &PlayerState) {
        let pos = s.pos.map(|c| (c * STATE_POS).round().clamp(-8_388_607.0, 8_388_607.0) as i32);
        let at = pos.map(|c| c as f32 / STATE_POS);
        let aim = [0, 1, 2].map(|i| ((s.aim_at[i] - at[i]) * STATE_AIM).round()).map(|o| (o.abs() <= 32_767.0).then_some(o as i16));
        let aim = if s.aim != 0 && aim.iter().all(Option::is_some) { Some((s.aim.min(2), aim.map(|o| o.unwrap_or(0)))) } else { None };
        let ride = s.ride != 0 || s.seat != 0;
        let flags = [(s.anim != 0, S_ANIM), (s.weapon != 0, S_WEAPON), (s.vehicle != 0, S_VEHICLE), (s.outfit != 0, S_OUTFIT), (ride, S_RIDE), (aim.is_some(), S_AIM)].iter().filter(|f| f.0).fold(0, |a, f| a | f.1);
        for c in pos {
            self.0.extend_from_slice(&c.to_le_bytes()[..3]);
        }
        self.u16((s.heading.rem_euclid(360.0) * 8192.0 / 45.0).round() as u32 as u16);
        s.vel.iter().for_each(|&v| self.u16((v * STATE_VEL).round().clamp(-32_767.0, 32_767.0) as i16 as u16));
        self.u8(s.mv as u8 | if s.air { AIR } else { 0 });
        self.u8(flags);
        self.u16(s.health);
        if s.anim != 0 {
            self.u32(s.anim);
        }
        if s.weapon != 0 {
            self.u32(s.weapon);
        }
        if s.vehicle != 0 {
            self.u64(s.vehicle);
        }
        if s.outfit != 0 {
            self.u32(s.outfit);
        }
        if ride {
            self.u16(s.ride);
            self.u8(s.seat as u8);
        }
        if let Some((a, off)) = aim {
            self.u8(a);
            off.iter().for_each(|&o| self.u16(o as u16));
        }
        self.u8(s.shots);
        self.u32(s.t);
    }
    fn ment(&mut self, e: &MEnt) {
        self.u8(e.id & 63 | u8::from(e.veh) << 6 | u8::from(matches!(e.fixed, Fixed::Full(_))) << 7);
        match e.fixed {
            Fixed::Full(s) => {
                self.u64(s.model);
                if e.veh {
                    self.u8(s.driver);
                    self.u32(s.colour[0]);
                    self.u32(s.colour[1]);
                }
            }
            Fixed::Tag(t) => self.u8(t),
        }
        e.pos.iter().for_each(|&p| self.u16(p as u16));
        self.u8(e.heading);
        e.vel.iter().for_each(|&v| self.u8(v as u8));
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
        Msg::Mirror(f) => {
            w.u8(25);
            w.u32(f.t);
            w.u16(f.seq);
            f.anchor.iter().for_each(|&a| w.u16(a as u16));
            w.u64(f.peds);
            w.u32(f.vehs);
            w.u8(f.ents.len().min(MAX_ENTS_PER_FRAME) as u8);
            f.ents.iter().take(MAX_ENTS_PER_FRAME).for_each(|e| w.ment(e));
        }
        Msg::MirrorAck { seq, bits } => {
            w.u8(26);
            w.u16(*seq);
            w.u32(*bits);
        }
        Msg::Request(Request::SpawnCar { model, pos, heading }) => {
            w.u8(18);
            w.u8(1);
            w.u64(*model);
            w.v3(*pos);
            w.f32(*heading);
        }
        Msg::Request(Request::ShareCar { id, model, pos, heading }) => {
            w.u8(18);
            w.u8(2);
            w.u16(*id);
            w.u64(*model);
            w.v3(*pos);
            w.f32(*heading);
        }
        Msg::Request(Request::UnshareCar { id }) => {
            w.u8(18);
            w.u8(3);
            w.u16(*id);
        }
        Msg::SharedCarGone { id } => {
            w.u8(27);
            w.u16(*id);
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
        Msg::HitYou { by, amount, weapon } => {
            w.u8(21);
            w.u8(*by);
            w.u16(*amount);
            w.u32(*weapon);
        }
        Msg::Dev(d) => {
            w.u8(28);
            w.u8(d.to);
            w.u8(d.from);
            w.u8(d.kind as u8);
            w.u16(d.id);
            w.u8(d.part);
            w.u8(d.parts);
            let mut end = d.text.len().min(MAX_DEV);
            while !d.text.is_char_boundary(end) {
                end -= 1;
            }
            w.u16(end as u16);
            w.0.extend_from_slice(&d.text.as_bytes()[..end]);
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
    fn nonzero_u16(&mut self) -> Result<u16, Bad> {
        let v = self.u16()?;
        if v == 0 { Err(Bad("zero")) } else { Ok(v) }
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
    fn i16(&mut self) -> Result<i16, Bad> {
        Ok(self.u16()? as i16)
    }
    fn mirror(&mut self) -> Result<MirrorFrame, Bad> {
        let (t, seq) = (self.u32()?, self.u16()?);
        let anchor = [self.i16()?, self.i16()?, self.i16()?];
        if anchor.iter().any(|&a| (i32::from(a) * ANCHOR_UNIT).abs() as f32 > WORLD) {
            return Err(Bad("anchor"));
        }
        let (peds, vehs) = (self.u64()?, self.u32()?);
        let n = self.count(MAX_ENTS_PER_FRAME)?;
        let (mut seen_p, mut seen_v) = (0u64, 0u32);
        let mut ents = Vec::with_capacity(n);
        for _ in 0..n {
            let b = self.u8()?;
            let (id, veh, full) = (b & 63, b & 64 != 0, b & 128 != 0);
            // a mirrored entity's id: the host numbers them 0..budget, so a joiner never keeps
            // more mirrors than the budgets, whatever a host sends; and only once, in the interest
            let (inside, twice) = if veh {
                if usize::from(id) >= MAX_VEHS {
                    return Err(Bad("id"));
                }
                let was = seen_v;
                seen_v |= 1 << id;
                (vehs >> id & 1 == 1, was >> id & 1 == 1)
            } else {
                let was = seen_p;
                seen_p |= 1 << id;
                (peds >> id & 1 == 1, was >> id & 1 == 1)
            };
            if !inside || twice {
                return Err(Bad("id"));
            }
            let fixed = if full {
                let model = self.u64()?;
                let (driver, colour) = if veh { (self.u8()?, [self.u32()?, self.u32()?]) } else { (NO_SEAT, [0; 2]) };
                if driver != NO_SEAT && usize::from(driver) >= MAX_PEDS {
                    return Err(Bad("id"));
                }
                Fixed::Full(Statics { model, driver, colour })
            } else {
                Fixed::Tag(self.u8()?)
            };
            let pos = [self.i16()?, self.i16()?, self.i16()?];
            let heading = self.u8()?;
            let vel = [self.u8()? as i8, self.u8()? as i8, self.u8()? as i8];
            ents.push(MEnt { veh, id, fixed, pos, heading, vel });
        }
        Ok(MirrorFrame { t, seq, anchor, peds, vehs, ents })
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
    /// A field that is there only when its flag is, and then never zero (one way to say a thing).
    fn nonzero<T: Default + PartialEq>(&mut self, on: bool, read: impl FnOnce(&mut Self) -> Result<T, Bad>) -> Result<T, Bad> {
        if !on {
            return Ok(T::default());
        }
        let v = read(self)?;
        if v == T::default() { Err(Bad("zero")) } else { Ok(v) }
    }
    fn state(&mut self) -> Result<PlayerState, Bad> {
        let mut pos = [0f32; 3];
        for c in pos.iter_mut() {
            let b = self.take(3)?;
            let v = (i32::from_le_bytes([b[0], b[1], b[2], 0]) << 8 >> 8) as f32 / STATE_POS;
            if v.abs() > WORLD {
                return Err(Bad("float"));
            }
            *c = v;
        }
        let heading = f32::from(self.u16()?) * 45.0 / 8192.0;
        let mut vel = [0f32; 3];
        for v in vel.iter_mut() {
            *v = f32::from(self.i16()?) / STATE_VEL;
            if v.abs() > MAX_SPEED {
                return Err(Bad("float"));
            }
        }
        let m = self.u8()?;
        let mv = Move::from_u8(m & !AIR).ok_or(Bad("move"))?;
        let flags = self.u8()?;
        if flags & !(S_ANIM | S_WEAPON | S_VEHICLE | S_OUTFIT | S_RIDE | S_AIM) != 0 {
            return Err(Bad("flags"));
        }
        let health = self.u16()?;
        let anim = self.nonzero(flags & S_ANIM != 0, |r| r.u32())?;
        let weapon = self.nonzero(flags & S_WEAPON != 0, |r| r.u32())?;
        let vehicle = self.nonzero(flags & S_VEHICLE != 0, |r| r.u64())?;
        let outfit = self.nonzero(flags & S_OUTFIT != 0, |r| r.u32())?;
        let (ride, seat) = self.nonzero(flags & S_RIDE != 0, |r| {
            let ride = r.u16()?;
            let s = r.u8()? as i8;
            if (-1..=8).contains(&s) { Ok((ride, s)) } else { Err(Bad("seat")) }
        })?;
        let (aim, aim_at) = if flags & S_AIM != 0 {
            let a = self.u8()?;
            if !(1..=2).contains(&a) {
                return Err(Bad("aim"));
            }
            let mut at = [0f32; 3];
            for i in 0..3 {
                at[i] = pos[i] + f32::from(self.i16()?) / STATE_AIM;
                if at[i].abs() > WORLD {
                    return Err(Bad("float"));
                }
            }
            (a, at)
        } else {
            (0, [0.0; 3])
        };
        Ok(PlayerState { pos, heading, vel, mv, air: m & AIR != 0, anim, health, weapon, vehicle, outfit, ride, seat, aim, aim_at, shots: self.u8()?, t: self.u32()? })
    }
    fn anim(&mut self) -> Result<String, Bad> {
        let s = self.str(MAX_ANIM, Text::Free, true)?;
        if anim_ok(&s) { Ok(s) } else { Err(Bad("characters")) }
    }
    fn roster(&mut self) -> Result<Roster, Bad> {
        Ok(Roster { slot: self.slot()?, name: self.name()?, model: self.model()? })
    }
    fn dev(&mut self) -> Result<Dev, Bad> {
        let to = self.u8()?;
        if to != DEV_ALL && usize::from(to) >= MAX_PLAYERS {
            return Err(Bad("slot"));
        }
        let from = self.slot()?;
        let kind = DevKind::from_u8(self.u8()?).ok_or(Bad("dev kind"))?;
        let (id, part, parts) = (self.u16()?, self.u8()?, self.u8()?);
        if parts == 0 || parts > MAX_DEV_PARTS || part >= parts {
            return Err(Bad("dev part"));
        }
        let n = usize::from(self.u16()?);
        if n > MAX_DEV {
            return Err(Bad("long string"));
        }
        let text = std::str::from_utf8(self.take(n)?).map_err(|_| Bad("utf8"))?;
        if !dev_text_ok(text) {
            return Err(Bad("characters"));
        }
        Ok(Dev { to, from, kind, id, part, parts, text: text.to_string() })
    }
}

/// A state as it comes out at the other end (quantised): what the smoothing simulations feed on.
pub fn wire_state(s: PlayerState) -> PlayerState {
    match decode(&encode(&Envelope { session: 0, counter: 1, msg: Msg::State(s) })).map(|e| e.msg) {
        Ok(Msg::State(s)) => s,
        _ => s,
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
        25 => Msg::Mirror(r.mirror()?),
        26 => Msg::MirrorAck { seq: r.u16()?, bits: r.u32()? },
        18 => match r.u8()? {
            1 => Msg::Request(Request::SpawnCar { model: r.u64()?, pos: r.v3(WORLD)?, heading: r.heading()? }),
            2 => Msg::Request(Request::ShareCar { id: r.nonzero_u16()?, model: r.u64()?, pos: r.v3(WORLD)?, heading: r.heading()? }),
            3 => Msg::Request(Request::UnshareCar { id: r.nonzero_u16()? }),
            _ => return Err(Bad("request")),
        },
        27 => Msg::SharedCarGone { id: r.nonzero_u16()? },
        19 => Msg::Bye,
        22 => Msg::Look { look: r.look()? },
        23 => Msg::LookOf { slot: r.slot()?, look: r.look()? },
        20 | 21 => {
            let (slot, amount, weapon) = (r.slot()?, r.u16()?, r.u32()?);
            if amount == 0 || amount > MAX_HIT {
                return Err(Bad("hit"));
            }
            if t == 20 { Msg::Hit { target: slot, amount, weapon } } else { Msg::HitYou { by: slot, amount, weapon } }
        }
        28 => Msg::Dev(r.dev()?),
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

    fn frame() -> MirrorFrame {
        let ped = MEnt { veh: false, id: 63, fixed: Fixed::Full(Statics { model: 0xabc, driver: NO_SEAT, colour: [0; 2] }), pos: [-32768, 0, 32767], heading: 255, vel: [-128, 0, 127] };
        let car = MEnt { veh: true, id: 31, fixed: Fixed::Full(Statics { model: 2, driver: 63, colour: [0xff0000, 0x00ff00] }), pos: [1, 2, 3], heading: 64, vel: [9, 0, 0] };
        let moved = MEnt { veh: true, id: 0, fixed: Fixed::Tag(0x7f), pos: [100, -100, 5], heading: 0, vel: [0; 3] };
        MirrorFrame { t: 77, seq: 9, anchor: [500, -12, 15], peds: 1 << 63 | 1, vehs: 1 << 31 | 1, ents: vec![ped, car, moved] }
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
            Msg::Mirror(frame()),
            Msg::Mirror(MirrorFrame { t: 1, seq: 2, anchor: [-25_000, 0, 25_000], ..MirrorFrame::default() }),
            Msg::MirrorAck { seq: 65_535, bits: 0x8000_0001 },
            Msg::Request(Request::SpawnCar { model: 5, pos: [0.0; 3], heading: 1.0 }),
            Msg::Request(Request::ShareCar { id: 7, model: 5, pos: [1.0, 2.0, 3.0], heading: 1.0 }),
            Msg::Request(Request::UnshareCar { id: 7 }),
            Msg::SharedCarGone { id: 7 },
            Msg::Bye,
            Msg::Hit { target: 0, amount: 25, weapon: 7 },
            Msg::HitYou { by: 3, amount: 1000, weapon: 0 },
            Msg::Look { look: format!("S=7444/5555;K={}", vec!["1a:2"; 96].join(",")) },
            Msg::LookOf { slot: 2, look: "K=".into() },
            Msg::Dev(Dev { to: DEV_ALL, from: 2, kind: DevKind::Note, id: 0, part: 0, parts: 1, text: "puppet lags ünï".into() }),
            Msg::Dev(Dev { to: 0, from: 15, kind: DevKind::Diag, id: 65_535, part: 15, parts: 16, text: format!("line one\n{}", "x".repeat(MAX_DEV - 9)) }),
            Msg::Dev(Dev { to: 3, from: 0, kind: DevKind::Ask, id: 1, part: 0, parts: 1, text: String::new() }),
        ]
    }

    fn dev_frame(to: u8, from: u8, kind: u8, part: u8, parts: u8, text: &[u8]) -> Vec<u8> {
        let mut b = encode(&Envelope { session: 1, counter: 1, msg: Msg::Bye });
        b.pop();
        b.extend_from_slice(&[28, to, from, kind, 1, 0, part, parts]);
        b.extend_from_slice(&(text.len() as u16).to_le_bytes());
        b.extend_from_slice(text);
        b
    }

    #[test]
    fn dev_messages_are_checked_like_every_other() {
        assert!(matches!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, b"ok")).map(|e| e.msg), Ok(Msg::Dev(_))));
        assert_eq!(decode(&dev_frame(16, 1, 1, 0, 1, b"x")), Err(Bad("slot")), "to: a slot or everyone");
        assert_eq!(decode(&dev_frame(DEV_ALL, DEV_ALL, 1, 0, 1, b"x")), Err(Bad("slot")), "from: a slot");
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 9, 0, 1, b"x")), Err(Bad("dev kind")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 1, 1, b"x")), Err(Bad("dev part")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 0, b"x")), Err(Bad("dev part")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, MAX_DEV_PARTS + 1, b"x")), Err(Bad("dev part")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, b"bell\x07")), Err(Bad("characters")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, b"cr\r\n")), Err(Bad("characters")), "only \\n breaks a line");
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, "rtl \u{202e}".as_bytes())), Err(Bad("characters")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, &[0xff, 0xfe])), Err(Bad("utf8")));
        assert_eq!(decode(&dev_frame(DEV_ALL, 1, 1, 0, 1, &vec![b'a'; MAX_DEV + 1])), Err(Bad("long string")));
        // a full part fits a frame
        let big = Msg::Dev(Dev { to: 0, from: 1, kind: DevKind::Diag, id: 1, part: 0, parts: 1, text: "é".repeat(MAX_DEV / 2) });
        assert!(encode(&Envelope { session: 1, counter: 1, msg: big }).len() <= MAX_PLAIN);
    }

    #[test]
    fn an_older_build_refuses_a_dev_message_as_an_unknown_type() {
        // protocol 6 builds stop at the unknown type byte: the frame is refused, the session goes
        // on (session.rs logs one line). Type 27 is the shared-car removal; type 28 is the dev link.
        let b = dev_frame(DEV_ALL, 1, 1, 0, 1, b"hello");
        assert_eq!(b[MAGIC.len() + 1 + 4 + 8], 28);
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
        // x of a state beyond the world (65 km in 24 bits)
        assert_eq!(with(Msg::State(st()), |b| b[H + 1..H + 4].copy_from_slice(&[0xff, 0xff, 0x7f])), Err(Bad("float")));
        // a velocity beyond the limit
        assert_eq!(with(Msg::State(st()), |b| b[H + 12..H + 14].copy_from_slice(&32_767i16.to_le_bytes())), Err(Bad("float")));
        // move state byte is after pos (9), heading (2), vel (6); then the flags and the health
        const MV: usize = H + 1 + 17;
        assert_eq!(with(Msg::State(st()), |b| b[MV] = 6), Err(Bad("move")));
        assert_eq!(with(Msg::State(st()), |b| b[MV] = 0x86), Err(Bad("move")), "in the air, and no such move");
        assert_eq!(with(Msg::State(st()), |b| b[MV + 1] |= 0x40), Err(Bad("flags")));
        // the anim (first after the health) said to be there and zero: one way only to say "none"
        assert_eq!(with(Msg::State(st()), |b| b[MV + 4..MV + 8].copy_from_slice(&[0; 4])), Err(Bad("zero")));
        // the same byte carries "in the air" in its top bit
        let grounded = with(Msg::State(st()), |b| b[MV] &= 0x7f).unwrap();
        assert_eq!(grounded.msg, Msg::State(PlayerState { air: false, ..st() }));
        assert_eq!(with(Msg::World { hour: 1, minute: 2, second: 3, weather: 0 }, |b| b[H + 1] = 24), Err(Bad("clock")));
        assert_eq!(with(Msg::States(vec![]), |b| b[H + 1] = 17), Err(Bad("count")));
        // a mirror frame: t, seq, anchor, masks, count, then the entities (the person first)
        const M: usize = H + 1 + 4 + 2 + 6 + 8 + 4;
        assert_eq!(with(Msg::Mirror(frame()), |b| b[M] = 65), Err(Bad("count")));
        assert_eq!(with(Msg::Mirror(frame()), |b| b[H + 7..H + 9].copy_from_slice(&30_000i16.to_le_bytes())), Err(Bad("anchor")));
        assert_eq!(with(Msg::Mirror(frame()), |b| b[M + 1] = 0x80 | 62), Err(Bad("id")), "outside the interest it gives");
        assert_eq!(with(Msg::Mirror(frame()), |b| b[M + 1] = 0x80 | 64 | 32), Err(Bad("id")), "a car id out of the budget");
        assert_eq!(with(Msg::Mirror(frame()), |b| b[M + 20 + 28] = 64 | 31), Err(Bad("id")), "the same car twice");
        assert_eq!(with(Msg::Mirror(frame()), |b| b[M + 20 + 9] = 64), Err(Bad("id")), "a driver out of the budget");
        assert_eq!(with(Msg::Chat { text: "a".into() }, |b| b[H + 2] = 0x07), Err(Bad("characters")), "control char");
        assert_eq!(with(Msg::Chat { text: "a".into() }, |b| b[H + 2] = 0xff), Err(Bad("utf8")));
        assert_eq!(with(Msg::Chat { text: " ".into() }, |_| {}), Err(Bad("characters")), "blank chat");
        assert_eq!(with(Msg::Skin { model: "ab".into() }, |b| b[H + 2] = b'/'), Err(Bad("characters")), "model path");
        assert_eq!(with(Msg::Skin { model: "ab".into() }, |b| b[H + 1] = 33), Err(Bad("long string")));
        assert_eq!(with(Msg::Request(Request::SpawnCar { model: 1, pos: [0.0; 3], heading: 0.0 }), |b| b[H + 1] = 4), Err(Bad("request")));
        assert_eq!(with(Msg::Request(Request::ShareCar { id: 7, model: 1, pos: [0.0; 3], heading: 0.0 }), |b| b[H + 2..H + 4].copy_from_slice(&0u16.to_le_bytes())), Err(Bad("zero")));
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

    /// The host fills a mirror frame up to MIRROR_BYTES of entities, plus at most one more.
    fn full_cars(n: usize) -> MirrorFrame {
        let car = |id: u8| MEnt { veh: true, id, fixed: Fixed::Full(Statics::default()), pos: [0; 3], heading: 0, vel: [0; 3] };
        MirrorFrame { vehs: u32::MAX, ents: (0..n as u8).map(car).collect(), ..MirrorFrame::default() }
    }

    #[test]
    fn frames_sent_as_datagrams_fit_one() {
        let states = (0..PARTY_CAP as u8).map(|s| (s, st())).collect();
        for msg in [Msg::Mirror(full_cars(MIRROR_BYTES / 29 + 1)), Msg::States(states)] {
            let n = encode(&Envelope { session: 1, counter: 1, msg }).len() + crate::crypto::OVERHEAD + 1;
            assert!(n <= 1100, "{n} bytes");
        }
    }

    #[test]
    fn states_are_quantised_finely_and_small() {
        let walk = PlayerState { pos: [-4321.123, 1234.567, 31.25], heading: 123.456, vel: [1.234, -0.567, 0.01], mv: Move::Walk, health: 200, outfit: 9, shots: 3, t: 99, ..PlayerState::default() };
        let b = encode(&Envelope { session: 1, counter: 1, msg: Msg::State(walk) });
        assert_eq!(b.len() - 16, 30, "a walking player's state in bytes (72 before)");
        let w = wire_state(walk);
        assert!((0..3).all(|i| (w.pos[i] - walk.pos[i]).abs() <= 0.5 / 128.0 && (w.vel[i] - walk.vel[i]).abs() <= 0.5 / 64.0), "{w:?}");
        assert!((w.heading - walk.heading).abs() < 0.003);
        assert_eq!((w.mv, w.health, w.outfit, w.shots, w.t, w.aim, w.ride, w.seat), (walk.mv, 200, 9, 3, 99, 0, 0, 0));
        // an aim point beyond what the offset holds is not sent (the host drops one past 80 m anyway)
        let far = wire_state(PlayerState { aim: 1, aim_at: [700.0, 0.0, 0.0], ..PlayerState::default() });
        assert_eq!((far.aim, far.aim_at), (0, [0.0; 3]));
        let near = wire_state(PlayerState { pos: [10.0, 0.0, 0.0], aim: 2, aim_at: [50.5, -3.25, 1.0], seat: -1, ..PlayerState::default() });
        assert_eq!((near.aim, near.aim_at, near.seat, near.ride), (2, [50.5, -3.25, 1.0], -1, 0));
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
        let states = (0..MAX_PLAYERS as u8).map(|s| (s, st())).collect();
        for msg in [Msg::Mirror(full_cars(32)), Msg::States(states)] {
            let n = encode(&Envelope { session: 1, counter: 1, msg }).len();
            assert!(n + crate::crypto::OVERHEAD + 1 < 4200, "{n} bytes");
        }
        assert_eq!(Move::from_speed(0.0), Move::Idle);
        assert_eq!(Move::from_speed(1.5), Move::Walk);
        assert_eq!(Move::from_speed(4.0), Move::Run);
        assert_eq!(Move::from_speed(7.0), Move::Sprint);
    }
}
