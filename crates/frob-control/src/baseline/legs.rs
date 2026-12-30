//! Standing and walking on legs (RC2-14, steps 4 and 5).
//!
//! The trunk follows its course at standing height. Feet on the floor stay where they are, so their joints move by what
//! the trunk is to do; feet in the air go to where the capture-point rule puts them. Joint targets come from the legs'
//! own geometry, and the servos are told in advance what force each foot has to carry.
//!
//! Where the floor has steps that the walker was told about ([`Walker::know`]), a foot is lifted over whatever lies
//! between its two places and set down away from the edges, and the trunk rises and leans with the floor under the feet.
use super::force::{Load, share_load};
use super::ground::Ground;
use super::{Input, Leg, Plant, Sensed, Servo, Shift, Target, Timing, cross, dot, turned, wrapped};
use frob_core::mechanism::{Mechanism, Motion};
use frob_core::model::{Point, add, sub};

const UP: Point = [0., 0., 1.];
/// Part of a step in which the foot only goes up before a rise, or only down behind one, and that in which it changes
/// its height.
const UPRIGHT: f64 = 0.2;
const CLIMB: f64 = 0.35;
/// Newton steps towards a foot's place, from the joints of the period before.
const REACH: usize = 12;

/// Gait in the robot's own units (`l` is the height of the mass centre), see [`super::TABLE`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Weights {
    /// Time from one touchdown of a foot to the next, in `sqrt(l / g)`.
    pub cycle: f64,
    /// Part of that time on the floor. More than a half, so that the groups overlap.
    pub on_floor: f64,
    /// Height of a step, in `l`.
    pub lift: f64,
    /// Answer of a step to an error in speed, 1 for the capture point of a pendulum.
    pub capture: f64,
    /// Part of a trunk error that the legs take back in one `sqrt(l / g)`.
    pub trunk: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fault {
    Failed(String),
    NotCovered(String),
}

impl From<String> for Fault {
    fn from(e: String) -> Self {
        Self::Failed(e)
    }
}

/// One leg as a chain of hinges in the resting pose.
#[derive(Debug, Clone, PartialEq)]
struct Chain {
    /// Input, axis and a point of the axis, from the hip down.
    joints: Vec<(usize, Point, Point)>,
    foot: Point,
}

pub(super) fn about(axis: Point, angle: f64, p: Point) -> Point {
    let (s, c) = angle.sin_cos();
    let (along, side) = (dot(axis, p) * (1. - c), cross(axis, p));
    std::array::from_fn(|i| p[i] * c + side[i] * s + axis[i] * along)
}

impl Chain {
    /// The foot for joint angles counted from rest, and how it moves with each. Axes of the resting trunk.
    fn foot(&self, angles: &[f64]) -> (Point, Vec<Point>) {
        let mut at = self.foot;
        let mut axes: Vec<(Point, Point)> = Vec::with_capacity(self.joints.len());
        for (&(_, axis, on), &angle) in self.joints.iter().zip(angles).rev() {
            let turn = |p: Point| add(on, about(axis, angle, sub(p, on)));
            at = turn(at);
            for (a, o) in &mut axes {
                *a = about(axis, angle, *a);
                *o = turn(*o);
            }
            axes.push((axis, on));
        }
        axes.reverse();
        let columns = axes
            .into_iter()
            .map(|(a, o)| cross(a, sub(at, o)))
            .collect();
        (at, columns)
    }

    /// Joint angles that bring the foot as close to `want` as the leg reaches.
    fn reach(&self, want: Point, angles: &mut [f64]) {
        for _ in 0..REACH {
            let (at, j) = self.foot(angles);
            let miss = sub(want, at);
            if dot(miss, miss) < 1e-14 {
                return;
            }
            // `J' (J J' + e)^-1 miss`: the shortest step, and a small one where the leg is stretched out.
            let mut m = [[0.; 3]; 3];
            for c in &j {
                for (r, row) in m.iter_mut().enumerate() {
                    for (k, x) in row.iter_mut().enumerate() {
                        *x += c[r] * c[k];
                    }
                }
            }
            let small = 1e-4 * (m[0][0] + m[1][1] + m[2][2]);
            (0..3).for_each(|i| m[i][i] += small);
            let y = solve(m, miss);
            for (a, c) in angles.iter_mut().zip(&j) {
                *a += dot(*c, y).clamp(-0.3, 0.3);
            }
        }
    }
}

/// Cramer's rule for a symmetric positive matrix.
fn solve(m: [[f64; 3]; 3], b: Point) -> Point {
    let c = [cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1])];
    let det = dot(m[0], c[0]);
    std::array::from_fn(|i| (0..3).map(|k| c[k][i] * b[k]).sum::<f64>() / det)
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Foot {
    /// Stands at this place in the world.
    Down(Point),
    /// Took off from the first place and is to land on the second.
    Up(Point, [f64; 2]),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Walker {
    chains: Vec<Chain>,
    /// Which feet move together: 0 or 1.
    groups: Vec<usize>,
    inputs: Vec<Input>,
    /// Mass centre at rest, from the trunk's origin.
    center: Point,
    origin: Point,
    rest: [f64; 4],
    /// Heading of the trunk's own x axis at rest. Everything above is in the axes of the world at rest.
    front: f64,
    /// Readings of the joints at rest, from which the chains count. One per input.
    home: Vec<f64>,
    mass_kg: f64,
    gravity: f64,
    friction: f64,
    period_s: f64,
    /// `sqrt(l / g)`.
    pub time_s: f64,
    pub length_m: f64,
    pub weights: Weights,
    /// Whether it has stepped since it last stood still, and where in the cycle it is.
    phase: Option<f64>,
    feet: Vec<Foot>,
    angles: Vec<Vec<f64>>,
    /// Trunk origin that the feet on the floor pull towards, and heading. `None` before the first command of a run, which
    /// takes the feet where they stand.
    trunk: Option<([f64; 2], f64)>,
    ground: Ground,
    /// How much higher than at the start the floor under the trunk is, and how steeply it rises ahead.
    under: [f64; 2],
}

/// Feet that move together: along each side of the robot, neighbours alternate, and so do the two sides. `front` is the
/// heading of the robot.
fn groups(legs: &[Leg], center: Point, front: f64) -> Vec<usize> {
    let mut out = vec![0; legs.len()];
    let own = |i: usize| turn_flat(-front, sub(legs[i].at, center));
    for left in [false, true] {
        let mut row: Vec<usize> = (0..legs.len())
            .filter(|&i| (own(i)[1] > 0.) == left)
            .collect();
        row.sort_by(|&a, &b| own(b)[0].total_cmp(&own(a)[0]));
        for (k, i) in row.into_iter().enumerate() {
            out[i] = (k + usize::from(left)) % 2;
        }
    }
    out
}

pub fn synthesize<P: Plant>(
    m: &Mechanism,
    legs: &[Leg],
    inputs: &[Input],
    timing: Timing,
    (gravity, friction): (f64, f64),
    weights: Weights,
    plant: &mut P,
) -> Result<Walker, Fault> {
    plant.place(&Shift::default(), &Shift::default())?;
    let at_rest = plant.sense()?;
    if at_rest.joints.len() != inputs.len() {
        return Err(Fault::Failed(format!(
            "{} joints were read for {} control inputs",
            at_rest.joints.len(),
            inputs.len()
        )));
    }
    let [x, y, _] = turned(at_rest.quat_wxyz, [1., 0., 0.]);
    let front = if x.hypot(y) > 0.1 { y.atan2(x) } else { 0. };
    let mut chains = Vec::new();
    for leg in legs {
        let mut joints = Vec::new();
        for &input in &leg.inputs {
            if !matches!(inputs[input].servo, Servo::Position { .. }) {
                return Err(Fault::NotCovered(
                    "a leg joint does not take a position".into(),
                ));
            }
            match m.links[inputs[input].link].motion {
                Motion::Turn { axis, at } => joints.push((input, axis, at)),
                _ => return Err(Fault::NotCovered("a leg with a joint that slides".into())),
            }
        }
        if joints.len() < 3 {
            return Err(Fault::NotCovered(
                "a leg with fewer than three driven joints cannot place its foot".into(),
            ));
        }
        chains.push(Chain {
            joints,
            foot: leg.at,
        });
    }
    let center = m.center();
    let floor = legs.iter().map(|l| l.at[2]).fold(f64::INFINITY, f64::min);
    let length = center[2] - floor;
    let angles = chains.iter().map(|c| vec![0.; c.joints.len()]).collect();
    let period_s = f64::from(timing.steps(plant.step_s()).0) * plant.step_s();
    Ok(Walker {
        groups: groups(legs, center, front),
        feet: legs.iter().map(|l| Foot::Down(l.at)).collect(),
        chains,
        inputs: inputs.to_vec(),
        center: sub(center, at_rest.position),
        origin: at_rest.position,
        rest: at_rest.quat_wxyz,
        front,
        home: at_rest.joints.iter().map(|joint| joint.at).collect(),
        mass_kg: m.mass_kg(),
        gravity,
        friction,
        period_s,
        time_s: (length / gravity).sqrt(),
        length_m: length,
        weights,
        phase: None,
        angles,
        trunk: None,
        ground: Ground::default(),
        under: [0.; 2],
    })
}

/// Up and down again without a jump in speed: 0 at 0 and 1 from 1 on.
fn smooth(x: f64) -> f64 {
    let x = x.clamp(0., 1.);
    x * x * (3. - 2. * x)
}

fn turn_flat(heading: f64, p: Point) -> Point {
    let (s, c) = heading.sin_cos();
    [c * p[0] - s * p[1], s * p[0] + c * p[1], p[2]]
}

/// `v` over the floor, with its part along a course and that across it each held within `most`.
fn held(course: f64, v: [f64; 2], most: f64) -> [f64; 2] {
    let [x, y, _] = turn_flat(-course, [v[0], v[1], 0.]);
    let [x, y, _] = turn_flat(course, [x.clamp(-most, most), y.clamp(-most, most), 0.]);
    [x, y]
}

impl Walker {
    pub fn reset(&mut self) {
        self.phase = None;
        self.trunk = None;
        self.under = [0.; 2];
        for (a, c) in self.angles.iter_mut().zip(&self.chains) {
            *a = vec![0.; c.joints.len()];
        }
    }

    /// Tells it about the floor. Heights count from the floor on which it stands at the start.
    pub fn know(&mut self, ground: Ground) {
        self.ground = ground;
    }

    #[must_use]
    pub fn ground(&self) -> &Ground {
        &self.ground
    }

    /// Unit vector in the floor along which the trunk looks at rest.
    pub(super) fn forward(&self) -> Point {
        let (y, x) = self.front.sin_cos();
        [x, y, 0.]
    }

    /// Trunk origin over the floor, and heading.
    pub fn place(&self, now: &Sensed) -> ([f64; 2], f64) {
        let q = self.since_rest(now);
        let ahead = turned(q, self.forward());
        ([now.position[0], now.position[1]], ahead[1].atan2(ahead[0]))
    }

    pub fn tilt(&self, now: &Sensed) -> f64 {
        turned(self.since_rest(now), UP)[2].clamp(-1., 1.).acos()
    }

    fn since_rest(&self, now: &Sensed) -> [f64; 4] {
        let [w, x, y, z] = self.rest;
        let (a, b) = (now.quat_wxyz, [w, -x, -y, -z]);
        let (u, v) = ([a[1], a[2], a[3]], [b[1], b[2], b[3]]);
        let c = cross(u, v);
        [
            a[0] * b[0] - dot(u, v),
            a[0] * v[0] + b[0] * u[0] + c[0],
            a[0] * v[1] + b[0] * u[1] + c[1],
            a[0] * v[2] + b[0] * u[2] + c[2],
        ]
    }

    /// The command for the control period that begins now.
    pub fn command(&mut self, now: &Sensed, target: &Target) -> Vec<f64> {
        let w = self.weights;
        let q = self.since_rest(now);
        let (at, heading) = self.place(now);
        let cycle = w.cycle * self.time_s;
        let stance = w.on_floor * cycle;

        // The wanted motion over the floor: that of the course, plus a pull back onto it.
        let ahead = [target.heading.cos(), target.heading.sin()];
        let pull = 0.3 / self.time_s;
        let most = 0.25 * (self.length_m * self.gravity).sqrt();
        let off = std::array::from_fn(|i| pull * (target.at[i] - at[i]));
        let back = held(target.heading, off, most / 3.);
        let mut velocity: [f64; 2] = std::array::from_fn(|i| target.speed * ahead[i] + back[i]);
        let size = velocity[0].hypot(velocity[1]);
        if size > most {
            velocity = velocity.map(|v| v * most / size);
        }
        let turn = (target.turn_rate + pull * wrapped(target.heading - heading))
            .clamp(-0.5 / self.time_s, 0.5 / self.time_s);

        // Stand while nothing moves and nothing is off; otherwise the clock runs.
        let calm = |x: f64, much: f64| x.abs() < much;
        let still = target.speed == 0.
            && target.turn_rate == 0.
            && calm(velocity[0].hypot(velocity[1]), 0.02 * most * 4.)
            && calm(turn, 0.02 / self.time_s)
            && calm(self.tilt(now), 0.05)
            && calm(self.under[1], 0.02)
            && calm(now.velocity[0].hypot(now.velocity[1]), 0.1 * most * 4.);
        self.phase = match self.phase {
            None if still => None,
            None => Some(0.),
            Some(p) => {
                let next = p + self.period_s / cycle;
                if still && next.fract() < p.fract() {
                    None
                } else {
                    Some(next.fract())
                }
            }
        };

        // A run can begin anywhere, so its first command takes the feet where they stand.
        let first = self.trunk.is_none();
        // Where the trunk should be: the feet on the floor pull it there. It never runs far ahead of the real one.
        let (mut to, mut face) = self.trunk.unwrap_or((at, heading));
        let lead = std::array::from_fn(|i| to[i] + velocity[i] * self.period_s - at[i]);
        let lead = held(target.heading, lead, 0.15 * self.length_m);
        to = std::array::from_fn(|i| at[i] + lead[i]);
        face = heading + wrapped(face + turn * self.period_s - heading).clamp(-0.15, 0.15);
        self.trunk = Some((to, face));

        // Which feet are down, and where the others go.
        let mut goal = Vec::with_capacity(self.chains.len());
        // Height of the floor where each foot stands or is to land, and how far ahead of the trunk that is.
        let mut floor = Vec::with_capacity(self.chains.len());
        let stepped = !self.ground.edges.is_empty();
        for (i, chain) in self.chains.iter().enumerate() {
            let place = {
                let angles: Vec<f64> = chain
                    .joints
                    .iter()
                    .map(|&(input, ..)| now.joints[input].at - self.home[input])
                    .collect();
                let local = sub(chain.foot(&angles).0, self.origin);
                add(now.position, turned(q, local))
            };
            let own = self
                .phase
                .map(|p| (p + 0.5 * self.groups[i] as f64).fract());
            let flat = |p: Point| [p[0], p[1]];
            let on = |p: Point| {
                let height = self.ground.height_near(flat(p), p[2] - chain.foot[2]);
                [p[0], p[1], chain.foot[2] + height]
            };
            if first {
                self.feet[i] = Foot::Down(on(place));
            }
            let foot = match (own, self.feet[i]) {
                (None, Foot::Up(..)) => Foot::Down(on(place)),
                (None, down) => down,
                (Some(p), Foot::Down(_)) if p < 1. - w.on_floor => Foot::Up(place, flat(place)),
                (Some(p), Foot::Up(..)) if p >= 1. - w.on_floor => Foot::Down(on(place)),
                (_, same) => same,
            };
            self.feet[i] = foot;
            goal.push(match (foot, own) {
                (Foot::Up(from, planned), Some(p)) => {
                    let share = (p / (1. - w.on_floor)).clamp(0., 1.);
                    let left = (1. - share) * (1. - w.on_floor) * cycle;
                    let next = turn_flat(
                        face - self.front + turn * (left + stance / 2.),
                        sub(chain.foot, self.origin),
                    );
                    let aim: [f64; 2] = std::array::from_fn(|k| {
                        let reach = self.time_s * (stance / 2. / self.time_s).tanh();
                        at[k]
                            + next[k]
                            + now.velocity[k] * left
                            + velocity[k] * stance / 2.
                            + w.capture * reach * (now.velocity[k] - velocity[k])
                    });
                    // Halfway to an edge it no longer changes its mind about the side.
                    let land = match stepped {
                        true if share > 0.5 => planned,
                        true => self.ground.beside_edges(aim),
                        false => aim,
                    };
                    self.feet[i] = Foot::Up(from, land);
                    let start = self.ground.height_near(flat(from), from[2] - chain.foot[2]);
                    let end = self.ground.height(land);
                    let top = self.ground.highest_between(flat(from), land).max(start);
                    let before = if top > start { UPRIGHT } else { 0. };
                    let behind = if top > end { UPRIGHT } else { 0. };
                    let there = smooth((share - before) / (1. - before - behind));
                    let height = if share < 0.5 {
                        start + smooth(share / CLIMB) * (top - start)
                    } else {
                        end + smooth((1. - share) / CLIMB) * (top - end)
                    };
                    floor.push((end, land));
                    [
                        from[0] + there * (land[0] - from[0]),
                        from[1] + there * (land[1] - from[1]),
                        chain.foot[2] + height + 4. * w.lift * self.length_m * share * (1. - share),
                    ]
                }
                (Foot::Up(p, _) | Foot::Down(p), _) => {
                    floor.push((p[2] - chain.foot[2], flat(p)));
                    p
                }
            });
        }
        if stepped {
            // The line through the floor under the feet, followed within half a cycle.
            let n = floor.len() as f64;
            let ahead = [face.cos(), face.sin()];
            let far = |p: [f64; 2]| dot([p[0] - at[0], p[1] - at[1], 0.], [ahead[0], ahead[1], 0.]);
            let (h, d) = (
                floor.iter().map(|f| f.0).sum::<f64>() / n,
                floor.iter().map(|f| far(f.1)).sum::<f64>() / n,
            );
            let (mut with, mut square) = (0., 0.);
            for f in &floor {
                with += (f.0 - h) * (far(f.1) - d);
                square += (far(f.1) - d).powi(2);
            }
            let slope = with / square.max(1e-3 * self.length_m * self.length_m);
            let follow = (self.period_s / (0.5 * cycle)).min(1.);
            for (now, want) in self.under.iter_mut().zip([h - slope * d, slope.atan()]) {
                *now += follow * (want - *now);
            }
        }
        let trunk = [to[0], to[1], self.origin[2] + self.under[0]];
        // From the axes of the wanted trunk to those of the world: nose up by the slope, then round to the heading.
        let (rise, ahead) = self.under[1].sin_cos();
        let front = self.front;
        let posed = |p: Point| {
            let p = turn_flat(-front, p);
            turn_flat(
                face,
                [ahead * p[0] - rise * p[2], p[1], rise * p[0] + ahead * p[2]],
            )
        };
        let unposed = |p: Point| {
            let p = turn_flat(-face, p);
            turn_flat(
                front,
                [ahead * p[0] + rise * p[2], p[1], ahead * p[2] - rise * p[0]],
            )
        };

        // The load that holds the trunk up and level, shared among the feet on the floor.
        let arm = turned(q, self.center);
        let mass_center = add(now.position, arm);
        let up = turned(q, UP);
        let level = cross(up, posed(UP));
        let weight = self.mass_kg * self.gravity;
        let rate = w.trunk / self.time_s;
        let load = Load {
            force: [0., 0., weight],
            moment: std::array::from_fn(|i| {
                if i == 2 {
                    0.
                } else {
                    weight
                        * self.length_m
                        * w.trunk
                        * (level[i] - now.spin[i] / rate.max(1e-9) * 0.5)
                }
            }),
        };
        let down: Vec<usize> = (0..self.feet.len())
            .filter(|&i| matches!(self.feet[i], Foot::Down(_)))
            .collect();
        let places: Vec<Point> = down.iter().map(|&i| sub(goal[i], mass_center)).collect();
        let forces = share_load(&places, load, 0.7 * self.friction, self.length_m);

        // Joint targets in the axes of the wanted trunk.
        let mut out = vec![0.; self.inputs.len()];
        for (i, chain) in self.chains.iter().enumerate() {
            let local = add(self.origin, unposed(sub(goal[i], trunk)));
            chain.reach(local, &mut self.angles[i]);
            let (_, columns) = chain.foot(&self.angles[i]);
            let push = down
                .iter()
                .position(|&d| d == i)
                .map_or([0.; 3], |k| unposed(forces[k]));
            for ((&(input, ..), angle), column) in
                chain.joints.iter().zip(&self.angles[i]).zip(columns)
            {
                let Servo::Position { stiffness, .. } = self.inputs[input].servo else {
                    continue; // refused by `synthesize`
                };
                out[input] = self.home[input] + angle - dot(column, push) / stiffness;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::super::{Class, JointState, TABLE, classify};
    use super::*;
    use frob_design::{Design, Family};

    const G: f64 = 9.806_65;
    const SPEED: f64 = 0.3;

    /// Stands still: the rule only asks where the robot rests, and what its joints read there.
    struct Rest(Point, Vec<JointState>);

    impl Plant for Rest {
        fn place(&mut self, _: &Shift, _: &Shift) -> Result<(), String> {
            Ok(())
        }
        fn hold(&mut self, _: &[f64], _: u32) -> Result<(), String> {
            Err("nothing moves here".into())
        }
        fn sense(&mut self) -> Result<Sensed, String> {
            Ok(Sensed {
                position: self.0,
                quat_wxyz: [1., 0., 0., 0.],
                velocity: [0.; 3],
                spin: [0.; 3],
                joints: self.1.clone(),
            })
        }
        fn step_s(&self) -> f64 {
            0.002
        }
    }

    /// A template with drives that are stiff enough to need no push.
    fn walker(edits: &[(&str, &str)]) -> (Walker, f64) {
        homed(edits, 0.)
    }

    /// The same, where joint `i` reads `(i + 1) * home` at rest.
    fn homed(edits: &[(&str, &str)], home: f64) -> (Walker, f64) {
        let design = Design::new(Family::Legged)
            .unwrap()
            .edited(edits)
            .unwrap()
            .0;
        let m = design.compile(false).unwrap().mechanism();
        let inputs: Vec<Input> = (0..m.links.len())
            .filter(|&i| matches!(m.links[i].motion, Motion::Turn { .. }))
            .map(|link| Input {
                link,
                servo: Servo::Position {
                    stiffness: 1e12,
                    damping: 0.,
                },
            })
            .collect();
        let Ok(Class::Legged(legs)) = classify(&m, &inputs) else {
            panic!("a template with legs is legged")
        };
        let timing = Timing {
            period_s: 0.01,
            delay_s: 0.,
        };
        let reads = |i| JointState {
            at: (i + 1) as f64 * home,
            rate: 0.,
        };
        let mut plant = Rest(m.links[0].center, (0..inputs.len()).map(reads).collect());
        let made = synthesize(&m, &legs, &inputs, timing, (G, 0.8), TABLE.legs, &mut plant);
        (made.unwrap(), design.number("foot_radius").unwrap())
    }

    /// Lets the trunk move exactly as it should and the joints follow at once. `see` gets every foot's place.
    fn walk(w: &mut Walker, seconds: f64, mut see: impl FnMut(&Walker, f64, &[Point])) {
        let mut joints = vec![JointState::default(); w.inputs.len()];
        for k in 0..(seconds / w.period_s) as u32 {
            let t = f64::from(k) * w.period_s;
            let (half, x) = (w.under[1] / 2., w.origin[0] + SPEED * t);
            let now = Sensed {
                position: [x, w.origin[1], w.origin[2] + w.under[0]],
                quat_wxyz: [half.cos(), 0., -half.sin(), 0.],
                velocity: [SPEED, 0., 0.],
                spin: [0.; 3],
                joints: joints.clone(),
            };
            let target = Target {
                at: [x, w.origin[1]],
                speed: SPEED,
                ..Target::default()
            };
            let feet: Vec<Point> = w
                .chains
                .iter()
                .map(|c| {
                    let angles: Vec<f64> = c.joints.iter().map(|j| joints[j.0].at).collect();
                    let local = sub(c.foot(&angles).0, w.origin);
                    add(now.position, turned(now.quat_wxyz, local))
                })
                .collect();
            see(w, t, &feet);
            for (joint, at) in joints.iter_mut().zip(w.command(&now, &target)) {
                joint.at = at;
            }
        }
    }

    fn up(w: &Walker) -> Vec<bool> {
        w.feet.iter().map(|f| matches!(f, Foot::Up(..))).collect()
    }

    #[test]
    fn a_foot_steps_once_in_a_time_that_follows_from_the_height_of_the_mass() {
        for (legs, edits) in [
            (4, vec![]),
            (6, vec![("legs", "6")]),
            (8, vec![("legs", "8")]),
            (
                4,
                vec![
                    ("thigh", "300mm"),
                    ("shank", "300mm"),
                    ("standing_height", "520mm"),
                    ("hip_spacing", "700mm"),
                ],
            ),
        ] {
            let (mut w, _) = walker(&edits);
            assert_eq!(w.chains.len(), legs);
            let cycle = 2.6 * (w.length_m / G).sqrt();
            let cycles = 6.;
            let mut before = vec![false; legs];
            let mut lifts = vec![0; legs];
            walk(&mut w, cycles * cycle, |w, t, _| {
                let now = up(w);
                for i in 0..legs {
                    lifts[i] += u32::from(now[i] && !before[i]);
                }
                let group = |g: usize| (0..legs).any(|i| w.groups[i] == g && now[i]);
                assert!(!(group(0) && group(1)), "both groups are in the air at {t}");
                before = now;
            });
            assert!(
                lifts.iter().all(|&n| (5..=7).contains(&n)),
                "{legs} legs: {lifts:?} steps in {cycles} cycles of {cycle} s"
            );
        }
    }

    /// What the walker sees 0.2 s into a walk in which it goes ahead and lags a little.
    fn on_the_way(w: &Walker) -> (Sensed, Target) {
        let mut joints: Vec<JointState> = w
            .home
            .iter()
            .map(|&at| JointState { at, rate: 0. })
            .collect();
        joints[1].at += 0.03;
        joints[4].at -= 0.02;
        let now = Sensed {
            position: add(w.origin, [0.01, -0.005, 0.]),
            quat_wxyz: [1., 0., 0., 0.],
            velocity: [0.2, 0.01, 0.],
            spin: [0., 0., 0.05],
            joints,
        };
        let target = Target {
            at: [w.origin[0] + 0.02, w.origin[1]],
            speed: SPEED,
            ..Target::default()
        };
        (now, target)
    }

    fn worst(a: &[f64], b: &[f64]) -> f64 {
        assert_eq!(a.len(), b.len());
        a.iter()
            .zip(b)
            .fold(0., |most, (a, b)| f64::max(most, (a - b).abs()))
    }

    #[test]
    fn a_robot_whose_joints_do_not_read_zero_at_rest_is_told_the_same_way() {
        let (mut plain, _) = walker(&[]);
        let (mut bent, _) = homed(&[], 0.3);
        assert!(bent.home[2] > 0.8);
        for _ in 0..30 {
            let (now, target) = on_the_way(&plain);
            let one = plain.command(&now, &target);
            let (now, target) = on_the_way(&bent);
            let two: Vec<f64> = bent
                .command(&now, &target)
                .iter()
                .zip(&bent.home)
                .map(|(x, home)| x - home)
                .collect();
            let d = worst(&one, &two);
            assert!(
                d < 1e-9,
                "RC2-14 a leg is told angles that do not count from its home pose\n{one:?}\n{two:?}"
            );
        }
    }

    /// The commands are those of the joints, so it must not matter to them where the robot stands and looks.
    #[test]
    fn a_robot_that_starts_elsewhere_is_told_the_same() {
        let (w, _) = walker(&[]);
        for (angle, by) in [(0., [3., -2., 0.]), (2.5, [0.; 3]), (-1.2, [0.7, 4., 0.])] {
            let there = |p: Point| add(add(turn_flat(angle, sub(p, w.origin)), w.origin), by);
            let (mut here, mut away) = (w.clone(), w.clone());
            here.reset();
            away.reset();
            for k in 0..30 {
                let (now, target) = on_the_way(&w);
                let one = here.command(&now, &target);
                let (y, x) = (angle / 2.).sin_cos();
                let at = there([target.at[0], target.at[1], w.origin[2]]);
                let two = away.command(
                    &Sensed {
                        position: there(now.position),
                        quat_wxyz: [x, 0., 0., y],
                        velocity: turn_flat(angle, now.velocity),
                        spin: turn_flat(angle, now.spin),
                        joints: now.joints.clone(),
                    },
                    &Target {
                        at: [at[0], at[1]],
                        heading: angle,
                        ..target
                    },
                );
                let d = worst(&one, &two);
                assert!(
                    d < 1e-9,
                    "RC2-14 a robot that starts elsewhere puts its feet where it stood in its file\n{angle} {by:?}, period {k}: {d}"
                );
            }
        }
    }

    #[test]
    fn feet_clear_known_stairs_and_stand_off_their_edges() {
        for (legs, rise) in [("4", 0.02), ("4", 0.06), ("6", 0.05)] {
            let (mut w, radius) = walker(&[("legs", legs)]);
            let (first, going) = (0.8, 0.28);
            let ground = Ground {
                from: [0.; 2],
                along: [1., 0.],
                edges: (0..5)
                    .map(|k| (first + f64::from(k) * going, f64::from(k + 1) * rise))
                    .collect(),
                margin_m: radius,
            };
            w.know(ground.clone());
            let floor = w.chains[0].foot[2];
            let (mut lowest, mut miss, mut nearest) = (f64::INFINITY, 0_f64, f64::INFINITY);
            walk(&mut w, 10., |w, _, feet| {
                for (at, foot) in feet.iter().zip(&w.feet) {
                    // The round foot above the floor, across its width.
                    for k in -10..=10 {
                        let u = f64::from(k) / 10. * radius;
                        let sole = at[2] - floor + radius - (radius * radius - u * u).sqrt();
                        lowest = lowest.min(sole - ground.height([at[0] + u, at[1]]));
                    }
                    if let Foot::Down(p) = foot {
                        let d = sub(*p, *at);
                        miss = miss.max(dot(d, d).sqrt());
                        for (edge, _) in &ground.edges {
                            nearest = nearest.min((p[0] - edge).abs());
                        }
                    }
                }
            });
            assert!(
                lowest > -1e-3,
                "{legs} legs, {rise}: a foot is {lowest} m in the stairs"
            );
            assert!(
                miss < 1e-3,
                "{legs} legs, {rise}: a foot misses its place by {miss} m"
            );
            // A foot comes down when its phase does, up to one control period before the end of its way. Of a way of 0.28 m
            // the last 20 ms are 2 mm.
            assert!(
                nearest > 0.9 * radius,
                "{legs} legs, {rise}: {nearest} m from an edge"
            );
            assert!((w.under[0] - 5. * rise).abs() < 1e-3 && w.under[1].abs() < 1e-3);
        }
    }

    #[test]
    fn a_level_floor_that_is_told_changes_nothing() {
        let run = |told: bool| {
            let (mut w, _) = walker(&[]);
            if told {
                w.know(Ground {
                    edges: vec![(1e6, 0.2)],
                    along: [1., 0.],
                    ..Ground::default()
                });
            }
            let mut places = Vec::new();
            walk(&mut w, 2., |_, _, feet| places.extend_from_slice(feet));
            places
        };
        let worst = run(false)
            .iter()
            .zip(run(true))
            .map(|(a, b)| dot(sub(*a, b), sub(*a, b)).sqrt())
            .fold(0., f64::max);
        // Only the last half of a step differs: over known stairs its goal stays.
        assert!(worst < 5e-3, "{worst} m");
    }
}
