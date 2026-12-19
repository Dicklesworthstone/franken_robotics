//! Fixed-height, planar four-foot reference task. Only supporting feet
//! transmit force. Each uses the existing Coulomb contact solver and a
//! share of the chassis inertia. There is no force servo on the base.
//! The prespecified trot, fixed height and per-foot block approximation
//! do not model roll, pitch, falls or coupled free-base contact.
use super::super::{Axis, World};
use super::{Cohort, Error, Stats, cohort::Body};
use frob_algebra::group::{
    context::{Anchor, Placement, Support},
    quad::FRONT_UM,
};
use frob_contact::{ContactProblem, solve_lorentz_socp};
use frob_control::symmetry::use_group::Twist;
use frob_core::id::hash_blob;

pub(super) const DT: f64 = 0.0025;
pub(super) const SUBSTEPS: u32 = 80;
pub(super) const PERIOD: f64 = DT * SUBSTEPS as f64;
const MASS: f64 = 8. + 4. * 0.22;
const A: f64 = 0.26;
const B: f64 = 0.19;
const INERTIA: f64 = 8. * (0.65 * 0.65 + 0.35 * 0.35) / 12. + 4. * 0.22 * (A * A + B * B);
const FEET: [[f64; 2]; 4] = [[A, B], [A, -B], [-A, B], [-A, -B]];
const SCALE: f64 = 0.48;
const LIMIT: f64 = 0.64 / SCALE;
const SOLVE_TOL: f64 = 1e-11;
const GRAVITY: i64 = 9_810_000;
const MAX_RANGE: f64 = 6.;

pub(super) fn axes(sigma: f64) -> [Axis; 8] {
    [Axis {
        lower: -LIMIT,
        upper: LIMIT,
        sigma,
    }; 8]
}

fn sensor(x: i64, y: i64, kind: &[u8]) -> Placement {
    Placement {
        at: Anchor::Grid([x, y, 0]),
        facing: None,
        card: hash_blob(kind),
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct Scene {
    pub range_mm: i64,
    pub lateral: i64,
    pub rate: i64,
    pub transverse: i64,
    pub traction: [u32; 2],
    pub phase: bool,
    pub cohort: Cohort,
    pub reverse: bool,
}
fn in_stance(i: usize, phase: bool) -> bool {
    (i == 0 || i == 3) == phase
}

impl Scene {
    fn body(self) -> Body {
        Body::for_cohort(self.cohort, MASS, INERTIA)
    }

    fn forward_sign(self) -> i64 {
        if self.reverse { -1 } else { 1 }
    }

    pub fn progress(self, displacement: f64) -> f64 {
        displacement * self.forward_sign() as f64
    }

    fn friction(self, world_y: f64) -> f64 {
        let [left, right] = self.traction;
        if world_y.abs() < 1e-12 {
            0.0005 * f64::from(left + right)
        } else {
            0.001 * f64::from(if world_y > 0. { left } else { right })
        }
    }

    fn command(self) -> Twist {
        let forward = 240_000 + 180_000 * (self.range_mm - 2400) / 2100;
        Twist {
            linear: [self.forward_sign() * forward, self.lateral, 0],
            angular: [0, 0, self.rate],
        }
    }

    pub fn atom(self) -> World {
        let mount = if self.cohort == Cohort::Symmetric {
            0
        } else {
            FRONT_UM
        };
        let plane = self.forward_sign() * (mount + 1000 * self.range_mm);
        let mut patch = vec![sensor(plane, 0, b"front plane")];
        for (i, mu) in self.traction.iter().enumerate() {
            patch.push(sensor(
                0,
                if i == 0 { 190_000 } else { -190_000 },
                &mu.to_le_bytes(),
            ));
        }
        let support = (0..4)
            .map(|i| Support {
                loaded: in_stance(i, self.phase),
                slipping: false,
                phase: 0,
            })
            .collect();
        World {
            gravity: [0, self.transverse, -GRAVITY],
            support,
            patch,
            command: self.command(),
            multiplicity: 1,
        }
    }

    pub fn mirrored(mut self) -> Self {
        self.lateral = -self.lateral;
        self.rate = -self.rate;
        self.transverse = -self.transverse;
        self.traction.swap(0, 1);
        self.phase = !self.phase;
        self
    }

    pub fn fore_aft(mut self) -> Self {
        self.reverse = !self.reverse;
        self.rate = -self.rate;
        self.phase = !self.phase;
        self
    }

    pub fn goal(self) -> [f64; 3] {
        let goal = self.command();
        [
            goal.linear[0] as f64 * 1e-6,
            goal.linear[1] as f64 * 1e-6,
            goal.angular[2] as f64 * 1e-6,
        ]
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct State {
    position: [f64; 2],
    yaw: f64,
    velocity: [f64; 2],
    omega: f64,
    pub tick: u32,
}

fn body_frame(yaw: f64, [x, y]: [f64; 2]) -> [f64; 2] {
    let (s, c) = yaw.sin_cos();
    [c * x + s * y, c * y - s * x]
}

#[derive(Clone, Debug)]
pub(super) struct Step {
    pub reward: f64,
    pub rates: [f64; 3],
    pub stats: Stats,
}

impl State {
    pub fn observe(&self, scene: Scene) -> Vec<f64> {
        let [x, y, rate] = scene.goal();
        let v = body_frame(self.yaw, self.velocity);
        let tilt = body_frame(self.yaw, [0., scene.transverse as f64 / 100_000.]);
        let heading = self.yaw.cos();
        let offset = scene.body().com_y;
        let traction = |y| (scene.friction(self.position[1] + heading * (y - offset)) - 0.92) / 0.4;
        let mut obs = vec![
            x / 0.4,
            y / 0.10,
            rate / 0.25,
            v[0] / 0.4,
            v[1] / 0.14,
            self.omega / 0.35,
            tilt[0],
            tilt[1],
            traction(B),
            traction(-B),
        ];
        let phase = scene.phase ^ !self.tick.is_multiple_of(2);
        for i in 0..4 {
            obs.push(if in_stance(i, phase) { 1. } else { 0. });
        }
        let depth = if scene.cohort == Cohort::Symmetric {
            // A centred omnidirectional range finder measures the nearest
            // point on the plane, whichever way the body is facing.
            (scene.range_mm as f64 * 0.001 - scene.progress(self.position[0]))
                .abs()
                .min(MAX_RANGE)
        } else {
            // Intersect the mounted, forward-pointing beam with the
            // fixed plane in the world. range_mm is the initial depth.
            let mount = FRONT_UM as f64 * 1e-6;
            let wall = scene.range_mm as f64 * 0.001 + mount;
            if heading > 0. {
                let origin = self.position[0] + self.yaw.sin() * offset;
                ((wall - origin) / heading - mount).clamp(0., MAX_RANGE)
            } else {
                MAX_RANGE
            }
        };
        obs.push((depth - 3.45) / 1.05);
        obs
    }

    pub fn displacement(&self) -> [f64; 2] {
        self.position
    }
    pub fn nominal(&self, scene: Scene) -> Vec<f64> {
        let [x, y, rate] = scene.goal();
        let offset = scene.body().com_y;
        FEET.iter()
            .flat_map(|&[a, b]| [(x - rate * (b - offset)) / SCALE, (y + rate * a) / SCALE])
            .collect()
    }

    pub fn step(
        &mut self,
        scene: Scene,
        limited: &[f64],
        iterations: usize,
    ) -> Result<Step, Error> {
        if limited.len() != 8 || limited.iter().any(|x| !x.is_finite() || x.abs() > LIMIT) {
            return Err(Error::Invalid("invalid limited foot command"));
        }
        let mut stats = Stats::default();
        let position = self.position;
        let yaw = self.yaw;
        let phase = scene.phase ^ !self.tick.is_multiple_of(2);
        let mut next = self.clone();
        for _ in 0..SUBSTEPS {
            next.substep(scene, limited, phase, iterations, &mut stats)?;
        }
        let d = body_frame(
            yaw,
            [
                next.position[0] - position[0],
                next.position[1] - position[1],
            ],
        );
        let rates = [d[0] / PERIOD, d[1] / PERIOD, (next.yaw - yaw) / PERIOD];
        let e = errors(rates, scene.goal());
        let reward = -(e[0] * e[0] + e[1] * e[1] + e[2] * e[2]) / 3.;
        if !reward.is_finite() {
            return Err(Error::Invalid("nonfinite physical reward"));
        }
        next.tick += 1;
        *self = next;
        Ok(Step {
            reward,
            rates,
            stats,
        })
    }

    fn substep(
        &mut self,
        scene: Scene,
        limited: &[f64],
        phase: bool,
        iterations: usize,
        stats: &mut Stats,
    ) -> Result<(), Error> {
        let (s, c) = self.yaw.sin_cos();
        let mut free = self.velocity;
        free[1] += DT * scene.transverse as f64 * 1e-6;
        let [vx, vy] = body_frame(self.yaw, free);
        let mut impulse = [0.; 3];
        // Jacobi contact update, simultaneous over the diagonal pair.
        // The two supporting blocks each see half the body mass and
        // half its yaw inertia. They share the resulting momentum.
        let body = scene.body();
        let (m, j) = (2. / body.mass, 2. / body.inertia);
        for (i, &[x, y]) in FEET.iter().enumerate() {
            if !in_stance(i, phase) {
                continue;
            }
            let y = y - body.com_y;
            let world_y = self.position[1] + s * x + c * y;
            let mu = scene.friction(world_y);
            let v_free = [
                -DT * (GRAVITY as f64) * 1e-6,
                vx - self.omega * y - limited[2 * i] * SCALE,
                vy + self.omega * x - limited[2 * i + 1] * SCALE,
            ];
            let delassus = [
                [m, 0., 0.],
                [0., m + j * y * y, -j * x * y],
                [0., -j * x * y, m + j * x * x],
            ];
            let solved = solve_lorentz_socp(
                ContactProblem {
                    v_free,
                    delassus,
                    mu,
                    restitution: 0.,
                },
                iterations,
                SOLVE_TOL,
            )
            .map_err(|_| Error::Invalid("invalid quadruped contact"))?;
            if !solved.residual.is_finite()
                || solved.residual > SOLVE_TOL
                || solved.impulse.fn_n <= 0.
            {
                return Err(Error::Contact {
                    tick: self.tick,
                    foot: i,
                    residual: solved.residual,
                });
            }
            let (tx, ty) = (solved.impulse.ft1, solved.impulse.ft2);
            impulse[0] += tx;
            impulse[1] += ty;
            impulse[2] += x * ty - y * tx;
            stats.active_contacts += 1;
            stats.solver_iterations += solved.iterations as u64;
            stats.max_residual = stats.max_residual.max(solved.residual);
            stats.patch_contacts += u64::from(mu <= 0.10);
            stats.overloads += u64::from(tx.abs().max(ty.abs()) >= 145. * DT);
        }
        self.velocity = [
            free[0] + (c * impulse[0] - s * impulse[1]) / body.mass,
            free[1] + (s * impulse[0] + c * impulse[1]) / body.mass,
        ];
        self.omega += impulse[2] / body.inertia;
        let [vx, vy] = body_frame(self.yaw, self.velocity);
        for (i, &[x, y]) in FEET.iter().enumerate() {
            if !in_stance(i, phase) {
                continue;
            }
            let dx = vx - self.omega * (y - body.com_y) - limited[2 * i] * SCALE;
            let dy = vy + self.omega * x - limited[2 * i + 1] * SCALE;
            stats.slip_samples += u64::from(dx.hypot(dy) > 0.10);
        }
        self.position[0] += DT * self.velocity[0];
        self.position[1] += DT * self.velocity[1];
        self.yaw += DT * self.omega;
        stats.environment_steps += 1;
        if !self
            .position
            .iter()
            .chain(&self.velocity)
            .chain([&self.yaw, &self.omega])
            .all(|x| x.is_finite())
        {
            return Err(Error::Invalid("nonfinite quadruped step"));
        }
        Ok(())
    }
}

pub(super) fn errors(rates: [f64; 3], goal: [f64; 3]) -> [f64; 3] {
    [
        (rates[0] - goal[0]) / 0.12,
        (rates[1] - goal[1]) / 0.10,
        (rates[2] - goal[2]) / 0.30,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounted_range_and_traction_follow_the_moving_body() {
        let scene = Scene {
            range_mm: 3000,
            lateral: 0,
            rate: 0,
            transverse: 0,
            traction: [90, 960],
            phase: true,
            cohort: Cohort::FrontLidar,
            reverse: false,
        };
        let mut state = State::default();
        let before = state.observe(scene);
        assert_ne!(before[8], before[9]);
        state.position = [0.25, B + 0.01];
        let moved = state.observe(scene);
        assert_eq!(moved[8], before[8]);
        assert_eq!(moved[9], before[8]);
        assert!(((before[14] - moved[14]) * 1.05 - 0.25).abs() < 1e-12);
        state.yaw = std::f64::consts::PI;
        let turned = state.observe(scene);
        assert_eq!(turned[14], (MAX_RANGE - 3.45) / 1.05);
    }
}
