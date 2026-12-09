//! Smoothing remote movement: samples arrive about 20 times a second; puppets are drawn
//! `DELAY` behind, between the two samples around that moment. Past the newest sample the pose is
//! extrapolated along the velocity for at most `MAX_EXTRAPOLATE`, then held.

use std::collections::VecDeque;

pub const DELAY: f64 = 0.100;
pub const MAX_EXTRAPOLATE: f64 = 0.250;
const KEEP: usize = 16;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Pose {
    pub pos: [f32; 3],
    pub heading: f32,
    pub vel: [f32; 3],
}

#[derive(Default, Debug)]
pub struct Track {
    samples: VecDeque<(f64, Pose)>,
}

/// Heading from `a` to `b` by the short way round, degrees in [0, 360).
pub fn lerp_heading(a: f32, b: f32, t: f32) -> f32 {
    let d = (b - a + 540.0).rem_euclid(360.0) - 180.0;
    (a + d * t).rem_euclid(360.0)
}

fn lerp3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t, a[2] + (b[2] - a[2]) * t]
}

impl Track {
    /// A sample received at `t` seconds. Older-than-newest samples are dropped.
    pub fn push(&mut self, t: f64, p: Pose) {
        if self.samples.back().is_some_and(|b| t <= b.0) {
            return;
        }
        self.samples.push_back((t, p));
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

    /// The pose to show at `now` (seconds, same clock as `push`).
    pub fn at(&self, now: f64) -> Option<Pose> {
        let t = now - DELAY;
        let (&(t0, first), &(tn, last)) = (self.samples.front()?, self.samples.back()?);
        if t <= t0 {
            return Some(first);
        }
        if t >= tn {
            let dt = (t - tn).min(MAX_EXTRAPOLATE) as f32;
            return Some(Pose { pos: [last.pos[0] + last.vel[0] * dt, last.pos[1] + last.vel[1] * dt, last.pos[2] + last.vel[2] * dt], ..last });
        }
        let i = self.samples.iter().position(|s| s.0 > t)?;
        let ((ta, a), (tb, b)) = (self.samples[i - 1], self.samples[i]);
        let k = ((t - ta) / (tb - ta)) as f32;
        Some(Pose { pos: lerp3(a.pos, b.pos, k), heading: lerp_heading(a.heading, b.heading, k), vel: lerp3(a.vel, b.vel, k) })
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
    fn interpolates_between_samples_100ms_back() {
        let mut t = Track::default();
        t.push(1.00, p(0.0, 0.0, 10.0));
        t.push(1.05, p(0.5, 10.0, 10.0));
        t.push(1.10, p(1.0, 20.0, 10.0));
        let at = t.at(1.175).unwrap(); // shows 1.075: halfway between 1.05 and 1.10
        assert!(close(at.pos[0], 0.75), "{at:?}");
        assert!(close(at.heading, 15.0));
        assert_eq!(t.at(0.5).unwrap(), p(0.0, 0.0, 10.0), "before the first sample: the first");
    }

    #[test]
    fn extrapolates_then_holds() {
        let mut t = Track::default();
        t.push(1.0, p(0.0, 0.0, 4.0));
        assert!(close(t.at(1.2).unwrap().pos[0], 0.4), "100 ms past the newest");
        assert!(close(t.at(9.0).unwrap().pos[0], 1.0), "capped at 250 ms");
    }

    #[test]
    fn heading_takes_the_short_way() {
        assert!(close(lerp_heading(350.0, 10.0, 0.5), 0.0));
        assert!(close(lerp_heading(10.0, 350.0, 0.25), 5.0));
        assert!(close(lerp_heading(90.0, 270.0, 0.0), 90.0));
    }

    #[test]
    fn old_and_duplicate_samples_are_dropped_and_the_buffer_is_bounded() {
        let mut t = Track::default();
        t.push(2.0, p(2.0, 0.0, 0.0));
        t.push(1.0, p(1.0, 0.0, 0.0));
        t.push(2.0, p(9.0, 0.0, 0.0));
        assert_eq!(t.newest().unwrap().1.pos[0], 2.0);
        for i in 0..100 {
            t.push(3.0 + f64::from(i), p(0.0, 0.0, 0.0));
        }
        assert_eq!(t.samples.len(), KEEP);
        assert!(Track::default().at(1.0).is_none());
    }
}
