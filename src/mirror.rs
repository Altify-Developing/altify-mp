//! The host's mirrored world, per joiner: what each joiner is sent of it and how often.
//!
//! Interest: every mirrored entity sits in a ring around the joiner it would go to. Near, it is
//! sent at the link's full mirror rate; in the middle ring at a third of it; far, not at all (the
//! joiner is told it left, and removes it). What is due goes out most relevant first (the longest
//! overdue, the nearest, cars before people at the same distance) until the joiner's byte budget
//! for the second is spent; what did not fit is overdue the next time and so comes first then.

use crate::proto::{EntPed, EntVeh, MAX_PEDS, MAX_VEHS};
use std::collections::HashMap;

/// People nearer than this (m) to a joiner go at the full rate, up to FAR at a third of it.
pub const PED_NEAR: f32 = 40.0;
pub const PED_FAR: f32 = 120.0;
/// Cars are seen from further away and move faster.
pub const VEH_NEAR: f32 = 70.0;
pub const VEH_FAR: f32 = 150.0;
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

/// What the host knows of one entity on one joiner.
#[derive(Clone, Debug, Default)]
pub struct Ent {
    /// Host clock (ms) of the last sample sent.
    pub last_sent: Option<u32>,
}

/// One joiner's side of the mirrored world.
#[derive(Debug, Default)]
pub struct View {
    pub ents: HashMap<Key, Ent>,
    tokens: f64,
    at: Option<u32>,
    last_keep: Option<u32>,
    last_mask: Mask,
}

/// What goes to one joiner this time.
#[derive(Debug, Default, PartialEq)]
pub struct Plan {
    /// Indexes into the snapshot's people and cars, most relevant first.
    pub peds: Vec<usize>,
    pub vehs: Vec<usize>,
    pub mask: Mask,
    /// The mask must go out (it changed, or it was not said for a while).
    pub keep: bool,
}

impl View {
    /// What to send at `t` (host clock, ms) to a joiner at `me`, of the snapshot `peds` and
    /// `vehs`, at `rate` samples a second near it and within `budget` bytes a second. `cost` says
    /// what an entity's sample costs (bytes) and `frame` what a frame costs on top.
    #[allow(clippy::too_many_arguments)]
    pub fn plan(&mut self, t: u32, me: [f32; 3], peds: &[EntPed], vehs: &[EntVeh], rate: f32, budget: u32, cost: impl Fn(Key, &Ent) -> usize, frame: usize) -> Plan {
        let dt = self.at.map_or(1000, |a| t.wrapping_sub(a).min(1000));
        self.at = Some(t);
        let budget = f64::from(budget);
        self.tokens = (self.tokens + budget * f64::from(dt) / 1000.0).min(budget * SAVE);
        let every = (1000.0 / rate.clamp(0.5, 30.0)) as u32;
        let mut mask = Mask::default();
        // (priority, index, key)
        let mut due: Vec<(f32, usize, Key)> = Vec::new();
        let all = peds.iter().map(|p| (Key { veh: false, id: p.id }, p.pos)).chain(vehs.iter().map(|v| (Key { veh: true, id: v.id }, v.pos)));
        let n_peds = peds.len();
        for (i, (k, pos)) in all.enumerate() {
            let d = dist(me, pos);
            let r = ring(k.veh, d);
            if r == Ring::Far || mask.has(k) {
                continue;
            }
            mask.set(k);
            let ival = if r == Ring::Near { every } else { every * MID_EVERY };
            let e = self.ents.entry(k).or_default();
            // a sample is due a little early rather than a whole snapshot late
            let since = e.last_sent.map_or(u32::MAX / 2, |s| t.wrapping_sub(s));
            if since.saturating_add(ival / 4) >= ival {
                let over = (since as f32 / ival as f32).min(5.0);
                due.push((over * relevance(k.veh, d), if k.veh { i - n_peds } else { i }, k));
            }
        }
        // what left the interest is forgotten: back in, it is new again
        self.ents.retain(|k, _| mask.has(*k));
        due.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.2.cmp(&b.2)));
        let mut plan = Plan { mask, ..Plan::default() };
        let mut frames = 0;
        for (_, i, k) in due {
            let e = &self.ents[&k];
            let c = cost(k, e) as f64;
            let more = if (k.veh && plan.vehs.is_empty()) || (!k.veh && plan.peds.is_empty()) { frame as f64 } else { 0.0 };
            if self.tokens < c + more {
                continue;
            }
            self.tokens -= c + more;
            frames += usize::from(more > 0.0);
            if let Some(e) = self.ents.get_mut(&k) {
                e.last_sent = Some(t);
            }
            if k.veh { plan.vehs.push(i) } else { plan.peds.push(i) }
        }
        plan.keep = mask != self.last_mask || self.last_keep.is_none_or(|l| t.wrapping_sub(l) >= KEEP_EVERY) || frames > 0;
        if plan.keep {
            self.last_keep = Some(t);
            self.last_mask = mask;
            if frames == 0 {
                self.tokens -= frame as f64;
            }
        }
        plan
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ped(id: u16, x: f32) -> EntPed {
        EntPed { id, pos: [x, 0.0, 0.0], ..EntPed::default() }
    }
    fn veh(id: u16, x: f32) -> EntVeh {
        EntVeh { id, pos: [x, 0.0, 0.0], ..EntVeh::default() }
    }

    #[test]
    fn rings_rates_and_the_mask() {
        let peds = [ped(0, 10.0), ped(1, 80.0), ped(2, 500.0)];
        let vehs = [veh(0, 100.0), veh(1, 200.0)];
        let mut v = View::default();
        let mut sent = [0u32; 5];
        for i in 0..30u32 {
            let p = v.plan(i * 100, [0.0; 3], &peds, &vehs, 10.0, 100_000, |_, _| 40, 60);
            assert_eq!(p.mask, Mask { peds: 0b011, vehs: 0b01 }, "the far ones are out");
            p.peds.iter().for_each(|&i| sent[i] += 1);
            p.vehs.iter().for_each(|&i| sent[3 + i] += 1);
        }
        assert_eq!(sent, [30, 10, 0, 10, 0], "near every time, the middle every third, far never");
    }

    #[test]
    fn the_budget_holds_and_the_nearest_go_first() {
        let peds: Vec<EntPed> = (0..60).map(|i| ped(i, 5.0 + f32::from(i))).collect();
        let mut v = View::default();
        let (mut bytes, mut first) = (0usize, Vec::new());
        for i in 0..100u32 {
            let p = v.plan(i * 100, [0.0; 3], &peds, &[], 10.0, 8_000, |_, _| 40, 60);
            if i == 0 {
                first = p.peds.clone();
            }
            bytes += p.peds.len() * 40 + if p.peds.is_empty() { 0 } else { 60 };
        }
        // 10 s at 8 KB/s, and what the first quarter second saved
        assert!(bytes <= 82_000 && bytes > 70_000, "{bytes}");
        assert!(first.windows(2).all(|w| w[0] < w[1]), "nearest first: {first:?}");
        // starved ones are overdue and get their turn: everyone is sent within the 10 s
        let mut v = View::default();
        let mut seen = [false; 60];
        for i in 0..100u32 {
            for j in v.plan(i * 100, [0.0; 3], &peds, &[], 10.0, 8_000, |_, _| 40, 60).peds {
                seen[j] = true;
            }
        }
        assert!(seen.iter().all(|s| *s));
    }

    #[test]
    fn leaving_the_interest_is_said_and_coming_back_is_new() {
        let mut v = View::default();
        let p = v.plan(0, [0.0; 3], &[ped(3, 10.0)], &[], 10.0, 100_000, |_, _| 40, 60);
        assert!(p.keep && p.mask.has(Key { veh: false, id: 3 }));
        let p = v.plan(100, [0.0; 3], &[ped(3, 300.0)], &[], 10.0, 100_000, |_, _| 40, 60);
        assert!(p.keep && p.mask == Mask::default() && p.peds.is_empty(), "{p:?}");
        assert!(v.ents.is_empty());
        let p = v.plan(150, [0.0; 3], &[ped(3, 10.0)], &[], 10.0, 100_000, |_, _| 40, 60);
        assert_eq!(p.peds, [0], "back at once, not when its old turn comes");
        // nothing changes: the mask is said again every KEEP_EVERY
        let keeps = (1..=20u32).filter(|i| v.plan(150 + i * 100, [0.0; 3], &[ped(3, 10.0)], &[], 10.0, 100_000, |_, _| 40, 60).keep).count();
        assert_eq!(keeps, 20, "a sample goes with its mask");
        let keeps = (1..=20u32).filter(|i| v.plan(3000 + i * 100, [0.0; 3], &[ped(3, 100.0)], &[], 0.5, 100_000, |_, _| 40, 60).keep).count();
        assert!((4..=7).contains(&keeps), "{keeps}");
    }
}
