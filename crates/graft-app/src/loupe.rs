//! The loupe's motion: it follows the pointer with a slight lag, as a critically damped spring
//! (no overshoot). Positions are logical pixels in the viewer.

/// Stiffness, radians per second: a jump is 94% made up after 90 ms, and a steadily moving
/// pointer is followed 40 ms behind.
const OMEGA: f64 = 50.0;
/// Close enough to stop (logical px, and px per second).
const REST: (f64, f64) = (0.2, 4.0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Follow {
    pub pos: (f64, f64),
    pub target: (f64, f64),
    vel: (f64, f64),
}

impl Follow {
    /// At rest on `p`.
    pub fn at(p: (f64, f64)) -> Self {
        Follow {
            pos: p,
            target: p,
            vel: (0.0, 0.0),
        }
    }

    /// Moves `dt` seconds on. Returns true once it has arrived (it then sits on the target).
    pub fn step(&mut self, dt: f64) -> bool {
        // The exact solution of x'' = -ω²(x - target) - 2ωx' over dt: stable for any dt.
        let e = (-OMEGA * dt).exp();
        let axis = |x: f64, v: f64, target: f64| {
            let y = x - target;
            let k = v + OMEGA * y;
            (target + (y + k * dt) * e, (v - OMEGA * k * dt) * e)
        };
        let (x, vx) = axis(self.pos.0, self.vel.0, self.target.0);
        let (y, vy) = axis(self.pos.1, self.vel.1, self.target.1);
        self.pos = (x, y);
        self.vel = (vx, vy);
        let off = (x - self.target.0).hypot(y - self.target.1);
        let speed = vx.hypot(vy);
        if off < REST.0 && speed < REST.1 {
            *self = Follow::at(self.target);
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(f: &mut Follow, seconds: f64) -> bool {
        let mut arrived = false;
        for _ in 0..(seconds * 1000.0).round() as usize {
            arrived = f.step(0.001);
        }
        arrived
    }

    #[test]
    fn eases_onto_a_jump_without_overshoot() {
        let mut f = Follow::at((0.0, 0.0));
        f.target = (100.0, 0.0);
        run(&mut f, 0.03);
        let early = f.pos.0;
        run(&mut f, 0.06);
        // Moving at once, most of the way after 90 ms, never past the target.
        assert!(early > 10.0 && early < 60.0, "{early}");
        assert!(f.pos.0 > 90.0 && f.pos.0 <= 100.0, "{}", f.pos.0);
        assert!(run(&mut f, 0.3));
        assert_eq!(f.pos, (100.0, 0.0));
    }

    #[test]
    fn trails_a_moving_pointer_slightly() {
        // 1000 px/s to the right: about 40 ms (40 px) behind.
        let mut f = Follow::at((0.0, 0.0));
        for i in 1..=500 {
            f.target = (i as f64, 0.0);
            f.step(0.001);
        }
        let lag = f.target.0 - f.pos.0;
        assert!((lag - 40.0).abs() < 2.0, "lag {lag}");
    }

    #[test]
    fn long_frames_stay_stable() {
        let mut f = Follow::at((0.0, 0.0));
        f.target = (50.0, -20.0);
        for _ in 0..10 {
            f.step(0.25);
            assert!(f.pos.0 <= 50.0 && f.pos.1 >= -20.0, "{:?}", f.pos);
        }
        assert_eq!(f.pos, (50.0, -20.0));
    }
}
