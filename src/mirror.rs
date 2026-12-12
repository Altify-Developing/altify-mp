//! The host's mirrored world, per joiner: what each joiner is sent of it and how often.
//!
//! Interest: every mirrored entity sits in a ring around the joiner it would go to. Near, it is
//! sent at the link's full mirror rate; in the middle ring at a third of it; far, not at all (the
//! joiner is told it left, and removes it). The interest names everything in it in every frame,
//! sent or not. It loses an entity only when a snapshot has it past the far edge and HOLD, or when
//! snapshots have left it out for GRACE (round 26: one snapshot without it removed it, and the
//! joiner deleted it and made it again); what left comes back within BACK_AFTER only near. What is due goes out most relevant first (the longest
//! overdue, the nearest, cars before people at the same distance) until the joiner's byte budget
//! for the second is spent; what did not fit is overdue the next time and so comes first then.
//!
//! Encoding (proto::MirrorFrame): each frame carries its anchor (near the joiner) and the whole
//! interest mask, so every datagram reads on its own. Positions are 1/64 m from the anchor,
//! headings 256ths of a turn, velocities small steps. An entity's model, driver and paint go in
//! full until the joiner has acknowledged a frame with them (`MirrorAck`), then only a check byte.
//! An entity whose quantised state equals the last one the joiner acknowledged is left out. Every
//! entity in the interest goes in full at least every FULL_EVERY, so a lost frame or a joiner
//! that lost track can never keep a stale mirror for long.

use crate::proto::{ANCHOR_UNIT, EntPed, EntVeh, Fixed, MAX_ENTS_PER_FRAME, MAX_PEDS, MAX_VEHS, MEnt, MIRROR_BYTES, MirrorFrame, Move, NO_DRIVER, NO_SEAT, POS_UNIT, Statics, tag_of};
use std::collections::{HashMap, VecDeque};
use std::time::{Duration, Instant};

/// People nearer than this (m) to a joiner go at the full rate, up to FAR at a third of it.
pub const PED_NEAR: f32 = 40.0;
pub const PED_FAR: f32 = 120.0;
/// Cars are seen from further away and move faster.
pub const VEH_NEAR: f32 = 70.0;
pub const VEH_FAR: f32 = 150.0;
/// An entity already in a joiner's interest keeps its ring until it is this much (m) past the
/// edge: one walking along an edge is not removed and made again and again on the joiner.
pub const HOLD: f32 = 10.0;
/// The middle ring is sent this many times less often than the near one.
pub const MID_EVERY: u32 = 3;
/// Mirror samples a second on a direct link, and a joiner's mirror budget (bytes a second), unless
/// the settings say otherwise.
pub const RATE_DIRECT: f32 = 10.0;
pub const RATE_RELAY: f32 = 5.0;
pub const BUDGET: u32 = 16_000;
/// A joiner is told what is in its interest at least this often (ms), even when nothing moved.
pub const KEEP_EVERY: u32 = 400;
/// What a budget may save up (s of it): a burst after a quiet spell stays small.
const SAVE: f64 = 0.25;
/// Every entity in a joiner's interest goes in full at least this often (ms).
pub const FULL_EVERY: u32 = 2000;
/// An entity in a joiner's interest that a snapshot leaves out (the host's pick dropped it, a
/// scan failed, the game took it away) stays in the interest this long (ms), unsent, before it is
/// said to have left: one snapshot does not delete and make it again on the joiner (round 26).
/// Shorter than world::ID_HOLD, so its id is never another's while a joiner still shows it.
pub const GRACE: u32 = 3000;
/// An entity that left a joiner's interest comes back into it within this long (ms) only into
/// the near ring: a car grazing the far edge is not deleted and made again on the joiner. A
/// little longer than CHURN_WINDOW, what the bot and the tests count as churn.
pub const BACK_AFTER: u32 = 12_000;
/// Frames the host remembers per joiner until they are acknowledged or given up.
const HISTORY: usize = 64;
/// What a frame costs besides its entities: the slot byte, sealing, the envelope, the type and the
/// frame header (t, seq, anchor, masks, count).
pub const FRAME_BYTES: usize = 1 + crate::crypto::OVERHEAD + 15 + 1 + 4 + 2 + 6 + 8 + 4 + 1;
/// An entity in a frame: a check byte and its state, or its fixed part and its state.
pub const DELTA_BYTES: usize = 1 + 1 + 6 + 1 + 3;
pub const FULL_PED_BYTES: usize = 1 + 8 + 6 + 1 + 3;
pub const FULL_VEH_BYTES: usize = 1 + 8 + 1 + 8 + 6 + 1 + 3;

/// A mirrored entity: a car or a person, by its stream id.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key {
    pub veh: bool,
    pub id: u16,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ring {
    Near,
    Mid,
    Far,
}

pub fn ring(veh: bool, d: f32) -> Ring {
    let (near, far) = if veh { (VEH_NEAR, VEH_FAR) } else { (PED_NEAR, PED_FAR) };
    if d < near {
        Ring::Near
    } else if d < far {
        Ring::Mid
    } else {
        Ring::Far
    }
}

/// How much one entity matters to a joiner at `d` m: 1 next to it, falling with distance.
pub fn relevance(veh: bool, d: f32) -> f32 {
    let r = 1.0 / (1.0 + d / 30.0);
    if veh { r * 1.5 } else { r }
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
}

/// Which entities are in a joiner's interest: a bit per stream id.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mask {
    pub peds: u64,
    pub vehs: u32,
}

impl Mask {
    pub fn set(&mut self, k: Key) {
        if k.veh {
            self.vehs |= 1 << k.id;
        } else {
            self.peds |= 1 << k.id;
        }
    }
    pub fn has(&self, k: Key) -> bool {
        if k.veh { k.id < 32 && self.vehs >> k.id & 1 == 1 } else { k.id < 64 && self.peds >> k.id & 1 == 1 }
    }
}

const _: () = assert!(MAX_PEDS <= 64 && MAX_VEHS <= 32, "a mask holds every id");

// ---- rates per link ----

/// A link turns poor (and gets the relay rate) past this loss (percent) or round trip (ms) ...
pub const POOR_LOSS: f32 = 3.0;
pub const POOR_RTT: u32 = 250;
/// ... and good again only once it has stayed under these for GOOD_FOR: a link that hovers
/// around a threshold does not switch the joiner's world rate back and forth every second.
pub const GOOD_LOSS: f32 = 1.5;
pub const GOOD_RTT: u32 = 200;
pub const GOOD_FOR: Duration = Duration::from_secs(5);

/// What the link knows of one peer: relayed or direct, round trip, packets lost lately.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LinkInfo {
    pub relay: bool,
    pub rtt_ms: u32,
    pub loss: f32,
}

impl LinkInfo {
    /// Bad enough now to lower the rate.
    pub fn poor(&self) -> bool {
        self.relay || self.loss > POOR_LOSS || self.rtt_ms > POOR_RTT
    }
    /// Good enough now to raise it again (when it stays so).
    pub fn good(&self) -> bool {
        !self.relay && self.loss < GOOD_LOSS && self.rtt_ms < GOOD_RTT
    }
}

/// The link quality rule for one joiner, with hysteresis: poor at once, good again after GOOD_FOR
/// of good readings in a row (a reading between the two thresholds starts the wait over).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Quality {
    pub poor: bool,
    good_since: Option<Instant>,
}

impl Quality {
    /// One reading of the link at `now`; whether it counts as poor now.
    pub fn update(&mut self, l: &LinkInfo, now: Instant) -> bool {
        if l.poor() {
            (self.poor, self.good_since) = (true, None);
        } else if self.poor {
            if l.good() {
                let since = *self.good_since.get_or_insert(now);
                if now.duration_since(since) >= GOOD_FOR {
                    (self.poor, self.good_since) = (false, None);
                }
            } else {
                self.good_since = None;
            }
        }
        self.poor
    }
}

/// The mirror settings: samples a second near a joiner on a direct link and on a relayed or poor
/// one, and each joiner's budget (bytes a second). `sim_loss` and `sim_rtt` (testing only) are
/// what the rule is told of every joiner's link on top of what the link measured: the bot's
/// `--lag`, `--jitter` and `--loss` act above the link, so its counters see a perfect one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MirrorConfig {
    pub rate_direct: f32,
    pub rate_relay: f32,
    pub budget: u32,
    pub sim_loss: Option<f32>,
    pub sim_rtt: Option<u32>,
}

impl Default for MirrorConfig {
    fn default() -> Self {
        MirrorConfig { rate_direct: RATE_DIRECT, rate_relay: RATE_RELAY, budget: BUDGET, sim_loss: None, sim_rtt: None }
    }
}

impl MirrorConfig {
    /// From the settings `mirror_rate_direct`, `mirror_rate_relay` (samples a second, 1 to 20)
    /// and `mirror_budget_kb` (KB a second per joiner, 2 to 200); for tests `sim_link_loss`
    /// (percent, 0 to 100) and `sim_link_rtt` (ms, 0 to 5000). Missing or odd values keep the
    /// defaults.
    pub fn from_settings(get: impl Fn(&str) -> Option<String>) -> Self {
        let num = |k: &str, lo: f32, hi: f32| get(k).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite()).map(|v| v.clamp(lo, hi));
        let d = MirrorConfig::default();
        MirrorConfig {
            rate_direct: num("mirror_rate_direct", 1.0, 20.0).unwrap_or(d.rate_direct),
            rate_relay: num("mirror_rate_relay", 1.0, 20.0).unwrap_or(d.rate_relay),
            budget: num("mirror_budget_kb", 2.0, 200.0).map_or(d.budget, |kb| (kb * 1000.0) as u32),
            sim_loss: num("sim_link_loss", 0.0, 100.0),
            sim_rtt: num("sim_link_rtt", 0.0, 5000.0).map(|v| v as u32),
        }
    }

    /// The link as the rule sees it: the measured one, worse by the simulated loss and round trip.
    pub fn seen(&self, l: LinkInfo) -> LinkInfo {
        LinkInfo { relay: l.relay, rtt_ms: l.rtt_ms.max(self.sim_rtt.unwrap_or(0)), loss: l.loss.max(self.sim_loss.unwrap_or(0.0)) }
    }

    /// The rate for a joiner whose link is poor or not (relayed counts as poor): the relay rate
    /// (or the direct one if that is lower), else the direct one.
    pub fn rate(&self, poor: bool) -> f32 {
        if poor { self.rate_relay.min(self.rate_direct) } else { self.rate_direct }
    }
}

// ---- what a joiner sees come and go (live checks of interest) ----

/// A mirrored entity that came back within this long of being removed is churn.
pub const CHURN_WINDOW: Duration = Duration::from_secs(10);

/// One entity appearing on or leaving a joiner: (car or person, id), where it was, and for one
/// that appeared how long ago it was removed (churn when within CHURN_WINDOW).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Added { key: Key, pos: [f32; 3], gone_for: Option<Duration> },
    Removed { key: Key, pos: [f32; 3] },
}

/// A joiner's game drops a mirrored entity it has heard nothing of (no sample, no interest
/// naming it) for this long. The host names the interest at least every KEEP_EVERY, so only a
/// host that went quiet gets there (round 26: 1.5 s, which 20 % loss of the keep frames reached).
pub const GONE_AFTER: Duration = Duration::from_secs(5);

/// What a joiner has of the mirrored world, followed from the frames it gets as its game follows
/// them (game.rs): an entity appears with its first sample, is removed when an interest leaves it
/// out or after GONE_AFTER of silence, and a sample with another model under its id removes it
/// and makes the new one. `added` and `removed` are the spawns and deletes a joiner's game does
/// for the mirror; `churn` what was removed and came back within CHURN_WINDOW.
#[derive(Debug, Default)]
pub struct Presence {
    there: HashMap<Key, ([f32; 3], u64, Instant)>,
    gone: HashMap<Key, Instant>,
    pub added: u32,
    pub removed: u32,
    pub churn: u32,
    /// Removed and made again at once because another model came under its id.
    pub replaced: u32,
}

impl Presence {
    /// An entity of `model` in a frame at `pos`: a change when it was not there.
    pub fn seen(&mut self, key: Key, model: u64, pos: [f32; 3], now: Instant) -> Option<Change> {
        match self.there.insert(key, (pos, model, now)) {
            Some((_, m, _)) if m == model => return None,
            Some(_) => {
                // the host gave the id to another entity: the game deletes one and makes the other
                self.removed += 1;
                self.replaced += 1;
                self.added += 1;
                return Some(Change::Added { key, pos, gone_for: None });
            }
            None => {}
        }
        self.added += 1;
        let gone_for = self.gone.remove(&key).map(|at| now.duration_since(at));
        if gone_for.is_some_and(|d| d <= CHURN_WINDOW) {
            self.churn += 1;
        }
        Some(Change::Added { key, pos, gone_for })
    }

    /// A frame's interest mask: what is not in it was removed, what is in it is still there.
    pub fn mask(&mut self, mask: Mask, now: Instant) -> Vec<Change> {
        let out: Vec<Key> = self.there.keys().filter(|k| !mask.has(**k)).copied().collect();
        let gone = self.drop_all(out, now);
        self.there.values_mut().for_each(|e| e.2 = now);
        gone
    }

    /// What was heard of last more than `after` ago is removed (the game's own timeout).
    pub fn stale(&mut self, now: Instant, after: Duration) -> Vec<Change> {
        let out: Vec<Key> = self.there.iter().filter(|(_, e)| now.duration_since(e.2) > after).map(|(k, _)| *k).collect();
        self.drop_all(out, now)
    }

    fn drop_all(&mut self, out: Vec<Key>, now: Instant) -> Vec<Change> {
        self.gone.retain(|_, at| now.duration_since(*at) <= CHURN_WINDOW);
        out.into_iter()
            .filter_map(|key| {
                let (pos, _, _) = self.there.remove(&key)?;
                self.gone.insert(key, now);
                self.removed += 1;
                Some(Change::Removed { key, pos })
            })
            .collect()
    }

    /// Whether it is there now.
    pub fn has(&self, key: Key) -> bool {
        self.there.contains_key(&key)
    }

    /// How many are there now.
    pub fn len(&self) -> usize {
        self.there.len()
    }

    pub fn is_empty(&self) -> bool {
        self.there.is_empty()
    }
}

// ---- quantising ----

/// An entity's state as the joiner gets it: position in 1/POS_UNIT m (absolute), heading in
/// 256ths of a turn, velocity in steps (`vel_steps`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Q {
    pub pos: [i32; 3],
    pub heading: u8,
    pub vel: [i8; 3],
}

/// Velocity steps a m/s: people 1/8 m/s up to 16 m/s, cars 1/2 m/s up to 64 m/s.
pub fn vel_steps(veh: bool) -> f32 {
    if veh { 2.0 } else { 8.0 }
}

pub fn quantise(veh: bool, pos: [f32; 3], heading: f32, vel: [f32; 3]) -> Q {
    let k = vel_steps(veh);
    Q {
        pos: pos.map(|c| (c * POS_UNIT).round() as i32),
        heading: (heading.rem_euclid(360.0) / 360.0 * 256.0).round() as u32 as u8,
        vel: vel.map(|v| (v * k).round().clamp(-127.0, 127.0) as i8),
    }
}

/// The pose a joiner rebuilds from a quantised state.
pub fn unquantise(veh: bool, q: Q) -> ([f32; 3], f32, [f32; 3]) {
    let k = vel_steps(veh);
    (q.pos.map(|c| c as f32 / POS_UNIT), f32::from(q.heading) * 360.0 / 256.0, q.vel.map(|v| f32::from(v) / k))
}

pub fn ped_statics(p: &EntPed) -> Statics {
    Statics { model: p.model, driver: NO_SEAT, colour: [0; 2] }
}

pub fn veh_statics(v: &EntVeh) -> Statics {
    let driver = if v.driver == NO_DRIVER || usize::from(v.driver) >= MAX_PEDS { NO_SEAT } else { v.driver as u8 };
    Statics { model: v.model, driver, colour: v.colour }
}

/// An anchor near `at`, in ANCHOR_UNIT m.
pub fn anchor_of(at: [f32; 3]) -> [i16; 3] {
    at.map(|c| (c / ANCHOR_UNIT as f32).round().clamp(-25_000.0, 25_000.0) as i16)
}

fn anchor_q(a: [i16; 3]) -> [i32; 3] {
    a.map(|c| i32::from(c) * ANCHOR_UNIT * POS_UNIT as i32)
}

// ---- the host's side ----

/// What the host knows of one entity on one joiner.
#[derive(Clone, Debug, Default)]
pub struct Ent {
    /// Host clock (ms) of the last sample sent, and of the last one in full.
    pub last_sent: Option<u32>,
    pub last_full: Option<u32>,
    /// Host clock (ms) of the last snapshot it was in.
    pub in_snapshot: u32,
    /// Which coming into the interest this is: an acknowledgement of a frame from before it
    /// left is not about this one.
    epoch: u32,
    /// The newest state and fixed part the joiner acknowledged.
    pub acked: Option<Q>,
    pub acked_statics: Option<Statics>,
}

/// What a frame carried, for when it is acknowledged: (entity, its epoch, state, fixed part if full).
type Sent = Vec<(Key, u32, Q, Option<Statics>)>;

/// One joiner's side of the mirrored world.
#[derive(Debug, Default)]
pub struct View {
    pub ents: HashMap<Key, Ent>,
    tokens: f64,
    at: Option<u32>,
    last_keep: Option<u32>,
    last_mask: Mask,
    seq: u16,
    epoch: u32,
    history: VecDeque<(u16, Sent)>,
    /// When each entity last left the interest (host clock, ms), for BACK_AFTER.
    left: HashMap<Key, u32>,
}

impl View {
    /// The frames for a joiner at `me` at `t` (host clock, ms), of the snapshot `peds` and `vehs`,
    /// at `rate` samples a second near it and within `budget` bytes a second.
    pub fn plan(&mut self, t: u32, me: [f32; 3], peds: &[EntPed], vehs: &[EntVeh], rate: f32, budget: u32) -> Vec<MirrorFrame> {
        let dt = self.at.map_or(1000, |a| t.wrapping_sub(a).min(1000));
        self.at = Some(t);
        let budget = f64::from(budget);
        self.tokens = (self.tokens + budget * f64::from(dt) / 1000.0).min(budget * SAVE);
        let every = (1000.0 / rate.clamp(0.5, 30.0)) as u32;
        let anchor = anchor_of(me);
        let base = anchor_q(anchor);
        // the interest, and what the snapshot has at all (in the interest or out of the rings)
        let (mut mask, mut listed) = (Mask::default(), Mask::default());
        // (priority, key, entry, full)
        let mut due: Vec<(f32, Key, MEnt, Q, Option<Statics>)> = Vec::new();
        let all = peds.iter().map(|p| (Key { veh: false, id: p.id }, p.pos, p.heading, p.vel, ped_statics(p))).chain(vehs.iter().map(|v| (Key { veh: true, id: v.id }, v.pos, v.heading, v.vel, veh_statics(v))));
        for (k, pos, heading, vel, st) in all {
            if usize::from(k.id) >= if k.veh { MAX_VEHS } else { MAX_PEDS } || listed.has(k) {
                continue;
            }
            listed.set(k);
            let d = dist(me, pos);
            let r = ring(k.veh, if self.ents.contains_key(&k) { (d - HOLD).max(0.0) } else { d });
            let q = quantise(k.veh, pos, heading, vel);
            let off = [0, 1, 2].map(|i| i16::try_from(q.pos[i] - base[i]).ok());
            if r == Ring::Far || off.iter().any(Option::is_none) {
                // out of the rings: it leaves the interest now (the host says so)
                continue;
            }
            if r != Ring::Near && !self.ents.contains_key(&k) && self.left.get(&k).is_some_and(|&at| t.wrapping_sub(at) < BACK_AFTER) {
                // it left lately: back only when it comes near
                continue;
            }
            mask.set(k);
            let ival = if r == Ring::Near { every } else { every * MID_EVERY };
            let epoch = &mut self.epoch;
            let e = self.ents.entry(k).or_insert_with(|| {
                *epoch += 1;
                Ent { epoch: *epoch, ..Ent::default() }
            });
            e.in_snapshot = t;
            // a sample is due a little early rather than a whole snapshot late
            let since = e.last_sent.map_or(u32::MAX / 2, |s| t.wrapping_sub(s));
            if since.saturating_add(ival / 4) < ival {
                continue;
            }
            let full = e.acked_statics != Some(st) || e.last_full.is_none_or(|f| t.wrapping_sub(f) >= FULL_EVERY);
            if !full && e.acked == Some(q) {
                // the joiner has exactly this
                continue;
            }
            let over = (since as f32 / ival as f32).min(5.0);
            let fixed = if full { Fixed::Full(st) } else { Fixed::Tag(tag_of(st.model)) };
            let ent = MEnt { veh: k.veh, id: k.id as u8, fixed, pos: off.map(|o| o.unwrap_or(0)), heading: q.heading, vel: q.vel };
            due.push((over * relevance(k.veh, d), k, ent, q, full.then_some(st)));
        }
        // what the snapshot left out stays in the interest for GRACE, unsent (it is where the
        // joiner last had it); what left the interest is forgotten: back in, it is new again
        for (k, e) in &self.ents {
            if !listed.has(*k) && t.wrapping_sub(e.in_snapshot) <= GRACE {
                mask.set(*k);
            }
        }
        self.left.retain(|_, at| t.wrapping_sub(*at) < BACK_AFTER);
        let left = &mut self.left;
        self.ents.retain(|k, _| {
            let keep = mask.has(*k);
            if !keep {
                left.insert(*k, t);
            }
            keep
        });
        due.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        let mut frames: Vec<(MirrorFrame, Sent, usize)> = Vec::new();
        for (_, k, ent, q, full) in due {
            let size = match (full.is_some(), k.veh) {
                (false, _) => DELTA_BYTES,
                (true, false) => FULL_PED_BYTES,
                (true, true) => FULL_VEH_BYTES,
            };
            let open = frames.last().is_some_and(|f| f.2 + size <= MIRROR_BYTES && f.0.ents.len() < MAX_ENTS_PER_FRAME);
            let cost = size + if open { 0 } else { FRAME_BYTES };
            if self.tokens < cost as f64 {
                continue;
            }
            self.tokens -= cost as f64;
            if !open {
                frames.push((MirrorFrame { t, anchor, peds: mask.peds, vehs: mask.vehs, ..MirrorFrame::default() }, Vec::new(), 0));
            }
            let Some(f) = frames.last_mut() else { continue };
            f.0.ents.push(ent);
            f.2 += size;
            let e = self.ents.get_mut(&k).expect("in the interest");
            e.last_sent = Some(t);
            if full.is_some() {
                e.last_full = Some(t);
            }
            f.1.push((k, e.epoch, q, full));
        }
        if frames.is_empty() && (mask != self.last_mask || self.last_keep.is_none_or(|l| t.wrapping_sub(l) >= KEEP_EVERY)) {
            // nothing to send, but the interest is said again
            self.tokens -= FRAME_BYTES as f64;
            frames.push((MirrorFrame { t, anchor, peds: mask.peds, vehs: mask.vehs, ..MirrorFrame::default() }, Vec::new(), 0));
        }
        if !frames.is_empty() {
            self.last_keep = Some(t);
            self.last_mask = mask;
        }
        frames
            .into_iter()
            .map(|(mut f, sent, _)| {
                self.seq = self.seq.wrapping_add(1);
                f.seq = self.seq;
                if self.history.len() >= HISTORY {
                    self.history.pop_front();
                }
                self.history.push_back((f.seq, sent));
                f
            })
            .collect()
    }

    /// The joiner got frame `seq`, and of the 32 before it those whose bit is set in `bits`
    /// (bit 0: seq - 1). Frames at or before `seq` that it did not get never will be: the
    /// session drops a datagram older than one it has.
    pub fn ack(&mut self, seq: u16, bits: u32) {
        let got = |s: u16| {
            let d = seq.wrapping_sub(s);
            d == 0 || ((1..=32).contains(&d) && bits >> (d - 1) & 1 == 1)
        };
        let mut later = VecDeque::new();
        for (s, sent) in self.history.drain(..) {
            if seq.wrapping_sub(s) >= 0x8000 {
                later.push_back((s, sent));
                continue;
            }
            if got(s) {
                for (k, epoch, q, st) in sent {
                    if let Some(e) = self.ents.get_mut(&k).filter(|e| e.epoch == epoch) {
                        e.acked = Some(q);
                        if st.is_some() {
                            e.acked_statics = st;
                        }
                    }
                }
            }
        }
        self.history = later;
    }
}

// ---- the joiner's side ----

/// What a joiner holds of the mirrored world between frames: each entity's fixed part, and which
/// frames it got (for its acknowledgements).
#[derive(Debug, Default)]
pub struct Inbound {
    statics: HashMap<Key, Statics>,
    latest: Option<u16>,
    bits: u32,
    fresh: bool,
    /// The interest of the newest frame: an older one that comes late does not take it back.
    mask: Mask,
    /// Entities dropped because their fixed part was not here (a full sample was lost).
    pub unknown: u32,
}

impl Inbound {
    /// A frame from the host: the interest, and the people and cars it carried, rebuilt. A frame
    /// older than one already taken gives the newer interest, and only what is still in it.
    pub fn take(&mut self, f: &MirrorFrame) -> (Mask, Vec<EntPed>, Vec<EntVeh>) {
        let newest = match self.latest {
            Some(l) if f.seq.wrapping_sub(l) == 0 || f.seq.wrapping_sub(l) >= 0x8000 => {
                let d = l.wrapping_sub(f.seq);
                if (1..=32).contains(&d) {
                    self.bits |= 1 << (d - 1);
                }
                d == 0
            }
            Some(l) => {
                let d = u32::from(f.seq.wrapping_sub(l));
                self.bits = if d > 32 { 0 } else { ((u64::from(self.bits) << d) as u32) | 1 << (d - 1) };
                self.latest = Some(f.seq);
                true
            }
            None => {
                self.latest = Some(f.seq);
                true
            }
        };
        self.fresh = true;
        if newest {
            self.mask = Mask { peds: f.peds, vehs: f.vehs };
            let mask = self.mask;
            self.statics.retain(|k, _| mask.has(*k));
        }
        let mask = self.mask;
        let base = anchor_q(f.anchor);
        let (mut peds, mut vehs) = (Vec::new(), Vec::new());
        for e in &f.ents {
            let k = Key { veh: e.veh, id: u16::from(e.id) };
            if !mask.has(k) {
                continue;
            }
            let st = match e.fixed {
                Fixed::Full(st) => {
                    self.statics.insert(k, st);
                    st
                }
                Fixed::Tag(tag) => match self.statics.get(&k) {
                    Some(st) if tag_of(st.model) == tag => *st,
                    _ => {
                        self.unknown += 1;
                        continue;
                    }
                },
            };
            let q = Q { pos: [0, 1, 2].map(|i| base[i] + i32::from(e.pos[i])), heading: e.heading, vel: e.vel };
            let (pos, heading, vel) = unquantise(e.veh, q);
            if e.veh {
                let driver = if st.driver == NO_SEAT { NO_DRIVER } else { u16::from(st.driver) };
                vehs.push(EntVeh { id: k.id, model: st.model, pos, heading, vel, driver, colour: st.colour, owner: None });
            } else {
                peds.push(EntPed { id: k.id, model: st.model, pos, heading, vel, mv: Move::from_speed(vel[0].hypot(vel[1])) });
            }
        }
        (mask, peds, vehs)
    }

    /// What to acknowledge, once per frame got: the newest frame and the 32 before it.
    pub fn ack(&mut self) -> Option<(u16, u32)> {
        std::mem::take(&mut self.fresh).then_some((self.latest?, self.bits))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::proto::{Envelope, Msg, decode, encode};

    fn ped(id: u16, x: f32) -> EntPed {
        EntPed { id, model: 100 + u64::from(id), pos: [x, 0.0, 0.0], ..EntPed::default() }
    }
    fn veh(id: u16, x: f32) -> EntVeh {
        EntVeh { id, model: 200 + u64::from(id), pos: [x, 0.0, 0.0], driver: NO_DRIVER, ..EntVeh::default() }
    }
    fn moving(mut p: EntPed, t: u32) -> EntPed {
        p.pos[1] = t as f32 / 1000.0;
        p.vel = [0.0, 1.0, 0.0];
        p
    }
    fn ids(frames: &[MirrorFrame], veh: bool) -> Vec<u8> {
        frames.iter().flat_map(|f| f.ents.iter().filter(|e| e.veh == veh).map(|e| e.id)).collect()
    }
    /// Every frame is acknowledged at once.
    fn plan_acked(v: &mut View, t: u32, peds: &[EntPed], vehs: &[EntVeh], rate: f32, budget: u32) -> Vec<MirrorFrame> {
        let f = v.plan(t, [0.0; 3], peds, vehs, rate, budget);
        if let Some(l) = f.last() {
            v.ack(l.seq, u32::MAX);
        }
        f
    }

    #[test]
    fn settings_and_rates_per_link() {
        let set = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string());
        assert_eq!(MirrorConfig::from_settings(set(&[])), MirrorConfig::default());
        let c = MirrorConfig::from_settings(set(&[("mirror_rate_direct", " 12 "), ("mirror_rate_relay", "3"), ("mirror_budget_kb", "8")]));
        assert_eq!(c, MirrorConfig { rate_direct: 12.0, rate_relay: 3.0, budget: 8000, ..MirrorConfig::default() });
        let odd = MirrorConfig::from_settings(set(&[("mirror_rate_direct", "500"), ("mirror_rate_relay", "x"), ("mirror_budget_kb", "0")]));
        assert_eq!(odd, MirrorConfig { rate_direct: 20.0, rate_relay: RATE_RELAY, budget: 2000, ..MirrorConfig::default() });
        let c = MirrorConfig::default();
        let link = |relay: bool, rtt_ms: u32, loss: f32| LinkInfo { relay, rtt_ms, loss };
        assert_eq!(c.rate(false), RATE_DIRECT);
        assert_eq!(c.rate(true), RATE_RELAY);
        assert!(!link(false, 40, 0.5).poor() && link(true, 40, 0.0).poor());
        assert!(link(false, 40, 6.0).poor(), "lossy");
        assert!(link(false, 400, 0.0).poor(), "slow");
        let low = MirrorConfig { rate_direct: 4.0, ..c };
        assert_eq!(low.rate(true), 4.0, "never more on a relay than direct");
    }

    #[test]
    fn link_quality_thresholds_and_hysteresis() {
        let link = |relay: bool, rtt_ms: u32, loss: f32| LinkInfo { relay, rtt_ms, loss };
        let t = Instant::now();
        let at = |s: f32| t + Duration::from_secs_f32(s);
        // the thresholds, each side
        assert!(!link(false, POOR_RTT, POOR_LOSS).poor(), "at the thresholds: not yet poor");
        assert!(link(false, POOR_RTT + 1, 0.0).poor() && link(false, 0, POOR_LOSS + 0.1).poor());
        assert!(link(false, GOOD_RTT - 1, GOOD_LOSS - 0.1).good());
        assert!(!link(false, GOOD_RTT, 0.0).good() && !link(false, 0, GOOD_LOSS).good() && !link(true, 0, 0.0).good());
        let mut q = Quality::default();
        assert!(!q.update(&link(false, 20, 0.0), at(0.0)), "a new link is good");
        assert!(!q.update(&link(false, 240, 2.9), at(1.0)), "between the two: stays good");
        assert!(q.update(&link(false, 20, 4.0), at(2.0)), "4 % lost: poor at once");
        // back under the poor thresholds but not under the good ones: stays poor
        assert!(q.update(&link(false, 220, 2.0), at(3.0)));
        assert!(q.update(&link(false, 220, 2.0), at(30.0)));
        // good readings: poor until they have lasted GOOD_FOR
        assert!(q.update(&link(false, 20, 0.5), at(31.0)));
        assert!(q.update(&link(false, 20, 0.5), at(35.9)));
        // one reading between the thresholds starts the wait over
        assert!(q.update(&link(false, 20, 2.0), at(36.0)));
        assert!(q.update(&link(false, 20, 0.0), at(37.0)));
        assert!(q.update(&link(false, 20, 0.0), at(41.9)));
        assert!(!q.update(&link(false, 20, 0.0), at(42.0)), "good for 5 s: good again");
        // a relayed link is poor whatever it measures, and stays so while relayed
        assert!(q.update(&link(true, 10, 0.0), at(50.0)));
        assert!(q.update(&link(true, 10, 0.0), at(80.0)));
        // the simulated link (sim_link_loss, sim_link_rtt) is what the rule sees
        let set = |pairs: &'static [(&'static str, &'static str)]| move |k: &str| pairs.iter().find(|p| p.0 == k).map(|p| p.1.to_string());
        let c = MirrorConfig::from_settings(set(&[("sim_link_loss", "4"), ("sim_link_rtt", "300")]));
        assert_eq!((c.sim_loss, c.sim_rtt), (Some(4.0), Some(300)));
        assert_eq!(c.seen(link(false, 3, 0.0)), link(false, 300, 4.0));
        assert_eq!(c.seen(link(false, 400, 9.0)), link(false, 400, 9.0), "a worse measurement stands");
        assert!(c.seen(link(false, 3, 0.0)).poor());
        assert_eq!(MirrorConfig::default().seen(link(false, 3, 0.5)), link(false, 3, 0.5));
    }

    #[test]
    fn presence_counts_what_comes_goes_and_comes_back() {
        let t = Instant::now();
        let at = |s: u64| t + Duration::from_secs(s);
        let mut p = Presence::default();
        let (ped, car) = (Key { veh: false, id: 3 }, Key { veh: true, id: 5 });
        assert_eq!(p.seen(ped, 1, [1.0, 0.0, 0.0], at(0)), Some(Change::Added { key: ped, pos: [1.0, 0.0, 0.0], gone_for: None }));
        assert_eq!(p.seen(ped, 1, [2.0, 0.0, 0.0], at(1)), None, "already there");
        assert!(p.seen(car, 2, [9.0, 0.0, 0.0], at(1)).is_some());
        let mut only_car = Mask::default();
        only_car.set(car);
        assert_eq!(p.mask(only_car, at(2)), vec![Change::Removed { key: ped, pos: [2.0, 0.0, 0.0] }]);
        assert!(p.mask(only_car, at(3)).is_empty(), "removed once");
        // back after 5 s: churn; the car goes and comes back after 12 s: not churn
        assert_eq!(p.seen(ped, 1, [0.0; 3], at(7)), Some(Change::Added { key: ped, pos: [0.0; 3], gone_for: Some(Duration::from_secs(5)) }));
        assert_eq!(p.mask(Mask::default(), at(8)).len(), 2);
        assert!(p.seen(car, 2, [0.0; 3], at(20)).is_some());
        assert_eq!((p.added, p.removed, p.churn, p.len()), (4, 3, 1, 1));
        // another model under the car's id: one delete and one spawn, not churn
        assert!(p.seen(car, 3, [0.0; 3], at(21)).is_some());
        assert_eq!((p.added, p.removed, p.churn, p.replaced), (5, 4, 1, 1));
        // heard of within GONE_AFTER (a sample or an interest naming it): kept; silent past it: gone
        let mut only_car = Mask::default();
        only_car.set(car);
        assert!(p.mask(only_car, at(24)).is_empty());
        assert!(p.stale(at(24) + GONE_AFTER, GONE_AFTER).is_empty());
        assert_eq!(p.stale(at(30), GONE_AFTER).len(), 1);
        assert!(p.is_empty());
    }

    #[test]
    fn rings_rates_and_the_mask() {
        let mut v = View::default();
        let mut sent = [0u32; 5];
        for i in 0..30u32 {
            let t = i * 100;
            let peds = [moving(ped(0, 10.0), t), moving(ped(1, 80.0), t), moving(ped(2, 500.0), t)];
            let vehs = [veh(0, 100.0), veh(1, 200.0)].map(|mut c| {
                c.pos[1] = t as f32 / 100.0;
                c
            });
            let f = plan_acked(&mut v, t, &peds, &vehs, 10.0, 100_000);
            assert!(f.iter().all(|f| (f.peds, f.vehs) == (0b011, 0b01)), "the far ones are out");
            ids(&f, false).iter().for_each(|&i| sent[usize::from(i)] += 1);
            ids(&f, true).iter().for_each(|&i| sent[3 + usize::from(i)] += 1);
        }
        assert_eq!(sent, [30, 10, 0, 10, 0], "near every time, the middle every third, far never");
    }

    #[test]
    fn the_budget_holds_and_the_nearest_go_first() {
        let mut v = View::default();
        let (mut bytes, mut first) = (0usize, Vec::new());
        for i in 0..100u32 {
            let peds: Vec<EntPed> = (0..60).map(|j| moving(ped(j, 5.0 + f32::from(j)), i * 100)).collect();
            let f = plan_acked(&mut v, i * 100, &peds, &[], 10.0, 4_000);
            if i == 0 {
                first = ids(&f, false);
            }
            bytes += f.iter().map(|f| encode(&Envelope { session: 1, counter: 1, msg: Msg::Mirror(f.clone()) }).len() + 1 + crate::crypto::OVERHEAD).sum::<usize>();
        }
        // 10 s at 4 KB/s, and what the first quarter second saved
        assert!(bytes <= 41_000 && bytes > 35_000, "{bytes}");
        assert!(first.windows(2).all(|w| w[0] < w[1]), "nearest first: {first:?}");
    }

    #[test]
    fn starved_entities_get_their_turn() {
        let mut v = View::default();
        let mut seen = [false; 60];
        for i in 0..100u32 {
            let peds: Vec<EntPed> = (0..60).map(|j| moving(ped(j, 5.0 + f32::from(j)), i * 100)).collect();
            for j in ids(&plan_acked(&mut v, i * 100, &peds, &[], 10.0, 3_000), false) {
                seen[usize::from(j)] = true;
            }
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn leaving_the_interest_is_said_and_coming_back_is_new() {
        let mut v = View::default();
        let f = plan_acked(&mut v, 0, &[ped(3, 10.0)], &[], 10.0, 100_000);
        assert!(f.len() == 1 && f[0].peds == 1 << 3 && matches!(f[0].ents[0].fixed, Fixed::Full(_)));
        let f = plan_acked(&mut v, 100, &[ped(3, 300.0)], &[], 10.0, 100_000);
        assert!(f.len() == 1 && f[0].peds == 0 && f[0].ents.is_empty(), "{f:?}");
        assert!(v.ents.is_empty());
        let f = plan_acked(&mut v, 150, &[ped(3, 10.0)], &[], 10.0, 100_000);
        assert!(matches!(f[0].ents[..], [MEnt { id: 3, fixed: Fixed::Full(_), .. }]), "back at once and in full: {f:?}");
    }

    #[test]
    fn a_snapshot_that_leaves_an_entity_out_does_not_remove_it() {
        let mut v = View::default();
        let both = [ped(1, 5.0), ped(2, 8.0)];
        plan_acked(&mut v, 0, &both, &[], 10.0, 100_000);
        // person 2 missing from snapshots (the pick dropped it, a scan failed) for under GRACE:
        // still named in every interest, never sent
        for t in (100..=GRACE).step_by(100) {
            let f = plan_acked(&mut v, t, &[moving(ped(1, 5.0), t)], &[], 10.0, 100_000);
            assert!(f.iter().all(|f| f.peds == 0b110), "{t}: {f:?}");
            assert!(f.iter().all(|f| f.ents.iter().all(|e| e.id == 1)));
        }
        // past GRACE it has left
        let f = plan_acked(&mut v, GRACE + 100, &[moving(ped(1, 5.0), GRACE + 100)], &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0b010), "{f:?}");
        // back in a snapshot within GRACE: as if it never went, no new full sample
        let mut v = View::default();
        plan_acked(&mut v, 0, &both, &[], 10.0, 100_000);
        plan_acked(&mut v, 100, &both[..1], &[], 10.0, 100_000);
        let f = plan_acked(&mut v, 200, &both, &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0b110 && f.ents.is_empty()), "{f:?}");
        // a snapshot that has it out of the rings removes it at once (the host says so)
        let f = plan_acked(&mut v, 300, &[ped(1, 5.0), ped(2, PED_FAR + HOLD + 1.0)], &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0b010), "{f:?}");
        // and an empty snapshot (a failed scan) removes nothing
        let f = plan_acked(&mut v, 400, &[], &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0b010), "{f:?}");
    }

    #[test]
    fn a_late_frame_does_not_take_the_interest_back() {
        let mut inb = Inbound::default();
        let st = Statics { model: 7, driver: NO_SEAT, colour: [0; 2] };
        let e = |id: u8| MEnt { veh: false, id, fixed: Fixed::Full(st), pos: [0; 3], heading: 0, vel: [0; 3] };
        let (m, p, _) = inb.take(&MirrorFrame { seq: 5, peds: 0b11, ents: vec![e(0), e(1)], ..MirrorFrame::default() });
        assert_eq!((m.peds, p.len()), (0b11, 2));
        let (m, _, _) = inb.take(&MirrorFrame { seq: 7, peds: 0b01, ..MirrorFrame::default() });
        assert_eq!(m.peds, 0b01);
        // frame 6 comes after 7: the interest stays 7's, and what 7 left out is not shown again
        let (m, p, _) = inb.take(&MirrorFrame { seq: 6, peds: 0b11, ents: vec![e(0), e(1)], ..MirrorFrame::default() });
        assert_eq!((m.peds, p.iter().map(|p| p.id).collect::<Vec<_>>()), (0b01, vec![0]));
        assert_eq!(inb.ack(), Some((7, 0b11)), "still acknowledged");
    }

    #[test]
    fn an_entity_on_the_edge_is_not_dropped_and_made_again() {
        let mut v = View::default();
        let mut masks = Vec::new();
        for i in 0..40u32 {
            // to and fro across the far edge of people, 5 m either side
            let x = PED_FAR + if i % 2 == 0 { -5.0 } else { 5.0 };
            masks.push(plan_acked(&mut v, i * 100, &[moving(ped(1, x), i * 100)], &[], 10.0, 100_000).last().map(|f| f.peds));
        }
        assert!(masks.iter().all(|m| m.is_none_or(|m| m == 0b10)), "{masks:?}");
        // well past the edge it goes
        let f = plan_acked(&mut v, 5000, &[ped(1, PED_FAR + HOLD + 1.0)], &[], 10.0, 100_000);
        assert_eq!(f[0].peds, 0);
        // and from outside, it comes in only at the edge itself
        let f = plan_acked(&mut v, 5100, &[ped(1, PED_FAR + 5.0)], &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0));
        // having just left, it comes back within BACK_AFTER only into the near ring
        let f = plan_acked(&mut v, 5200, &[ped(1, PED_FAR - 5.0)], &[], 10.0, 100_000);
        assert!(f.iter().all(|f| f.peds == 0), "{f:?}");
        let f = plan_acked(&mut v, 5000 + BACK_AFTER, &[ped(1, PED_FAR - 5.0)], &[], 10.0, 100_000);
        assert_eq!(f[0].peds, 0b10, "after BACK_AFTER, in the middle ring again");
        plan_acked(&mut v, 20_000, &[ped(1, PED_FAR + HOLD + 1.0)], &[], 10.0, 100_000);
        let f = plan_acked(&mut v, 20_100, &[ped(1, PED_NEAR - 1.0)], &[], 10.0, 100_000);
        assert_eq!(f[0].peds, 0b10, "near at once");
    }

    #[test]
    fn unchanged_entities_are_left_out_and_refreshed_in_full() {
        let mut v = View::default();
        let peds: Vec<EntPed> = (0..20).map(|j| ped(j, 5.0 + f32::from(j))).collect();
        let (mut ents, mut full, mut frames) = (0, 0, 0);
        for i in 0..100u32 {
            let f = plan_acked(&mut v, i * 100, &peds, &[], 10.0, 100_000);
            frames += f.len();
            for e in f.iter().flat_map(|f| &f.ents) {
                ents += 1;
                full += usize::from(matches!(e.fixed, Fixed::Full(_)));
            }
        }
        // 10 s of 20 people standing still: each once, then in full every FULL_EVERY
        assert_eq!((ents, full), (20 * 5, 20 * 5), "{ents} {full}");
        assert!(frames <= 30, "the interest is said at least every KEEP_EVERY: {frames}");
        // walking, acknowledged: a check byte and the state, the model once
        let mut v = View::default();
        let (mut delta, mut full) = (0, 0);
        for i in 0..20u32 {
            for e in plan_acked(&mut v, i * 100, &[moving(ped(1, 5.0), i * 100)], &[], 10.0, 100_000).iter().flat_map(|f| &f.ents) {
                if matches!(e.fixed, Fixed::Full(_)) { full += 1 } else { delta += 1 }
            }
        }
        assert_eq!((full, delta), (1, 19));
        // nothing acknowledged: the fixed part goes every time
        let mut v = View::default();
        for i in 0..5u32 {
            let f = v.plan(i * 100, [0.0; 3], &[moving(ped(1, 5.0), i * 100)], &[], 10.0, 100_000);
            assert!(matches!(f[0].ents[0].fixed, Fixed::Full(_)));
        }
    }

    #[test]
    fn quantising_loses_little() {
        for (veh, pos, heading, vel) in [(false, [1234.567, -89.01, 30.3], 359.9, [1.23, -4.56, 0.1]), (true, [-4000.0, 7000.25, -12.0], 0.4, [33.3, -60.0, 2.0])] {
            let (p, h, v) = unquantise(veh, quantise(veh, pos, heading, vel));
            assert!((0..3).all(|i| (p[i] - pos[i]).abs() <= 0.5 / POS_UNIT + 1e-3), "{p:?}");
            let dh = (h - heading).rem_euclid(360.0);
            assert!(dh.min(360.0 - dh) <= 0.71, "{h}");
            assert!((0..3).all(|i| (v[i] - vel[i]).abs() <= 0.5 / vel_steps(veh) + 1e-4), "{v:?}");
        }
        assert_eq!(quantise(false, [0.0; 3], 0.0, [100.0, -100.0, 0.0]).vel, [127, -127, 0], "clamped");
    }

    /// The host plans for a joiner for 60 s over a link that loses `loss` of the frames; the
    /// joiner rebuilds the world from what arrives and acknowledges five times a second. What it
    /// shows is always right for when it was sent, and never stale for long.
    fn lossy(loss: f64, seed: u64, stale_ms: Option<u32>) -> (u32, usize) {
        let mut rng = seed;
        let mut rnd = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            (rng % 10_000) as f64 / 10_000.0
        };
        let world = |t: u32| -> (Vec<EntPed>, Vec<EntVeh>) {
            let s = t as f32 / 1000.0;
            let peds = (0..40u16).map(|j| if j % 4 == 0 { ped(j, 2.0 * f32::from(j)) } else { moving(ped(j, 2.0 * f32::from(j)), t) }).collect();
            let vehs = (0..20u16).map(|j| {
                let mut c = veh(j, 5.0 * f32::from(j));
                if j % 5 != 0 {
                    // round and round, 20 m across at 10 m/s
                    let a = s / 2.0;
                    c.pos = [c.pos[0] + 20.0 * a.cos(), 20.0 * a.sin(), 0.0];
                    c.vel = [-10.0 * a.sin(), 10.0 * a.cos(), 0.0];
                }
                c.driver = if j < 5 { j } else { NO_DRIVER };
                c
            }).collect();
            (peds, vehs)
        };
        let (mut v, mut inb) = (View::default(), Inbound::default());
        // what the joiner shows: per entity, (sender time, position)
        let mut shown: HashMap<Key, (u32, [f32; 3])> = HashMap::new();
        let mut bytes = 0;
        for i in 0..600u32 {
            let t = i * 100;
            let (peds, vehs) = world(t);
            for f in v.plan(t, [0.0; 3], &peds, &vehs, 10.0, 16_000) {
                let b = encode(&Envelope { session: 1, counter: 1, msg: Msg::Mirror(f) });
                assert!(b.len() + 1 + crate::crypto::OVERHEAD <= 1100, "one datagram");
                bytes += b.len() + 1 + crate::crypto::OVERHEAD;
                if rnd() < loss {
                    continue;
                }
                // every datagram reads on its own
                let Msg::Mirror(f) = decode(&b).unwrap().msg else { panic!() };
                let (mask, p, c) = inb.take(&f);
                shown.retain(|k, _| mask.has(*k));
                for e in p {
                    assert_eq!(e.model, 100 + u64::from(e.id), "never another's model");
                    shown.insert(Key { veh: false, id: e.id }, (f.t, e.pos));
                }
                for e in c {
                    assert_eq!((e.model, e.driver), (200 + u64::from(e.id), if e.id < 5 { e.id } else { NO_DRIVER }));
                    shown.insert(Key { veh: true, id: e.id }, (f.t, e.pos));
                }
            }
            if i % 2 == 1 && rnd() >= loss {
                if let Some((seq, bits)) = inb.ack() {
                    v.ack(seq, bits);
                }
            }
            if i < 20 {
                continue;
            }
            let (peds, vehs) = world(t);
            let truth = peds.iter().map(|p| (Key { veh: false, id: p.id }, p.pos)).chain(vehs.iter().map(|c| (Key { veh: true, id: c.id }, c.pos)));
            for (k, pos) in truth {
                let Some(&(sent, at)) = shown.get(&k) else {
                    assert!(stale_ms.is_none(), "{k:?} missing at {t}");
                    continue;
                };
                let then = if k.veh { world(sent).1[usize::from(k.id)].pos } else { world(sent).0[usize::from(k.id)].pos };
                assert!(dist(then, at) < 0.02, "{k:?} shown wrong for its time");
                // it is where it is now, or it was sent lately
                if let Some(ms) = stale_ms {
                    assert!(dist(pos, at) < 0.02 || t - sent <= ms, "{k:?} stale: sent at {sent}, now {t}");
                }
            }
        }
        (inb.unknown, bytes / 60)
    }

    #[test]
    fn loss_never_leaves_a_stale_or_wrong_mirror() {
        for seed in 1..=4 {
            let (unknown, bps) = lossy(0.04, seed * 7919, Some(1_500));
            assert!(bps < 12_000, "{bps}");
            let (unknown2, _) = lossy(0.20, seed * 104_729, None);
            assert!(unknown + unknown2 < 200, "{unknown} {unknown2}");
        }
        let (unknown, bps) = lossy(0.0, 1, Some(1_000));
        assert_eq!(unknown, 0);
        eprintln!("60 people and cars near a joiner, clean link: {bps} B/s");
    }

    #[test]
    fn acknowledgements_count_the_window() {
        let mut inb = Inbound::default();
        let f = |seq: u16| MirrorFrame { seq, ..MirrorFrame::default() };
        for s in [65_534u16, 65_535, 1, 2] {
            inb.take(&f(s));
        }
        // 0 was lost
        assert_eq!(inb.ack(), Some((2, 0b1101)));
        assert_eq!(inb.ack(), None, "once per frame got");
        inb.take(&f(40));
        assert_eq!(inb.ack(), Some((40, 0)), "too far back to say");
    }
}
