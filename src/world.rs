//! Host side of the mirrored world: which ambient entities to stream and the ids they go out
//! under. Only entities within `RADIUS` of some player count, nearest first, up to the budget.
//! Ids are stable while an entity stays picked and are reused a while after it drops out.

use std::collections::HashMap;

pub const RADIUS: f32 = 150.0;
/// How long a dropped entity's id is kept before it can go to another entity (s).
pub const ID_HOLD: f64 = 2.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Candidate {
    pub key: [u64; 2],
    pub pos: [f32; 3],
}

fn dist2(a: [f32; 3], b: [f32; 3]) -> f32 {
    let d = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    d[0] * d[0] + d[1] * d[1] + d[2] * d[2]
}

/// Indexes of the candidates to stream: within `radius` of a player, the nearest to any player
/// first, at most `max`, no handle twice.
pub fn pick(cands: &[Candidate], players: &[[f32; 3]], radius: f32, max: usize) -> Vec<usize> {
    let r2 = radius * radius;
    let mut near: Vec<(f32, usize)> = cands
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            let d = players.iter().map(|&p| dist2(p, c.pos)).fold(f32::INFINITY, f32::min);
            (d.is_finite() && d <= r2).then_some((d, i))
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
}

impl Ids {
    pub fn new(cap: u16) -> Self {
        Ids { cap, live: HashMap::new() }
    }

    /// Ids for `keys` (picked now, at `now` seconds); None for one when every id is in use.
    pub fn assign(&mut self, keys: &[[u64; 2]], now: f64) -> Vec<Option<u16>> {
        self.live.retain(|_, v| now - v.1 <= ID_HOLD);
        keys.iter()
            .map(|k| {
                if let Some(v) = self.live.get_mut(k) {
                    v.1 = now;
                    return Some(v.0);
                }
                let used: std::collections::HashSet<u16> = self.live.values().map(|v| v.0).collect();
                let id = (0..self.cap).find(|i| !used.contains(i))?;
                self.live.insert(*k, (id, now));
                Some(id)
            })
            .collect()
    }

    pub fn id_of(&self, key: [u64; 2]) -> Option<u16> {
        self.live.get(&key).map(|v| v.0)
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
        assert_eq!(pick(&cands, &players, RADIUS, 10), [2, 1, 3, 0], "the far one out, a handle once");
        assert_eq!(pick(&cands, &players, RADIUS, 2), [2, 1]);
        assert!(pick(&cands, &[], RADIUS, 10).is_empty());
    }

    #[test]
    fn ids_are_stable_capped_and_reused_after_the_hold() {
        let mut ids = Ids::new(2);
        assert_eq!(ids.assign(&[[1, 0], [2, 0]], 0.0), [Some(0), Some(1)]);
        assert_eq!(ids.assign(&[[2, 0], [3, 0]], 1.0), [Some(1), None], "1 still holds id 0");
        assert_eq!(ids.assign(&[[2, 0], [3, 0]], 2.5), [Some(1), Some(0)], "id 0 free again");
        assert_eq!(ids.id_of([3, 0]), Some(0));
        assert_eq!(ids.id_of([1, 0]), None);
    }
}
