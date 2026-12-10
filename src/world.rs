//! Host side of the mirrored world: which ambient entities to stream and the ids they go out
//! under. Only entities within `RADIUS` of some player count, nearest first, up to the budget.
//!
//! What is streamed stays streamed (round 26): the pick ranks an entity already streamed as if it
//! were half as far and 10 m nearer, so one at the edge of the budget is not dropped and picked
//! again as the players move about. Ids are stable while an entity stays picked, are kept
//! ID_HOLD after it drops out (longer than a joiner keeps it in its interest, mirror::GRACE), and
//! then go to the entity that waits longest, the id freed longest ago first: a joiner never sees
//! one entity turn into another under an id it still shows.

use std::collections::HashMap;

pub const RADIUS: f32 = 150.0;
/// How long a dropped entity's id is kept before it can go to another entity (s). Longer than
/// a joiner's interest keeps an entity the host stopped seeing (mirror::GRACE, 3 s).
pub const ID_HOLD: f64 = 5.0;
/// An entity already streamed keeps its place to this far past RADIUS (m), and ranks as if it
/// were STICK times as far and KEEP m nearer.
pub const KEEP: f32 = 10.0;
pub const STICK: f32 = 0.5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub key: [u64; 2],
    pub pos: [f32; 3],
}

fn dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt()
}

/// Indexes of the candidates to stream: within `radius` of a player (those `kept` within
/// radius + KEEP), the nearest to any player first (the kept ranked as STICK times as far and
/// KEEP m nearer), at most `max`, no handle twice.
pub fn pick(cands: &[Candidate], players: &[[f32; 3]], radius: f32, max: usize, kept: &dyn Fn([u64; 2]) -> bool) -> Vec<usize> {
    let mut near: Vec<(f32, usize)> = cands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let d = players.iter().map(|&p| dist(p, c.pos)).fold(f32::INFINITY, f32::min);
            let k = kept(c.key);
            (d.is_finite() && d <= radius + if k { KEEP } else { 0.0 }).then_some((if k { d * STICK - KEEP } else { d }, i))
        })
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mut seen = std::collections::HashSet::new();
    near.into_iter().filter(|&(_, i)| seen.insert(cands[i].key)).map(|(_, i)| i).take(max).collect()
}

/// Stable ids (0..cap) for entity handles.
#[derive(Debug)]
pub struct Ids {
    cap: u16,
    live: HashMap<[u64; 2], (u16, f64)>,
    /// When each id was last given up (never used: not here, so first).
    freed: HashMap<u16, f64>,
    /// The time of the last assign: an entity stamped with it is streamed now.
    last: f64,
}

impl Ids {
    pub fn new(cap: u16) -> Self {
        Ids { cap, live: HashMap::new(), freed: HashMap::new(), last: f64::NAN }
    }

    /// Ids for `keys` (picked now, at `now` seconds); None for one when every id is in use.
    pub fn assign(&mut self, keys: &[[u64; 2]], now: f64) -> Vec<Option<u16>> {
        let freed = &mut self.freed;
        self.live.retain(|_, v| {
            let keep = now - v.1 <= ID_HOLD;
            if !keep {
                freed.insert(v.0, now);
            }
            keep
        });
        self.last = now;
        keys.iter()
            .map(|k| {
                if let Some(v) = self.live.get_mut(k) {
                    v.1 = now;
                    return Some(v.0);
                }
                let used: std::collections::HashSet<u16> = self.live.values().map(|v| v.0).collect();
                let id = (0..self.cap).filter(|i| !used.contains(i)).min_by(|a, b| self.freed.get(a).unwrap_or(&f64::NEG_INFINITY).total_cmp(self.freed.get(b).unwrap_or(&f64::NEG_INFINITY)).then(a.cmp(b)))?;
                self.live.insert(*k, (id, now));
                Some(id)
            })
            .collect()
    }

    pub fn id_of(&self, key: [u64; 2]) -> Option<u16> {
        self.live.get(&key).map(|v| v.0)
    }

    /// Whether `key` was streamed at the last assign.
    pub fn current(&self, key: [u64; 2]) -> bool {
        self.live.get(&key).is_some_and(|v| v.1 == self.last)
    }
}

/// How many of `cap` ids the pick may fill: the rest are for the held ids of what dropped out,
/// so a newcomer gets an id at once.
pub fn streamable(cap: usize) -> usize {
    cap - cap / 8
}

/// The host's pick and ids for people and cars.
#[derive(Debug)]
pub struct Selector {
    pub peds: Ids,
    pub vehs: Ids,
}

impl Default for Selector {
    fn default() -> Self {
        Selector { peds: Ids::new(crate::proto::MAX_PEDS as u16), vehs: Ids::new(crate::proto::MAX_VEHS as u16) }
    }
}

impl Selector {
    /// Of `cands` (people, or cars when `veh`) near `players` at `now` (s): the ones to stream,
    /// as (index, id).
    pub fn choose(&mut self, veh: bool, cands: &[Candidate], players: &[[f32; 3]], now: f64) -> Vec<(usize, u16)> {
        let (ids, cap) = if veh { (&mut self.vehs, crate::proto::MAX_VEHS) } else { (&mut self.peds, crate::proto::MAX_PEDS) };
        let picked = pick(cands, players, RADIUS, streamable(cap), &|k| ids.current(k));
        let keys: Vec<[u64; 2]> = picked.iter().map(|&i| cands[i].key).collect();
        picked.into_iter().zip(ids.assign(&keys, now)).filter_map(|(i, id)| Some((i, id?))).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn c(k: u64, x: f32) -> Candidate {
        Candidate { key: [k, 0], pos: [x, 0.0, 0.0] }
    }

    #[test]
    fn nearest_to_any_player_within_the_radius() {
        let cands = [c(1, 100.0), c(2, 10.0), c(3, 1000.0), c(4, 990.0), c(5, 5000.0), c(2, 11.0)];
        let players = [[0.0, 0.0, 0.0], [1000.0, 0.0, 0.0]];
        assert_eq!(pick(&cands, &players, RADIUS, 10, &|_| false), [2, 1, 3, 0], "the far one out, a handle once");
        assert_eq!(pick(&cands, &players, RADIUS, 2, &|_| false), [2, 1]);
        assert!(pick(&cands, &[], RADIUS, 10, &|_| false).is_empty());
    }

    #[test]
    fn what_is_streamed_keeps_its_place() {
        let players = [[0.0; 3]];
        // two places, three people: the one at 60 m is streamed, one at 40 m comes
        let kept = |k: [u64; 2]| k[0] == 1;
        assert_eq!(pick(&[c(1, 60.0), c(2, 40.0), c(3, 50.0)], &players, RADIUS, 2, &kept), [0, 1], "60 m streamed ranks as 20 m");
        // a newcomer much nearer takes the place of the farthest streamed one
        assert_eq!(pick(&[c(1, 60.0), c(2, 15.0)], &players, RADIUS, 1, &kept), [1]);
        assert_eq!(pick(&[c(1, 60.0), c(2, 25.0)], &players, RADIUS, 1, &kept), [0]);
        // past the radius it stays a little, then goes
        assert_eq!(pick(&[c(1, RADIUS + 5.0)], &players, RADIUS, 1, &kept), [0]);
        assert!(pick(&[c(1, RADIUS + KEEP + 1.0)], &players, RADIUS, 1, &kept).is_empty());
        assert!(pick(&[c(2, RADIUS + 5.0)], &players, RADIUS, 1, &kept).is_empty(), "not streamed: only within the radius");
    }

    #[test]
    fn ids_are_stable_capped_and_reused_late_and_oldest_first() {
        let mut ids = Ids::new(2);
        assert_eq!(ids.assign(&[[1, 0], [2, 0]], 0.0), [Some(0), Some(1)]);
        assert!(ids.current([1, 0]) && ids.current([2, 0]));
        assert_eq!(ids.assign(&[[2, 0], [3, 0]], 1.0), [Some(1), None], "1 still holds id 0");
        assert!(!ids.current([1, 0]) && ids.current([2, 0]));
        assert_eq!(ids.assign(&[[2, 0], [3, 0]], ID_HOLD - 0.1), [Some(1), None], "held for ID_HOLD after it was last picked");
        assert_eq!(ids.assign(&[[2, 0], [3, 0]], ID_HOLD + 0.1), [Some(1), Some(0)], "id 0 free again");
        assert_eq!(ids.id_of([3, 0]), Some(0));
        assert_eq!(ids.id_of([1, 0]), None);
        // of the free ids, the one given up longest ago goes first
        let mut ids = Ids::new(4);
        ids.assign(&[[1, 0], [2, 0], [3, 0]], 0.0);
        ids.assign(&[[1, 0], [3, 0]], 3.0);
        ids.assign(&[[1, 0], [3, 0]], 6.0); // id 1 given up
        ids.assign(&[[3, 0]], 9.0);
        ids.assign(&[[3, 0]], 12.0); // id 0 given up
        assert_eq!(ids.assign(&[[3, 0], [4, 0], [5, 0], [6, 0]], 13.0), [Some(2), Some(3), Some(1), Some(0)], "never used, then freed longest ago");
    }

    #[test]
    fn the_selector_leaves_ids_for_newcomers() {
        let mut s = Selector::default();
        let players = [[0.0; 3]];
        let cands: Vec<Candidate> = (0..80).map(|i| c(i, 5.0 + i as f32)).collect();
        let got = s.choose(false, &cands, &players, 0.0);
        assert_eq!(got.len(), streamable(crate::proto::MAX_PEDS));
        // the farthest streamed one drops for a newcomer next to the player, who gets an id at once
        let mut more = cands.clone();
        more.push(c(999, 1.0));
        let got = s.choose(false, &more, &players, 0.1);
        assert!(got.iter().any(|&(i, _)| i == 80), "the newcomer is in");
        assert_eq!(got.len(), streamable(crate::proto::MAX_PEDS));
    }
}
