//! Smoothing remote movement.
//!
//! Samples arrive about 20 times a second (players) or 10 (the mirrored world), each stamped with
//! the sender's own clock. A `Track` plays them back on that clock, a little behind: the samples
//! are spaced as they were read, not as the network happened to deliver them, so jitter, the
//! host's batching and a lost datagram do not shake the puppet. How far behind adapts to the
//! link: about two sample intervals on a clean one (one lost sample is covered), more when
//! samples run late.
//!
//! Between samples the pose follows a curve through both positions and velocities. Past the
//! newest sample it is carried along the velocity for at most `MAX_EXTRAPOLATE`, then held.
//!
//! `Smooth` sits between the track and an entity that is put in place every frame (vehicles): it
//! spreads a correction over a few frames instead of jumping, and snaps only past a hard limit.

use std::collections::VecDeque;

/// The least and most a track plays behind the newest sample (s).
pub const MIN_DELAY: f64 = 0.100;
pub const MAX_DELAY: f64 = 0.600;
pub const MAX_EXTRAPOLATE: f64 = 0.250;
const KEEP: usize = 32;
/// Two samples farther apart than this (m) plus what this speed (m/s) covers between them are a
/// teleport: nothing is shown on the line between them.
const TELEPORT: f32 = 10.0;
const TELEPORT_SPEED: f32 = 200.0;
/// A sender clock that jumps by more than this (s) starts the track over (a rejoin, a stall).
const RESTART: f64 = 5.0;
/// The time constant `Smooth` closes a position error with (s), and a heading error.
const BLEND: f64 = 0.15;
const TURN: f64 = 0.08;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pose {
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
}

#[derive(Debug)]
pub struct Track {
    /// (sender time in s, unwrapped; pose), oldest first.
    samples: VecDeque<(f64, Pose)>,
    /// The newest sample's raw sender clock (ms) and its unwrapped time.
    last: Option<(u32, f64)>,
    /// The smallest (arrival - sender time) seen lately: the clock offset plus the fastest trip.
    base: Option<f64>,
    /// How far behind the fastest trip samples have been running (s), a slowly falling peak.
    late: f64,
    /// The sender's sample interval (s), averaged.
    interval: f64,
    /// How far behind the newest fastest-trip sample we play (s).
    delay: f64,
}

impl Default for Track {
    fn default() -> Self {
        Track { samples: VecDeque::new(), last: None, base: None, late: 0.0, interval: 0.05, delay: MIN_DELAY }
    }
}

/// Heading from `a` to `b` by the short way round, degrees in [0, 360).
pub fn lerp_heading(a: f32, b: f32, t: f32) -> f32 {
    let d = (b - a + 540.0).rem_euclid(360.0) - 180.0;
    (a + d * t).rem_euclid(360.0)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

/// The point at `k` (0..1) of the curve from `a` to `b`, `dt` seconds apart, that leaves `a` and
/// reaches `b` at their velocities (cubic Hermite). A velocity that does not fit the step at all
/// (a teleport, a wrong reading) falls back to the straight line.
fn curve(a: &Pose, b: &Pose, dt: f32, k: f32) -> [f32; 3] {
    let step = [b.pos[0] - a.pos[0], b.pos[1] - a.pos[1], b.pos[2] - a.pos[2]];
    let len = (step[0] * step[0] + step[1] * step[1] + step[2] * step[2]).sqrt();
    let speed = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt() * dt;
    if speed(a.vel) > 2.0 * len + 0.5 || speed(b.vel) > 2.0 * len + 0.5 {
        return lerp3(a.pos, b.pos, k);
    }
    let (k2, k3) = (k * k, k * k * k);
    let (h00, h10, h01, h11) = (2.0 * k3 - 3.0 * k2 + 1.0, k3 - 2.0 * k2 + k, -2.0 * k3 + 3.0 * k2, k3 - k2);
    let mut out = [0.0; 3];
    for i in 0..3 {
        out[i] = h00 * a.pos[i] + h10 * dt * a.vel[i] + h01 * b.pos[i] + h11 * dt * b.vel[i];
    }
    out
}

impl Track {
    /// A sample that arrived at `arrival` (our clock, s), read by its sender at `sent_ms` (the
    /// sender's clock, ms, wrapping). Repeats and samples older than the newest are dropped.
    pub fn push(&mut self, arrival: f64, sent_ms: u32, p: Pose) {
        let st = match self.last {
            None => f64::from(sent_ms) / 1000.0,
            Some((raw, st)) => {
                let d = f64::from(sent_ms.wrapping_sub(raw) as i32) / 1000.0;
                if d.abs() > RESTART {
                    // another run of the sender's clock: nothing we hold relates to it
                    *self = Track::default();
                    f64::from(sent_ms) / 1000.0
                } else if d <= 0.0 {
                    return;
                } else {
                    self.interval += (d.clamp(0.01, 0.5) - self.interval) * 0.1;
                    st + d
                }
            }
        };
        let step = self.last.map_or(0.0, |l| st - l.1);
        self.last = Some((sent_ms, st));
        // the offset between the clocks, by the fastest trip; it may creep up 1 ms a second so a
        // clock drift or a route that got longer is followed
        let off = arrival - st;
        let base = self.base.map_or(off, |b| (b + step * 0.001).min(off));
        self.base = Some(base);
        let late = off - base;
        self.late = if late > self.late { late } else { self.late + (late - self.late) * 0.01 };
        // behind by two intervals (one lost sample is bridged) plus how late samples run
        let want = (2.0 * self.interval + self.late + 0.010).clamp(MIN_DELAY, MAX_DELAY);
        self.delay += (want - self.delay).clamp(-0.002, 0.010);
        self.samples.push_back((st, p));
        while self.samples.len() > KEEP {
            self.samples.pop_front();
        }
    }

    pub fn newest(&self) -> Option<(f64, Pose)> {
        self.samples.back().copied()
    }

    pub fn is_empty(&self) -> bool {
        self.samples.is_empty()
    }

    /// How far behind the newest sample this track plays now (s).
    pub fn delay(&self) -> f64 {
        self.delay
    }

    /// The pose to show at `now` (our clock, the one `push` got arrivals on).
    pub fn at(&self, now: f64) -> Option<Pose> {
        let t = now - self.base? - self.delay;
        let (&(t0, first), &(tn, last)) = (self.samples.front()?, self.samples.back()?);
        if t <= t0 {
            return Some(first);
        }
        if t >= tn {
            let past = t - tn;
            if past > MAX_EXTRAPOLATE {
                // nothing new for too long: stand where the velocity carried it, not moving
                let dt = MAX_EXTRAPOLATE as f32;
                return Some(Pose { pos: [last.pos[0] + last.vel[0] * dt, last.pos[1] + last.vel[1] * dt, last.pos[2] + last.vel[2] * dt], heading: last.heading, vel: [0.0; 3] });
            }
            let dt = past as f32;
            return Some(Pose { pos: [last.pos[0] + last.vel[0] * dt, last.pos[1] + last.vel[1] * dt, last.pos[2] + last.vel[2] * dt], ..last });
        }
        let i = self.samples.iter().position(|s| s.0 > t)?;
        let ((ta, a), (tb, b)) = (self.samples[i - 1], self.samples[i]);
        let dt = (tb - ta) as f32;
        let k = ((t - ta) / (tb - ta)) as f32;
        // a teleport is not a way to travel along: the old place until the new one is due
        let far = (0..3).map(|i| (b.pos[i] - a.pos[i]).powi(2)).sum::<f32>().sqrt();
        if far > TELEPORT + TELEPORT_SPEED * dt {
            return Some(Pose { vel: [0.0; 3], ..a });
        }
        // a long gap (many samples lost): the straight line, the curve would swing wide
        let pos = if dt <= 0.5 { curve(&a, &b, dt, k) } else { lerp3(a.pos, b.pos, k) };
        Some(Pose { pos, heading: lerp_heading(a.heading, b.heading, k), vel: lerp3(a.vel, b.vel, k) })
    }
}

/// What an entity that is put in place every frame is given: the track's pose with corrections
/// spread over a few frames. While the track moves steadily this adds no lag at all (the shown
/// pose is carried along the track's velocity first, and only the remaining error is blended).
#[derive(Default, Debug, Clone, Copy)]
pub struct Smooth {
    shown: Option<(f64, Pose)>,
    /// Times the error was past the hard limit and the pose jumped.
    pub snaps: u32,
}

impl Smooth {
    /// The pose to place at `now` for the track's `target`; an error over `snap` m jumps there.
    pub fn step(&mut self, now: f64, target: Pose, snap: f32) -> Pose {
        let Some((then, shown)) = self.shown else {
            self.shown = Some((now, target));
            return target;
        };
        let dt = (now - then).clamp(0.0, 0.25);
        if dt <= 0.0 {
            return shown;
        }
        let d = dt as f32;
        let carried = [shown.pos[0] + target.vel[0] * d, shown.pos[1] + target.vel[1] * d, shown.pos[2] + target.vel[2] * d];
        let err = [target.pos[0] - carried[0], target.pos[1] - carried[1], target.pos[2] - carried[2]];
        // how far off over the ground and how far off in height are judged apart: a height error
        // (a slope read a moment late, a ramp) is never added to the distance
        if err[0].hypot(err[1]) > snap || err[2].abs() > snap {
            self.snaps += 1;
            self.shown = Some((now, target));
            return target;
        }
        let k = (1.0 - (-dt / BLEND).exp()) as f32;
        let pos = [carried[0] + err[0] * k, carried[1] + err[1] * k, carried[2] + err[2] * k];
        let heading = lerp_heading(shown.heading, target.heading, (1.0 - (-dt / TURN).exp()) as f32);
        // the velocity the entity really has between the two frames (the game's physics and wheels
        // go by it)
        let vel = [(pos[0] - shown.pos[0]) / d, (pos[1] - shown.pos[1]) / d, (pos[2] - shown.pos[2]) / d];
        let out = Pose { pos, heading, vel };
        self.shown = Some((now, out));
        out
    }

    pub fn reset(&mut self) {
        self.shown = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn p(x: f32, h: f32, vx: f32) -> Pose {
        Pose { pos: [x, 0.0, 0.0], heading: h, vel: [vx, 0.0, 0.0] }
    }

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-3
    }

    #[test]
    fn interpolates_between_samples_by_the_senders_clock() {
        let mut t = Track::default();
        // the sender's clock runs 7 s ahead of ours; the trip takes 30 ms
        t.push(1.03, 8_000, p(0.0, 0.0, 10.0));
        t.push(1.08, 8_050, p(0.5, 10.0, 10.0));
        t.push(1.13, 8_100, p(1.0, 20.0, 10.0));
        assert!((t.delay() - MIN_DELAY).abs() < 0.03, "a clean link plays close to the least delay: {}", t.delay());
        // shows sender time 8.075: halfway between the last two
        let at = t.at(1.03 + 0.075 + t.delay()).unwrap();
        assert!(close(at.pos[0], 0.75), "{at:?}");
        assert!(close(at.heading, 15.0));
        assert_eq!(t.at(0.5).unwrap(), p(0.0, 0.0, 10.0), "before the first sample: the first");
    }

    #[test]
    fn extrapolates_then_holds_still() {
        let mut t = Track::default();
        t.push(1.0, 0, p(0.0, 0.0, 4.0));
        let d = t.delay();
        assert!(close(t.at(1.1 + d).unwrap().pos[0], 0.4), "100 ms past the newest");
        let held = t.at(9.0).unwrap();
        assert!(close(held.pos[0], 1.0), "capped at 250 ms");
        assert_eq!(held.vel, [0.0; 3], "and not moving any more");
    }

    #[test]
    fn heading_takes_the_short_way() {
        assert!(close(lerp_heading(350.0, 10.0, 0.5), 0.0));
        assert!(close(lerp_heading(10.0, 350.0, 0.25), 5.0));
        assert!(close(lerp_heading(90.0, 270.0, 0.0), 90.0));
    }

    #[test]
    fn repeats_and_old_samples_are_dropped_and_the_buffer_is_bounded() {
        let mut t = Track::default();
        t.push(2.0, 2_000, p(2.0, 0.0, 0.0));
        t.push(2.1, 1_000, p(1.0, 0.0, 0.0));
        t.push(2.2, 2_000, p(9.0, 0.0, 0.0));
        assert_eq!(t.newest().unwrap().1.pos[0], 2.0, "the host repeats a state it has nothing newer for");
        for i in 0..100u32 {
            t.push(3.0 + f64::from(i) * 0.05, 3_000 + i * 50, p(0.0, 0.0, 0.0));
        }
        assert_eq!(t.samples.len(), KEEP);
        assert!(Track::default().at(1.0).is_none());
    }

    #[test]
    fn the_senders_clock_may_wrap_or_start_over() {
        let mut t = Track::default();
        t.push(1.00, u32::MAX - 20, p(0.0, 0.0, 1.0));
        t.push(1.05, 29, p(1.0, 0.0, 1.0));
        assert_eq!(t.samples.len(), 2, "a wrap is 50 ms like any other");
        assert!((t.samples[1].0 - t.samples[0].0 - 0.05).abs() < 1e-6);
        // the player rejoined: its clock starts again
        t.push(9.0, 500_000, p(50.0, 0.0, 0.0));
        assert_eq!(t.samples.len(), 1);
        assert!(close(t.at(9.2).unwrap().pos[0], 50.0));
    }

    #[test]
    fn a_teleport_is_not_travelled() {
        let mut t = Track::default();
        t.push(1.00, 1_000, p(0.0, 0.0, 0.0));
        t.push(1.05, 1_050, p(0.0, 0.0, 0.0));
        t.push(1.10, 1_100, p(300.0, 90.0, 0.0));
        t.push(1.15, 1_150, p(300.0, 90.0, 0.0));
        let d = t.delay();
        for i in 0..20 {
            let x = t.at(1.0 + d + f64::from(i) * 0.01).unwrap().pos[0];
            assert!(x.abs() < 0.01 || (x - 300.0).abs() < 0.01, "never on the line between: {x}");
        }
        assert!(close(t.at(1.2 + d).unwrap().pos[0], 300.0));
        // a fast car is not a teleport: 90 m/s is 4.5 m a sample
        let mut t = Track::default();
        t.push(1.00, 1_000, p(0.0, 0.0, 90.0));
        t.push(1.05, 1_050, p(4.5, 0.0, 90.0));
        assert!(close(t.at(1.025 + t.delay()).unwrap().pos[0], 2.25));
    }

    /// A small deterministic generator.
    struct Rng(u64);
    impl Rng {
        fn f(&mut self) -> f64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            (self.0 % 1_000_000) as f64 / 1_000_000.0
        }
    }

    /// A car on a winding road: where it is and how it moves at `t` (about 25 m/s, turning,
    /// speeding up and slowing down).
    fn car(t: f64) -> Pose {
        let x = 25.0 * t + 6.0 * (0.9 * t).sin();
        let y = 30.0 * (0.35 * t).sin();
        let vx = 25.0 + 5.4 * (0.9 * t).cos();
        let vy = 10.5 * (0.35 * t).cos();
        Pose { pos: [x as f32, y as f32, 0.0], heading: ((-vx).atan2(vy).to_degrees() as f32).rem_euclid(360.0), vel: [vx as f32, vy as f32, 0.0] }
    }

    /// What a watcher sees of `car` over a network: the worst difference between how far it moves
    /// in a frame and how far the real car does (m: a stutter or a lurch), the worst distance from where the car really was `delay` ago (m), and
    /// the snaps. `rate` samples a second, one-way `lag` ± `jitter` s, `loss` of them lost; the
    /// watcher draws 100 frames a second.
    fn watch(rate: f64, lag: f64, jitter: f64, loss: f64, seed: u64, smooth: bool) -> (f32, f32, u32) {
        let mut rng = Rng(seed);
        let mut arrivals: Vec<(f64, u32, Pose)> = Vec::new();
        let mut t = 0.0;
        while t < 60.0 {
            if rng.f() >= loss {
                // as it reaches the other side: quantised (protocol 6), as a player state at 20 a
                // second or as a mirrored car at 10
                let c = car(t);
                let p = if rate > 15.0 {
                    let w = crate::proto::wire_state(crate::proto::PlayerState { pos: c.pos, heading: c.heading, vel: c.vel, ..Default::default() });
                    Pose { pos: w.pos, heading: w.heading, vel: w.vel }
                } else {
                    let (pos, heading, vel) = crate::mirror::unquantise(true, crate::mirror::quantise(true, c.pos, c.heading, c.vel));
                    Pose { pos, heading, vel }
                };
                arrivals.push((t + lag + rng.f() * jitter, (t * 1000.0) as u32 + 4_000_000, p));
            }
            t += 1.0 / rate;
        }
        arrivals.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut track = Track::default();
        let mut sm = Smooth::default();
        let (mut next, mut prev): (usize, Option<Pose>) = (0, None);
        let (mut worst_jump, mut worst_off) = (0f32, 0f32);
        let mut now = 0.0;
        while now < 60.0 {
            while next < arrivals.len() && arrivals[next].0 <= now {
                track.push(arrivals[next].0, arrivals[next].1, arrivals[next].2);
                next += 1;
            }
            if let Some(raw) = track.at(now) {
                let shown = if smooth { sm.step(now, raw, 15.0) } else { raw };
                // after the first seconds (the delay settles)
                if now > 5.0 {
                    // where the car was at the sender time we are showing
                    let truth = car(now - lag - track.delay());
                    if let Some(pv) = prev {
                        // how far it moved this frame against how far the real car moves in one
                        let moved = (shown.pos[0] - pv.pos[0]).hypot(shown.pos[1] - pv.pos[1]);
                        let own = truth.vel[0].hypot(truth.vel[1]) * 0.01;
                        worst_jump = worst_jump.max((moved - own).abs());
                    }
                    worst_off = worst_off.max((shown.pos[0] - truth.pos[0]).hypot(shown.pos[1] - truth.pos[1]));
                }
                prev = Some(shown);
            }
            now += 0.01;
        }
        (worst_jump, worst_off, sm.snaps)
    }

    #[test]
    fn a_car_is_smooth_on_a_clean_link() {
        let (jump, off, snaps) = watch(20.0, 0.02, 0.0, 0.0, 1, true);
        assert!(jump < 0.02, "no jump beyond the car's own motion: {jump}");
        assert!(off < 0.3, "on the car's path: {off}");
        assert_eq!(snaps, 0);
    }

    #[test]
    fn a_car_does_not_rubber_band_under_lag_jitter_and_loss() {
        // one-way 50 to 150 ms (100 to 300 ms round trip), jitter up to 60 ms, 2 to 5 % loss
        for (i, (lag, jitter, loss)) in [(0.05, 0.02, 0.02), (0.10, 0.04, 0.03), (0.10, 0.04, 0.04), (0.15, 0.06, 0.05), (0.15, 0.03, 0.05)].into_iter().enumerate() {
            for seed in 1..=5u64 {
                let (jump, off, snaps) = watch(20.0, lag, jitter, loss, seed * 7919 + i as u64, true);
                // 25 m/s is 25 cm a frame: a correction never adds more than about a third of that
                assert!(jump < 0.10, "lag {lag} jitter {jitter} loss {loss} seed {seed}: jump {jump}");
                assert!(off < 1.5, "lag {lag} jitter {jitter} loss {loss} seed {seed}: off the path by {off}");
                assert_eq!(snaps, 0, "lag {lag} jitter {jitter} loss {loss} seed {seed}");
            }
        }
    }

    #[test]
    fn the_mirrored_world_at_ten_a_second_holds_up_too() {
        for seed in 1..=5u64 {
            let (jump, off, snaps) = watch(10.0, 0.10, 0.04, 0.05, seed * 31, true);
            assert!(jump < 0.15, "seed {seed}: jump {jump}");
            assert!(off < 2.5, "seed {seed}: off the path by {off}");
            assert_eq!(snaps, 0);
        }
    }

    /// `cargo test --lib interp::tests::report -- --ignored --nocapture`: the numbers for the log.
    #[test]
    #[ignore]
    fn report() {
        println!("rate  lag  jitter loss | worst jump (cm) raw / smoothed | off path (m) raw / smoothed | snaps");
        for (rate, lag, jitter, loss) in [(20.0, 0.02, 0.0, 0.0), (20.0, 0.05, 0.02, 0.02), (20.0, 0.10, 0.04, 0.03), (20.0, 0.15, 0.06, 0.05), (20.0, 0.15, 0.10, 0.10), (10.0, 0.10, 0.04, 0.05)] {
            let (mut a, mut b) = ((0f32, 0f32, 0), (0f32, 0f32, 0));
            for seed in 1..=10u64 {
                let (r, s) = (watch(rate, lag, jitter, loss, seed * 977, false), watch(rate, lag, jitter, loss, seed * 977, true));
                a = (a.0.max(r.0), a.1.max(r.1), a.2 + r.2);
                b = (b.0.max(s.0), b.1.max(s.1), b.2 + s.2);
            }
            println!("{rate:>4} {:>4.0} {:>6.0} {:>4.0}% | {:>8.1} / {:>6.1} | {:>6.2} / {:>5.2} | {}", lag * 1000.0, jitter * 1000.0, loss * 100.0, a.0 * 100.0, b.0 * 100.0, a.1, b.1, b.2);
        }
    }

    #[test]
    fn the_delay_follows_the_link() {
        let run = |jitter: f64| {
            let mut rng = Rng(99);
            let mut t = Track::default();
            for i in 0..400u32 {
                let sent = f64::from(i) * 0.05;
                t.push(sent + 0.1 + rng.f() * jitter, i * 50, car(sent));
            }
            t.delay()
        };
        assert!(run(0.0) < 0.13, "clean: {}", run(0.0));
        assert!((0.15..0.25).contains(&run(0.08)), "80 ms of jitter is covered: {}", run(0.08));
        assert!(run(2.0) <= MAX_DELAY);
    }

    #[test]
    fn smooth_spreads_a_correction_and_snaps_past_the_limit() {
        let mut s = Smooth::default();
        let still = |x: f32| Pose { pos: [x, 0.0, 0.0], heading: 0.0, vel: [0.0; 3] };
        assert_eq!(s.step(0.0, still(0.0), 10.0).pos[0], 0.0);
        // the target is suddenly 2 m on: closed over a few frames, never in one
        let mut last = 0.0;
        for i in 1..=100 {
            let x = s.step(f64::from(i) * 0.01, still(2.0), 10.0).pos[0];
            assert!(x - last < 0.2, "frame {i}: {last} to {x}");
            assert!(x >= last);
            last = x;
        }
        assert!(last > 1.95, "it gets there: {last}");
        // far past the limit: there at once
        assert_eq!(s.step(1.02, still(50.0), 10.0).pos[0], 50.0);
        assert_eq!(s.snaps, 1);
        // 12 m off over the ground and 12 m in height: each within the limit, so blended
        let mut s = Smooth::default();
        let at = |x: f32, z: f32| Pose { pos: [x, 0.0, z], heading: 0.0, vel: [0.0; 3] };
        s.step(0.0, at(0.0, 0.0), 15.0);
        let got = s.step(0.01, at(12.0, 12.0), 15.0);
        assert!(s.snaps == 0 && got.pos[0] < 1.0 && got.pos[2] < 1.0, "{got:?}");
    }
}
