//! Cars a peer makes in its own world, for the host and the other peers.
//!
//! The trainer's menu and `/car` come through `spawn.rs`, which rewrites
//! `spawn-journal.txt` beside `worldsmith.log` (the trainer's folder) with `try <model>` and then
//! `ok <model>`.
//! The host does not expose a car-spawn event, but that journal and the game's vehicle list
//! together tell us which car just appeared next to the player. A car already known, already
//! shared, mirrored from another player, or the player's own car is never taken again.

use crate::ws_api::Nearby;
use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;

/// How near the player a newly spawned trainer car must be (m). The trainer puts it about 2.5 m
/// ahead; the margin covers a big model and a fast spawn. It stays inside the host's own check
/// (`session::CAR_REACH`, from the player's last state), or the host refuses the share while the
/// joiner thinks the car is shared.
pub const REACH: f32 = 25.0;
/// Cars one player shares at once. The host keeps a separate, larger cap.
pub const MAX_LOCAL: usize = 6;
/// A model from the journal is looked for this long: the game can take a moment to make the car.
pub const PENDING: std::time::Duration = std::time::Duration::from_secs(5);

/// The journal the trainer writes beside its log (`worldsmith.log`): the trainer's folder, one up
/// from the plugins folder this DLL was loaded from.
pub fn journal_path() -> Option<PathBuf> {
    crate::workshop::plugins_dir().as_deref().and_then(journal_beside)
}

/// The journal for a plugins folder: `<trainer folder>\spawn-journal.txt`.
pub fn journal_beside(plugins: &std::path::Path) -> Option<PathBuf> {
    plugins.parent().map(|t| t.join("spawn-journal.txt"))
}

/// The model of the last completed trainer spawn in `text`, once.
pub fn journal_model(text: &str) -> Option<u64> {
    text.lines().rev().find_map(|l| l.strip_prefix("ok ").and_then(|h| u64::from_str_radix(h.trim(), 16).ok()))
}

/// Watches the journal file. The file is rewritten as `try <model>` and then `ok <model>`, so a
/// change of file stamp, not only of model, is a new spawn. That catches two cars of the same
/// model in a row. The first file seen when the plugin loads is a baseline: a car from before
/// the session must not appear. If there is no file yet, the first file that appears is a spawn.
#[derive(Default)]
pub struct JournalWatch {
    stamp: Option<(u128, u64)>,
    checked: bool,
    seen: Option<u64>,
}

impl JournalWatch {
    /// The file stamp and its last `ok` model (`None` when the file is missing or has no `ok`).
    /// Returns the model once for each newly changed stamp.
    pub fn observe(&mut self, stamp: Option<(u128, u64)>, model: Option<u64>) -> Option<u64> {
        let Some(stamp) = stamp else {
            // A file that appears after this point is a spawn, not a baseline.
            self.checked = true;
            return None;
        };
        if self.stamp == Some(stamp) {
            return None;
        }
        let baseline = !self.checked && self.seen.is_none();
        self.stamp = Some(stamp);
        self.checked = true;
        let model = model?;
        self.seen = Some(model);
        (!baseline).then_some(model)
    }
}

/// The next share id, never 0. Ids wrap; an id still used by a live car is skipped.
pub fn next_share_id(next: &mut u16, live: &BTreeMap<u16, [u64; 2]>) -> u16 {
    loop {
        *next = next.wrapping_add(1);
        if *next != 0 && !live.contains_key(next) {
            return *next;
        }
    }
}

/// The new car of `model` nearest the player: not in `known` (cars seen before the journal
/// changed), not in `excluded` (our car, a puppet, or a car already shared), and inside `REACH`.
/// The nearest one wins so a trainer spawn ahead of the player is not confused with traffic.
pub fn candidate(model: u64, at: [f32; 3], cars: &[Nearby], known: &HashSet<[u64; 2]>, recent: &HashSet<[u64; 2]>, excluded: &HashSet<[u64; 2]>) -> Option<Nearby> {
    cars.iter()
        .filter(|c| c.model == model && c.handle[0] != 0 && (!known.contains(&c.handle) || recent.contains(&c.handle)) && !excluded.contains(&c.handle))
        .filter(|c| {
            let d = [c.pos[0] - at[0], c.pos[1] - at[1], c.pos[2] - at[2]];
            d.iter().all(|v| v.is_finite()) && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] <= REACH * REACH
        })
        .min_by(|a, b| a.dist.total_cmp(&b.dist))
        .copied()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn car(handle: u64, model: u64, x: f32) -> Nearby {
        Nearby { handle: [handle, 1], model, pos: [x, 0.0, 0.0], dist: x.abs() }
    }

    #[test]
    fn two_cars_of_one_model_are_two_spawns() {
        let mut w = JournalWatch::default();
        assert_eq!(w.observe(Some((1, 12)), journal_model("ok 00000000000000aa\n")), None, "the old file is a baseline");
        assert_eq!(w.observe(Some((2, 12)), journal_model("try 00000000000000aa\n")), None, "a try is not ready");
        assert_eq!(w.observe(Some((3, 13)), journal_model("ok 00000000000000aa\n")), Some(0xaa), "the second same-model car is new");
        assert_eq!(w.observe(Some((4, 13)), journal_model("ok 00000000000000aa\n")), Some(0xaa), "a rewrite with a new stamp is new");
        assert_eq!(w.observe(Some((4, 13)), journal_model("ok 00000000000000aa\n")), None, "the same file is not");
    }

    #[test]
    fn the_first_file_after_none_is_a_spawn() {
        let mut w = JournalWatch::default();
        assert_eq!(w.observe(None, None), None, "no file yet");
        assert_eq!(w.observe(Some((5, 10)), journal_model("ok 00000000000000cc\n")), Some(0xcc), "the first file is a spawn");
    }

    #[test]
    fn only_a_new_car_near_the_player_is_taken() {
        let old = car(1, 0xaa, 2.0);
        let far = car(2, 0xaa, 100.0);
        let puppet = car(3, 0xaa, 1.0);
        let new = car(4, 0xaa, 4.0);
        let mut known = HashSet::from([old.handle]);
        let excluded = HashSet::from([puppet.handle]);
        let recent = HashSet::new();
        let got = candidate(0xaa, [0.0; 3], &[old, far, puppet, new], &known, &recent, &excluded).expect("the new car");
        assert_eq!(got.handle, new.handle);
        known.insert(new.handle);
        assert_eq!(candidate(0xaa, [0.0; 3], &[old, far, puppet, new], &known, &recent, &excluded), None, "not twice");
        // The car can be seen a moment before the journal says it is ready: a recent handle is allowed.
        let recent = HashSet::from([new.handle]);
        assert_eq!(candidate(0xaa, [0.0; 3], &[new], &known, &recent, &excluded).map(|c| c.handle), Some(new.handle));
        assert_eq!(candidate(0xbb, [0.0; 3], &[new], &known, &recent, &excluded), None, "another model");
    }

    #[test]
    fn the_journal_is_beside_the_trainer_log_and_the_reach_inside_the_hosts() {
        let p = journal_beside(std::path::Path::new(r"C:\game\mods\worldsmith\plugins")).unwrap();
        assert_eq!(p, std::path::Path::new(r"C:\game\mods\worldsmith\spawn-journal.txt"));
        assert!(REACH < crate::session::CAR_REACH, "a car the joiner shares must pass the host's distance check");
    }

    #[test]
    fn share_ids_skip_zero_and_live_ids() {
        let mut local = BTreeMap::new();
        local.insert(1, [10, 1]);
        local.insert(2, [11, 1]);
        let mut next = 0;
        assert_eq!(next_share_id(&mut next, &local), 3);
        local.insert(3, [12, 1]);
        assert_eq!(next_share_id(&mut next, &local), 4);
        let mut next = u16::MAX - 1;
        local.clear();
        local.insert(0, [1, 1]);
        assert_eq!(next_share_id(&mut next, &local), u16::MAX);
    }
}
