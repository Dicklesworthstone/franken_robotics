//! Terrain-conditioned stance on a one-sided strip. The controller allocates
//! desired acceleration among the four feet. The referee independently
//! projects contact impulses onto the measured Coulomb disks, then advances
//! planar momentum, including yaw. This is a level, four-support task.

use super::Error;
use super::fixtures::{Fixture, design, leg_design};
use super::parity::Action;
use frob_algebra::group::context::Anchor;
use frob_contact::{ContactProblem, solve_lorentz_socp};
use frob_core::addr::{WorldAddr, block, uniform_f32};
use frob_core::id::Blake3;
use frob_core::proof::CanonicalEncoder;
use frob_core::qty::{
    Acceleration, AngularAcceleration, FrictionCoefficient, Impulse, Length, Ratio,
};
use frob_core::streams::{SCENE_FIELD, key};

const DT: f64 = 0.01;
const STEPS: usize = 100;
const MASS: f64 = 10.;
const INERTIA: f64 = 0.28;
const SPEED: f64 = 0.95;
const TOL: f64 = 1e-13;

type Pair = [f64; 2];
type Feet = [Pair; 4];

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Observation {
    /// Desired linear and angular acceleration in body coordinates.
    pub linear: [Acceleration; 2],
    pub angular: AngularAcceleration,
    pub friction: [FrictionCoefficient; 4],
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PatchEpisode {
    pub world: WorldAddr,
    pub friction: [FrictionCoefficient; 2],
    /// Negative mean squared speed error in units of (1 m/s)².
    pub score: Ratio,
    pub forward: Length,
    pub asymmetric: bool,
    /// Largest mirror discrepancy divided by that coordinate's SI unit.
    pub mirror_error: Ratio,
    pub contact_residual: Impulse,
    pub contacts: usize,
    /// World address, friction, contact commands and integrated trajectory.
    pub trajectory: Blake3,
    /// Integrated torso position, orientation and velocities at the horizon.
    pub final_state: Blake3,
}

#[derive(Debug, Clone, Copy)]
pub struct Stance {
    feet: Feet,
    terrain: bool,
    mirror: [usize; 4],
    strip: [[i64; 2]; 2],
}

impl Stance {
    pub fn new(fixture: &Fixture) -> Result<Self, Error> {
        let terrain = fixture
            .terrain()
            .ok_or(Error::Invalid("expected stance fixture"))?;
        let design = leg_design("quad-sym")?;
        let action = Action::new(&design, 1)?;
        let mirror = action
            .sites()
            .try_into()
            .map_err(|_| Error::Invalid("expected four feet"))?;
        let mut feet = [[0.; 2]; 4];
        for (xy, site) in feet.iter_mut().zip(&design.mechanical().layout().sites) {
            let Anchor::Grid([x, y, 0]) = site.at else {
                return Err(Error::Invalid("expected level hips"));
            };
            *xy = [x as f64 * 1e-6, y as f64 * 1e-6];
        }
        let scene = design::document(design::SCENE, "frob.scene/1", "slippery-strip")?;
        let root = scene.root();
        if root.get("normal").and_then(|v| design::numbers::<3>(v)) != Some([0, 1, 0])
            || root.get("offset_um").and_then(|v| v.as_int53().ok()) != Some(0)
        {
            return Err(Error::Invalid("expected positive-y slippery strip"));
        }
        let mut strip = [[0; 2]; 2];
        for (range, name) in strip
            .iter_mut()
            .zip(["positive_friction_ppm", "negative_friction_ppm"])
        {
            *range = root
                .get(name)
                .and_then(|v| design::numbers(v))
                .ok_or(Error::Invalid("missing friction range"))?;
            if range[0] <= 0 || range[1] < range[0] || range[1] > 1_000_000 {
                return Err(Error::Invalid("invalid kinetic friction range"));
            }
        }
        if strip[0][1] >= strip[1][0] {
            return Err(Error::Invalid("strip must be strictly slipperier"));
        }
        Ok(Self {
            feet,
            terrain,
            mirror,
            strip,
        })
    }

    /// Allocate the translational demand proportionally to traction.
    /// About the weighted center c, a tangential couple J(r-c) contributes
    /// zero net force. Its moment arm sum is Σw‖r-c‖². Choose its magnitude
    /// to cancel the uneven allocation's moment and track the requested yaw.
    pub fn command(&self, o: Observation) -> Result<[[Acceleration; 2]; 4], Error> {
        self.allocate(o)
            .map(|commands| commands.map(|foot| foot.map(Acceleration::new)))
    }

    fn allocate(&self, o: Observation) -> Result<Feet, Error> {
        let friction = o.friction.map(FrictionCoefficient::value);
        if o.linear.iter().any(|x| !x.value().is_finite())
            || !o.angular.value().is_finite()
            || friction.iter().any(|&x| !x.is_finite() || x <= 0.)
        {
            return Err(Error::Invalid("invalid observed stance"));
        }
        let observed = if self.terrain { friction } else { [1.; 4] };
        let sum = observed.iter().sum::<f64>();
        let weights = observed.map(|mu| 4. * mu / sum);
        let mut center = [0.; 2];
        for (w, [x, y]) in weights.into_iter().zip(self.feet) {
            center[0] += w * x * 0.25;
            center[1] += w * y * 0.25;
        }
        let arms = self.feet.map(|[x, y]| [x - center[0], y - center[1]]);
        let moment = weights
            .iter()
            .zip(arms)
            .map(|(w, [x, y])| w * (x * x + y * y))
            .sum::<f64>();
        if !moment.is_finite() || moment <= 0. {
            return Err(Error::Invalid("degenerate support"));
        }
        let [a, b] = o.linear.map(Acceleration::value);
        let scale =
            4. * (INERTIA / MASS * o.angular.value() - center[0] * b + center[1] * a) / moment;
        let output: Feet = std::array::from_fn(|i| {
            [
                weights[i] * (a - scale * arms[i][1]),
                weights[i] * (b + scale * arms[i][0]),
            ]
        });
        if output.iter().flatten().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("nonfinite allocation"));
        }
        Ok(output)
    }

    /// World addresses coincide for both controllers. Friction is a
    /// spatial field that is sampled once per strip, never per timestep.
    pub fn run(&self, world: WorldAddr) -> Result<PatchEpisode, Error> {
        let mut friction = [0.; 2];
        for (cell, ([lo, hi], mu)) in [0, 1]
            .into_iter()
            .zip(self.strip.into_iter().zip(&mut friction))
        {
            let address = key::by_cell(world, SCENE_FIELD, cell, "surface/friction")
                .map_err(|_| Error::Invalid("unregistered scene field"))?;
            *mu = (lo as f64 + (hi - lo) as f64 * f64::from(uniform_f32(block(address)[0]))) * 1e-6;
        }
        let mut normal = Body::default();
        let mut mirrored = Body::default();
        let mut trace = CanonicalEncoder::new();
        trace.str("frob.patch.trajectory/1");
        trace.u64(world.run_seed);
        for n in [world.namespace, world.world, world.episode, world.fork] {
            trace.u32(n);
        }
        for mu in friction {
            trace.u64(mu.to_bits());
        }
        let (mut score, mut mirror_error, mut worst) = (0f64, 0f64, 0f64);
        let mut asymmetric = false;
        let mut contacts = 0;
        for _ in 0..STEPS {
            let left = normal.observe(self.feet, friction, 1.);
            let right = mirrored.observe(self.feet, friction, -1.);
            let u = self.allocate(left)?;
            let v = self.allocate(right)?;
            for (i, j) in self.mirror.into_iter().enumerate() {
                trace.u64(left.friction[i].value().to_bits());
                trace.u64(u[i][0].to_bits());
                trace.u64(u[i][1].to_bits());
                asymmetric |=
                    (u[i][0] - u[j][0]).abs() > 1e-10 || (u[i][1] + u[j][1]).abs() > 1e-10;
                for delta in [
                    u[i][0] - v[j][0],
                    u[i][1] + v[j][1],
                    (left.friction[i] - right.friction[j]).value(),
                ] {
                    mirror_error = mirror_error.max(delta.abs());
                }
            }
            let a = normal.advance(self.feet, u, left.friction.map(FrictionCoefficient::value))?;
            let b =
                mirrored.advance(self.feet, v, right.friction.map(FrictionCoefficient::value))?;
            contacts += 4;
            worst = worst.max(a).max(b);
            for x in normal.coordinates() {
                trace.u64(x.to_bits());
            }
            for delta in [
                normal.x - mirrored.x,
                normal.y + mirrored.y,
                normal.yaw + mirrored.yaw,
                normal.vx - mirrored.vx,
                normal.vy + mirrored.vy,
                normal.omega + mirrored.omega,
            ] {
                mirror_error = mirror_error.max(delta.abs());
            }
            // One second of squared velocity error relative to the same
            // world-frame command. Yaw uses the hip radius as lever arm.
            score -= DT
                * ((normal.vx - SPEED).powi(2) + normal.vy.powi(2) + (0.35 * normal.omega).powi(2));
        }
        if !score.is_finite() {
            return Err(Error::Invalid("invalid trajectory return"));
        }
        let mut state = CanonicalEncoder::new();
        state.str("frob.patch.state/1");
        for x in normal.coordinates() {
            state.u64(x.to_bits());
        }
        Ok(PatchEpisode {
            world,
            friction: friction.map(FrictionCoefficient::new),
            score: Ratio::new(score),
            forward: Length::new(normal.x),
            asymmetric,
            mirror_error: Ratio::new(mirror_error),
            contact_residual: Impulse::new(worst),
            contacts,
            trajectory: trace.finish_digest(),
            final_state: state.finish_digest(),
        })
    }
}

#[derive(Debug, Default)]
struct Body {
    x: f64,
    y: f64,
    yaw: f64,
    vx: f64,
    vy: f64,
    omega: f64,
}

impl Body {
    fn coordinates(&self) -> [f64; 6] {
        [self.x, self.y, self.yaw, self.vx, self.vy, self.omega]
    }

    fn observe(&self, feet: Feet, surface: Pair, side: f64) -> Observation {
        let (s, c) = self.yaw.sin_cos();
        // A straight body-forward command and zero requested yaw torque
        // are common to both laws. Only measured traction distinguishes
        // the allocator's inputs. Never feed the patch side to the control.
        let ax = (5. * (SPEED - c * self.vx - s * self.vy)).clamp(-2., 2.);
        Observation {
            linear: [ax, 0.].map(Acceleration::new),
            angular: AngularAcceleration::new(0.),
            friction: feet
                .map(|[x, y]| {
                    let world_y = self.y + s * x + c * y;
                    if side * world_y > 0. {
                        surface[0]
                    } else {
                        surface[1]
                    }
                })
                .map(FrictionCoefficient::new),
        }
    }

    fn advance(&mut self, feet: Feet, u: Feet, mu: [f64; 4]) -> Result<f64, Error> {
        // Diagonal effective mass, one quarter per stance contact. Project
        // simultaneously before applying any update to the floating torso.
        let inv = 4. / MASS;
        let mut impulse = [0.; 3];
        let mut worst = 0f64;
        for (([x, y], [a, b]), friction) in feet.into_iter().zip(u).zip(mu) {
            let contact = solve_lorentz_socp(
                ContactProblem {
                    v_free: [-9.81 * DT, -a * DT, -b * DT],
                    delassus: [[inv, 0., 0.], [0., inv, 0.], [0., 0., inv]],
                    mu: friction,
                    restitution: 0.,
                },
                64,
                TOL,
            )
            .map_err(|_| Error::Invalid("invalid patch contact"))?;
            if !contact.residual.is_finite() || contact.residual > TOL || contact.impulse.fn_n <= 0.
            {
                return Err(Error::Invalid("patch contact did not converge"));
            }
            worst = worst.max(contact.residual);
            let (tx, ty) = (contact.impulse.ft1, contact.impulse.ft2);
            impulse[0] += tx;
            impulse[1] += ty;
            impulse[2] += x * ty - y * tx;
        }
        let [x, y, angular] = impulse;
        let (s, c) = self.yaw.sin_cos();
        self.vx += (c * x - s * y) / MASS;
        self.vy += (s * x + c * y) / MASS;
        self.omega += angular / INERTIA;
        self.x += self.vx * DT;
        self.y += self.vy * DT;
        self.yaw += self.omega * DT;
        if self.coordinates().iter().any(|x| !x.is_finite()) {
            return Err(Error::Invalid("nonfinite patch state"));
        }
        Ok(worst)
    }
}
