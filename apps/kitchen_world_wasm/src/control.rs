//! Whole-body control of the kitchen's legged robots on the FrankenSim world: balance, walking, trotting, reaching.
//!
//! A robot's base moves only because its feet push on the floor. Every control period each [`Controller`] reads its
//! robot's state from the [`World`], takes FrankenSim's rigid-body dynamics of that robot (composite-rigid-body mass
//! matrix `crba_into` and Newton–Euler bias `inverse_dynamics_into`, both `fs-mbd`, which the world evaluates for its
//! whole forest each state and hands each robot its part of), and solves one quadratic
//! program with FrankenSim's dense dual active-set solver (`fs_solver::qp::solve_qp`, a port of MuJoCo's `mju_QP`):
//!
//! - unknowns: joint accelerations `q̈` and one force per planned contact point;
//! - equalities: the six floating-base rows of `M q̈ + h = Sᵀτ + Σ Jcᵀ f` (the base is unactuated);
//! - inequalities: each actuated joint's torque `τ = M q̈ + h − Jcᵀ f` within its URDF effort, unilateral normal forces
//!   and a four-sided friction pyramid at every contact point;
//! - cost: weighted acceleration tasks (centre of mass, base orientation, stance contacts held still, swing feet on
//!   their trajectories, hands on their targets, posture) plus a small regularisation.
//!
//! The solution's joint torques go to the world as feedforward generalised forces, with a low-gain PD servo toward
//! the configuration that acceleration predicts one period ahead (inside the world's implicit integrator).
//!
//! Locomotion. Humanoids walk with a divergent-component-of-motion (DCM, capture point) controller: footsteps
//! planned from the base twist command, a DCM reference from the backward recursion over the next steps
//! (Englsberger et al.), a virtual repellent point from DCM feedback clamped to the support polygon, and the
//! linear-inverted-pendulum CoM acceleration it implies. Footsteps are adjusted while the foot swings by the predicted
//! end-of-step DCM error, which is also how a pushed robot catches itself. The quadruped trots (diagonal pairs) with
//! Raibert foot placement and velocity tracking of its centre of mass.

use std::fmt::Write as _;
use std::sync::Arc;

use fs_alloc::{ArenaConfig, ArenaPool};
use fs_exec::{Budget, CancelGate, Cx, ExecMode, StreamKey};
use fs_ga::lie::Se3;
use fs_ga::{Vec3, Wrench};
use fs_mbd::articulated::tree_sparse::{TreeBoundary, TreeSparseMatrix, TreeSparsityPattern, crba_into};
use fs_mbd::articulated::{
    ArticulatedModel, ArticulatedWorkspace, BaseState, InverseDynamics, JointKind, Kinematics, PreparedLinkPointMotion,
    forward_kinematics_into, inverse_dynamics_into,
};
use fs_control::history::{HistoryBuffer, HistoryChannelSpec, HistoryInterp};
use fs_solver::qp::{QpProblem, QpStart, QpStatus, QpWorkspace, solve_qp};

use crate::world::{FootFloor, World, WorldError};

#[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
pub mod stance_kernel;

type R<T> = Result<T, WorldError>;
fn err<E: std::fmt::Debug>(what: &str) -> impl FnOnce(E) -> WorldError + '_ {
    move |e| WorldError(format!("{what}: {e:?}"))
}

/// Control period [s].
pub const CONTROL_DT: f64 = 0.004;
/// Friction the controller plans with, on each world axis: its friction pyramid at a contact point is the box
/// |f_x|, |f_y| ≤ MU_PLAN·f_z. The box's corners (MU_PLAN·√2 = 0.778) stay inside the cone of the kitchen's dry floor
/// (μ 0.78), which bounds the world's sliding friction in every direction (`world.rs`). It was 0.6, whose corners (0.85)
/// asked a floor of 0.78 for more than it can give a sliding foot.
const MU_PLAN: f64 = 0.55;
/// The friction a humanoid walking forward or back may plan to twist a foot with: each foot's yaw moment about its
/// centre of pressure is kept within `TWIST_MU · Σ r·f_z` over its touching points (r their distances from that
/// centre). The friction box above bounds each point alone, not how the points' forces turn the sole together, and the
/// QP took the swing leg's reaction on the body's yaw from the stance foot. Walking the friction sweep's crossings on
/// the dry floor (`tests/foot_shear.rs`), a G1 foot carrying over 60 % of the weight was planned a twist of 0.16 of
/// Σ r·f_z on average (0.36 at the 95th percentile; the floor's was over 0.28 in 23 % of those substeps), 0.13 of it
/// for the swing leg's tasks; Optimus's, 0.09 (0.20; never over 0.28). A floor of 0.78 gives that. On 0.28 the G1's
/// loaded sole spun at up to 4 rad/s while it used 0.1-0.2 of the friction for shear, and it fell in 12 of 12
/// crossings. Held to 0.1 it crossed all 12. So did 0.05 and 0.15, but at 0.05 the crossings took a fifth longer, and
/// at 0.15 the loaded feet slid in half of their substeps on the wet floor, against a fifth at 0.1. Turning in place,
/// docking and working with the hands keep the feet's whole friction, and so does a humanoid whose caller turns the box
/// off ([`Controller::set_twist_box`]).
const TWIST_MU: f64 = 0.1;
/// How far [rad] a humanoid's free arm (no joint of it at a commanded posture, no hand target) may swing from its
/// posture while the humanoid holds another joint at a commanded posture (the other arm at work, the waist): its posture
/// task is light, and the QP spends it on a step's balance. Docking a step with its left arm out over the sink, Optimus
/// swung its free right arm 0.46 rad forward and 0.37 rad across in 0.23 s, and its upper arm, a link the world does not
/// collide with the torso it hangs from, entered its chest. A free arm joint swings no further than this, or than it was
/// when its arm was freed (an edge that closes in as it comes home): headed past its edge (where it will be
/// [`FREE_ARM_LOOKAHEAD`] on) it is slowed to stop there, and beyond it, it is brought back. (As a bound on its
/// acceleration, the QP had no solution while Optimus raised its other arm; damped stiffly, 80/s, the arm's stop threw
/// Optimus over. Either way it fell.)
const FREE_ARM_SWING: f64 = 0.25;
/// How far ahead [s] a free arm joint's swing is judged.
const FREE_ARM_LOOKAHEAD: f64 = 0.1;
/// Joints weaker than this [N·m] (fingers, toes) are held by their servos, outside the QP.
const QP_MIN_EFFORT: f64 = 3.0;
/// How quickly a planted sole is turned flat and brought down onto the edge it stands on [1/s²]. At 30, the left sole of
/// Optimus, rolled onto its heel as it stopped from a walk with the produce tray, came only half way down in 0.35 s, and
/// its right foot still turned on one corner; at 100 that heel rose no more than 4 mm and was flat again within 0.1 s.
const SOLE_LEVEL: f64 = 100.0;

// ---- small 3-D helpers (row-major 3×3) ----
type M3 = [f64; 9];
fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn scale(a: [f64; 3], s: f64) -> [f64; 3] {
    [a[0] * s, a[1] * s, a[2] * s]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn mv(m: &M3, v: [f64; 3]) -> [f64; 3] {
    [m[0] * v[0] + m[1] * v[1] + m[2] * v[2], m[3] * v[0] + m[4] * v[1] + m[5] * v[2], m[6] * v[0] + m[7] * v[1] + m[8] * v[2]]
}
fn mm(a: &M3, b: &M3) -> M3 {
    let mut o = [0.0; 9];
    for r in 0..3 {
        for c in 0..3 {
            o[3 * r + c] = a[3 * r] * b[c] + a[3 * r + 1] * b[3 + c] + a[3 * r + 2] * b[6 + c];
        }
    }
    o
}
fn tr(a: &M3) -> M3 {
    [a[0], a[3], a[6], a[1], a[4], a[7], a[2], a[5], a[8]]
}
fn rz(yaw: f64) -> M3 {
    let (s, c) = yaw.sin_cos();
    [c, -s, 0.0, s, c, 0.0, 0.0, 0.0, 1.0]
}
fn yaw_of(m: &M3) -> f64 {
    m[3].atan2(m[0])
}
/// Rotation vector of `m` (world axes when `m = R_des · Rᵀ`).
fn rotvec(m: &M3) -> [f64; 3] {
    let c = ((m[0] + m[4] + m[8] - 1.0) * 0.5).clamp(-1.0, 1.0);
    let angle = c.acos();
    let w = [m[7] - m[5], m[2] - m[6], m[3] - m[1]];
    if angle < 1e-9 {
        return scale(w, 0.5);
    }
    scale(w, angle / (2.0 * angle.sin()))
}
fn wrap(a: f64) -> f64 {
    let mut a = a % std::f64::consts::TAU;
    if a > std::f64::consts::PI {
        a -= std::f64::consts::TAU;
    } else if a < -std::f64::consts::PI {
        a += std::f64::consts::TAU;
    }
    a
}
fn rot_of(p: &Se3) -> M3 {
    p.rotation().matrix().m
}
fn pos_of(p: &Se3) -> [f64; 3] {
    let t = p.translation();
    [t.x, t.y, t.z]
}
/// Minimum-jerk blend 10s³ − 15s⁴ + 6s⁵ and its first two derivatives in s.
fn minjerk(s: f64) -> (f64, f64, f64) {
    let s = s.clamp(0.0, 1.0);
    (s * s * s * (10.0 - 15.0 * s + 6.0 * s * s), 30.0 * s * s * (1.0 - s) * (1.0 - s), 60.0 * s * (1.0 - s) * (1.0 - 2.0 * s))
}

/// The DCM reference of a footstep plan with continuous double support (Englsberger, Ott and Albu-Schäffer, 2015):
/// the VRP stays on foothold `r[i]` through its single support (`t_ss`), then moves in a straight line to `r[i + 1]`
/// through the double support that follows (`t_ds`), ending at rest on the last. Solved backward from that rest: for a
/// VRP moving linearly from `a` to `b` over `T`, `ξ(0) = a + s + (ξ(T) − b − s)·e^{−ωT}` with `s = (b − a)/(ωT)`, and
/// over single support on `a`, `ξ(0) = a + (ξ(t_ss) − a)·e^{−ω t_ss}`. Returns the DCM at the end of the first
/// foothold's single support and at the end of its double support.
fn dcm_plan(r: &[[f64; 2]], t_ss: f64, t_ds: f64, omega: f64) -> ([f64; 2], [f64; 2]) {
    let n = r.len();
    let (es, ed) = ((-omega * t_ss).exp(), (-omega * t_ds).exp());
    let mut start_next = r[n - 1];
    let (mut ss_end0, mut ds_end0) = (r[0], r[n - 1]);
    for i in (0..n.saturating_sub(1)).rev() {
        let (a, b) = (r[i], r[i + 1]);
        let sl = [(b[0] - a[0]) / (omega * t_ds), (b[1] - a[1]) / (omega * t_ds)];
        let ds_start: [f64; 2] = core::array::from_fn(|k| a[k] + sl[k] + (start_next[k] - b[k] - sl[k]) * ed);
        if i == 0 {
            ss_end0 = ds_start;
            ds_end0 = start_next;
        }
        start_next = core::array::from_fn(|k| a[k] + es * (ds_start[k] - a[k]));
    }
    (ss_end0, ds_end0)
}

/// Below this speed [m/s] a trot told to stop stands at its next touchdown, its four feet under it. Trotting on the spot
/// the arm-dog sways at 0.06 to 0.13 m/s: held to 0.05, it was still trotting 8 s after 26 of 32 walks; at 0.12 it stood
/// within 1.7 s of every one (`the_arm_dog_stands_soon_after_a_walk`). Under the 0.15 m/s that sets it trotting again.
const TROT_STOP_M_S: f64 = 0.12;

/// Swing-height bump `16 s²(1−s)²` (1 at mid-swing, zero height and velocity at lift-off and touchdown) and its first
/// two derivatives in s. From s = 1 on it is over, its second derivative too: held at its end value of 32, it pushed a
/// foot that had not met the floor by then back up as it was told to reach down, and every trot step of the arm-dog ran
/// out of time with two feet 6 cm in the air, to stand on them there and slam them down at up to seven times its weight.
fn bump(s: f64) -> (f64, f64, f64) {
    if s >= 1.0 {
        return (0.0, 0.0, 0.0);
    }
    let s = s.max(0.0);
    let u = s * (1.0 - s);
    (16.0 * u * u, 32.0 * u * (1.0 - 2.0 * s), 32.0 * ((1.0 - 2.0 * s) * (1.0 - 2.0 * s) - 2.0 * u))
}

/// The convex hull of points (xy), counter-clockwise (Andrew's monotone chain).
fn hull2(mut pts: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    let mut hull = Vec::new();
    hull2_into(&mut pts, &mut hull);
    hull
}

/// [`hull2`] into `hull` (emptied first), `pts` sorted and deduplicated in place: the lower chain, then the upper chain
/// built on after it (each without its last point, the other's first), as the two were built apart and joined.
fn hull2_into(pts: &mut Vec<[f64; 2]>, hull: &mut Vec<[f64; 2]>) {
    pts.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    pts.dedup_by(|a, b| (a[0] - b[0]).abs() < 1e-9 && (a[1] - b[1]).abs() < 1e-9);
    hull.clear();
    if pts.len() < 3 {
        hull.extend_from_slice(pts);
        return;
    }
    let cross = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    for &p in pts.iter() {
        while hull.len() >= 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
    let upper = hull.len();
    for &p in pts.iter().rev() {
        while hull.len() >= upper + 2 && cross(hull[hull.len() - 2], hull[hull.len() - 1], p) <= 0.0 {
            hull.pop();
        }
        hull.push(p);
    }
    hull.pop();
}

/// How far inside the edges of one sole (fore and aft, across) a docking step with an arm on keeps the centre of mass at
/// rest [m]. 4 cm fore and aft still let Optimus fall with its arm straight out; 5 to 8 cm did not.
const DOCK_INSET: [f64; 2] = [0.06, 0.03];

/// The held body's place this period: from where it is held now toward `target` at 0.15 m/s (0.1 m/s in height; a NaN
/// height is not held). Snapped there at once, a body 13 cm off its rest place after the arm-dog's last crawl step was
/// pulled at some 48 m/s², and all four feet slid 5 cm.
fn slew_hold(held: &mut Option<[f64; 3]>, target: [f64; 3], base: [f64; 3], dt: f64) -> [f64; 3] {
    let p = held.get_or_insert([base[0], base[1], base[2]]);
    let (dx, dy) = (target[0] - p[0], target[1] - p[1]);
    let d = dx.hypot(dy);
    let k = if d > 1e-12 { (0.15 * dt / d).min(1.0) } else { 1.0 };
    p[0] += k * dx;
    p[1] += k * dy;
    p[2] = if target[2].is_finite() {
        let z = if p[2].is_finite() { p[2] } else { base[2] };
        z + (target[2] - z).clamp(-0.1 * dt, 0.1 * dt)
    } else {
        f64::NAN
    };
    *p
}

/// `p` clamped into the polygon shrunk by `margin` toward its centroid; and how far outside the unshrunk polygon it
/// was (0 inside).
fn clamp_to_polygon(p: [f64; 2], poly: &[[f64; 2]], margin: f64) -> ([f64; 2], f64) {
    // A support with no area (a sole touching along a line, or at a point): the nearest point of that segment, shrunk
    // by the margin at both ends. (Pinning it to the segment's first vertex held a line-footed robot's VRP at its heel.)
    if poly.len() == 2 {
        let (a, b) = (poly[0], poly[1]);
        let e = [b[0] - a[0], b[1] - a[1]];
        let len = (e[0] * e[0] + e[1] * e[1]).sqrt().max(1e-12);
        let s = (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / len).clamp(margin.min(0.5 * len), (len - margin).max(0.5 * len));
        let q = [a[0] + e[0] * s / len, a[1] + e[1] * s / len];
        return (q, ((p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2)).sqrt());
    }
    if poly.len() < 2 {
        return (poly.first().copied().unwrap_or(p), 0.0);
    }
    let n = poly.len() as f64;
    let c = [poly.iter().map(|q| q[0]).sum::<f64>() / n, poly.iter().map(|q| q[1]).sum::<f64>() / n];
    // Vertex `i` of the polygon shrunk toward its centroid (worked out where it is read rather than collected: this runs
    // every control period).
    let shrink = |i: usize| -> [f64; 2] {
        let q = poly[i];
        let d = [q[0] - c[0], q[1] - c[1]];
        let l = (d[0] * d[0] + d[1] * d[1]).sqrt().max(1e-9);
        let k = ((l - margin) / l).max(0.05);
        [c[0] + d[0] * k, c[1] + d[1] * k]
    };
    // How far `p` is past the edges of the polygon whose `n` vertices are `vertex(i)`.
    fn outside(n: usize, vertex: impl Fn(usize) -> [f64; 2], p: [f64; 2]) -> f64 {
        let mut worst: f64 = f64::NEG_INFINITY;
        for i in 0..n {
            let a = vertex(i);
            let b = vertex((i + 1) % n);
            let e = [b[0] - a[0], b[1] - a[1]];
            let l = (e[0] * e[0] + e[1] * e[1]).sqrt().max(1e-12);
            // Outward normal of a counter-clockwise edge.
            let nrm = [e[1] / l, -e[0] / l];
            worst = worst.max((p[0] - a[0]) * nrm[0] + (p[1] - a[1]) * nrm[1]);
        }
        worst
    }
    let out = outside(poly.len(), |i| poly[i], p).max(0.0);
    if outside(poly.len(), shrink, p) <= 0.0 {
        return (p, out);
    }
    // Nearest point on the shrunk boundary.
    let mut best = (f64::INFINITY, p);
    for i in 0..poly.len() {
        let a = shrink(i);
        let b = shrink((i + 1) % poly.len());
        let e = [b[0] - a[0], b[1] - a[1]];
        let ll = (e[0] * e[0] + e[1] * e[1]).max(1e-18);
        let t = (((p[0] - a[0]) * e[0] + (p[1] - a[1]) * e[1]) / ll).clamp(0.0, 1.0);
        let q = [a[0] + t * e[0], a[1] + t * e[1]];
        let d = (p[0] - q[0]).powi(2) + (p[1] - q[1]).powi(2);
        if d < best.0 {
            best = (d, q);
        }
    }
    (best.1, out)
}

/// Which family of controller a robot gets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Biped,
    Quadruped,
}

/// One foot: its link and contact points (link frame), the sole centre, and its pose when the controller was made.
#[derive(Clone, Debug)]
pub struct Foot {
    pub link: usize,
    pub points: Vec<[f64; 3]>,
    pub center: [f64; 3],
    /// Spherical foot collider `(centre in link frame, radius)` when the foot rolls on a sphere.
    sphere: Option<([f64; 3], f64)>,
    /// Half the sole's width across the heading and half its length along it [m] (0 for a point or line foot).
    pub half_width: f64,
    pub half_length: f64,
    rot0: M3,
    yaw0: f64,
}

/// A hand target: position and rotation, in the world or in the robot's heading frame (base position, base yaw).
#[derive(Clone, Copy, Debug)]
pub struct HandTarget {
    pub p: [f64; 3],
    pub r: M3,
    pub base_frame: bool,
}

#[derive(Clone, Debug)]
struct BStep {
    swing: usize,
    t: f64,
    lift: [f64; 4],
    nominal: [f64; 3],
    target: [f64; 3],
    touched: bool,
    landed_at: f64,
    /// Single-support duration of this step (a catch step after a push is quicker).
    t_ss: f64,
    /// Weight shift before lifting (from `t = -prep` to 0), starting from the DCM at `mid`.
    prep: f64,
    mid: [f64; 2],
    /// Time spent holding the weight shift for the DCM to cross inside the stance foot.
    hold: f64,
    /// A catch step after a push (foothold from the predicted DCM, VRP held at the stance sole's edge), and the step
    /// after one, which uncrosses the feet; their swings move across and along the heading in turn, not together.
    catch_step: bool,
    uncross: bool,
    /// A step onto a place to stand: its foothold is the place's, moved by the DCM step adjustment only past a 2 cm
    /// deadband, and it touches down only on its foothold or at the end of its swing.
    dock: bool,
    /// A docking step with an arm on: where the robot's centre of mass stands from the middle of its feet, beyond its
    /// rest offset (what its arms and their load carry it by). The step's DCM plan is then drawn as the standing balance
    /// before and after it holds the DCM: about the feet moved by this, and ending at rest between the two of them, for a
    /// stand follows. `None` (every other step): about the feet, with two more steps to come.
    stand_off: Option<[f64; 2]>,
}

#[derive(Clone, Debug)]
struct Biped {
    stance: [bool; 2],
    w0: f64,
    t_ss: f64,
    t_ds: f64,
    swing_h: f64,
    step_max: f64,
    step: Option<BStep>,
    landed: [[f64; 3]; 2],
    /// Forward walking speed, low-pass filtered over 0.8 s, and the integral of its excess over the command [m], for
    /// step-length feedback.
    v_walk: f64,
    v_over: f64,
    /// How far a foot can swing across towards the other side of the body, from where it stands [m]: the leg's
    /// length times the sine of its hip-roll range in that direction (adduction; at most 0.6 rad), with 15 % kept back.
    cross_reach: f64,
    /// Steps taken onto the present place to stand, and that place (a new place starts the count again).
    dock_steps: usize,
    dock_for: Option<[f64; 3]>,
    /// A foot was off its place to stand last period (a docking step is due, so the robot keeps walking height).
    dock_wanted: bool,
    /// While a docking step is due and an arm carries the centre of mass out past `DOCK_INSET`: how far the body leans
    /// back for it [m, world].
    dock_shift: [f64; 2],
    /// The last place whose footholds both feet stood on, within the docking tolerance (6 mm, 0.03 rad), if they have
    /// not left it since: only then does an arm's work widen what counts as on a foothold (see `tol_d`).
    dock_reached: Option<[f64; 3]>,
}

#[derive(Clone, Debug)]
struct QStep {
    pair: usize,
    t: f64,
    lift: [[f64; 3]; 4],
    target: [[f64; 2]; 4],
    /// Whether each foot's target has been set this swing (it is then only moved, rate-limited).
    aimed: [bool; 4],
    /// Before the first pair lifts, where the centre of mass is first brought to rest (where it stands in its own
    /// stance, about the crossing of its feet's diagonals), when it set off from elsewhere or still moving.
    settle: Option<[f64; 2]>,
}

/// Where the diagonals of four feet (fore left, fore right, hind left, hind right) cross: over it the centre of mass is
/// balanced on either pair a trot stands on. The middle of the feet when they are near parallel.
fn diagonals_cross(f: &[[f64; 3]]) -> [f64; 2] {
    let mid = [0, 1].map(|k| f.iter().map(|p| p[k]).sum::<f64>() / f.len().max(1) as f64);
    if f.len() != 4 {
        return mid;
    }
    // f0 + a (f3 - f0) = f1 + b (f2 - f1)
    let d0 = [f[3][0] - f[0][0], f[3][1] - f[0][1]];
    let d1 = [f[2][0] - f[1][0], f[2][1] - f[1][1]];
    let den = d0[0] * d1[1] - d0[1] * d1[0];
    if den.abs() < 1e-4 {
        return mid;
    }
    let r = [f[1][0] - f[0][0], f[1][1] - f[0][1]];
    let a = ((r[0] * d1[1] - r[1] * d1[0]) / den).clamp(0.2, 0.8);
    [f[0][0] + a * d0[0], f[0][1] + a * d0[1]]
}

/// A crawl onto a place to stand: one leg at a time, the centre of mass first shifted over the other three feet, so
/// the body is statically balanced throughout (the trot, balanced only by where its next pair lands, cannot place
/// feet to a few centimetres).
#[derive(Clone, Debug)]
struct Crawl {
    /// Index into the creep order of the leg moving now.
    leg: usize,
    /// Shifting the centre of mass (true), then swinging the foot.
    shifting: bool,
    t: f64,
    lift: [f64; 3],
    /// Where the swinging foot is going (its foothold, as last given).
    target: [f64; 2],
}

/// A crawl swing from `lift` to `target` at `t` into its 0.4 s: across the floor the foot gets there in the first 60 %
/// (it may touch down from then on, and swung over the whole of it, it landed some 15 mm short of its foothold), and
/// past the end without contact it keeps reaching down for the floor.
fn crawl_swing(lift: [f64; 3], target: [f64; 2], t: f64, ground: f64, hz: f64) -> ([f64; 3], [f64; 3], [f64; 3]) {
    let tsw = CRAWL_SWING_S;
    let s_ = (t / tsw).min(1.0);
    let (b, bd, bdd) = minjerk(s_);
    let (bx, bdx, bddx) = {
        let (x, xd, xdd) = minjerk((s_ / 0.6).min(1.0));
        if s_ < 0.6 { (x, xd / 0.6, xdd / 0.36) } else { (1.0, 0.0, 0.0) }
    };
    let dz = ground - lift[2];
    let late = ((t - tsw) / 0.05).clamp(0.0, 1.0);
    let p = [
        lift[0] + (target[0] - lift[0]) * bx,
        lift[1] + (target[1] - lift[1]) * bx,
        lift[2] + dz * b + hz * bump(s_).0 - 0.02 * late,
    ];
    let pd = [
        (target[0] - lift[0]) * bdx / tsw,
        (target[1] - lift[1]) * bdx / tsw,
        dz * bd / tsw + hz * bump(s_).1 / tsw - if late > 0.0 && late < 1.0 { 0.4 } else { 0.0 },
    ];
    let pdd = [
        (target[0] - lift[0]) * bddx / (tsw * tsw),
        (target[1] - lift[1]) * bddx / (tsw * tsw),
        dz * bdd / (tsw * tsw) + hz * bump(s_).2 / (tsw * tsw),
    ];
    (p, pd, pdd)
}

const CRAWL_SWING_S: f64 = 0.4;

/// How fast the arm-dog's commanded arm joints may move while it walks [rad/s] (standing, the joint's own posture rate).
const QUAD_WALKING_ARM_RATE: f64 = 0.5;

/// How long the arm-dog's feet are still before its height is taken to hold under a working arm, and before it counts
/// as settled [s]: its body dips under each crawl step and is still rising when the last one ends.
const QUAD_HEIGHT_SETTLE_S: f64 = 0.5;

/// Creep order: hind left, fore left, hind right, fore right (feet are fore left, fore right, hind left, hind right).
const CREEP: [usize; 4] = [2, 0, 3, 1];

/// The most one crawl onto a place turns the arm-dog [rad]. A place turned farther from its heading is reached in
/// passes, each laying its four footholds at most this far round from where the body heads as the pass starts (its feet
/// stay under it). Every foothold laid at once on a place turned 1.2 rad, the swinging fore left foot came down across
/// the fore right, their shanks met, and it fell carrying the macaroni (world shift seeds 118 and 124); turned 0.8 rad,
/// natively, its legs did not touch.
const CRAWL_TURN_MAX: f64 = 0.6;

#[derive(Clone, Debug)]
struct Quad {
    stance: [bool; 4],
    t_sw: f64,
    swing_h: f64,
    nominal: [[f64; 2]; 4],
    step: Option<QStep>,
    crawl: Option<Crawl>,
    /// How many times each foot has been stepped in this crawl onto a place.
    crawl_tries: [u8; 4],
    /// While a crawl turns less than its place does (`CRAWL_TURN_MAX`): the place, and the heading its footholds are
    /// laid at, kept for the whole pass (the body turns under it).
    crawl_yaw: Option<([f64; 3], f64)>,
    hold: [f64; 2],
    /// Forward speed filtered over 0.8 s and the integral of its excess over the command, as for the humanoids
    /// (negative: a shortfall being made up).
    v_walk: f64,
    v_over: f64,
}

#[derive(Clone, Debug)]
enum Gait {
    Biped(Biped),
    Quad(Quad),
}

/// Noise and delay at a controller's reads of its robot's state ([`Controller::set_sensing`]): the joint angles and
/// velocities (`World::owner_state_into`) and the feet's vertical loads (`World::link_contact_forces_into`). Every
/// level is `assumed` (no vendor figure is cited for it).
///
/// Delay: each period's true readings go into a `fs_control` [`HistoryBuffer`] and the controller reads them back as
/// they were `delay_s` earlier, zero-order hold (a period's samples are 4 ms apart, so 10 ms reads the sample 12 ms old
/// and 30 ms the one 32 ms old). Noise: then each value gets a draw of standard deviation σ for its channel, from a
/// counter-based generator keyed by (seed, robot, period, channel, index): the same draws on every run, platform and
/// browser (sums of uniforms from an integer hash, no transcendental function; twelve of them, less six, give a
/// standard deviation of one, cut off at six).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sensing {
    pub seed: u64,
    /// Base linear velocity [m/s] (world axes) and angular velocity [rad/s].
    pub sigma_v: f64,
    pub sigma_w: f64,
    /// Joint angles [rad] and velocities [rad/s].
    pub sigma_q: f64,
    pub sigma_qd: f64,
    /// Each foot's vertical load [N].
    pub sigma_f: f64,
    /// Transport delay [s].
    pub delay_s: f64,
}

impl Sensing {
    /// No noise and no delay: the controller still reads through the sensing path (and computes its robot's dynamics
    /// itself), which gives bit for bit the motion of a controller without it.
    pub const EXACT: Self = Self { seed: 0, sigma_v: 0.0, sigma_w: 0.0, sigma_q: 0.0, sigma_qd: 0.0, sigma_f: 0.0, delay_s: 0.0 };
}

/// SplitMix64's finaliser.
fn mix64(mut z: u64) -> u64 {
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    z ^ (z >> 31)
}

/// A standard normal draw (Irwin–Hall: twelve uniforms less six) for one key: integer arithmetic, then twelve exact
/// conversions and a fixed-order sum, so the same on every platform.
fn sensed_normal(seed: u64, robot: u64, period: u64, channel: u64, index: u64) -> f64 {
    let key = mix64(mix64(mix64(mix64(seed ^ 0x5eed_5eed_5eed_5eed) ^ robot) ^ period) ^ ((channel << 40) | index));
    let mut sum = 0.0;
    for k in 0..12u64 {
        let u = mix64(key ^ k.wrapping_mul(0x9e37_79b9_7f4a_7c15));
        sum += ((u >> 11) as f64 + 0.5) * (1.0 / 9_007_199_254_740_992.0);
    }
    sum - 6.0
}

/// The sensing state of one controller: its settings, the history its delayed reads come from, and the periods read.
struct Sensor {
    cfg: Sensing,
    robot: u64,
    period: u64,
    state: Option<HistoryBuffer>,
    feet: Option<HistoryBuffer>,
    /// Working lists: the joined state, and a delayed read.
    tmp: Vec<f64>,
    read: Vec<f64>,
    /// Each dof's speed limit (∞ without one): a sensed joint velocity is held within it, as the world holds the true one.
    vmax: Vec<f64>,
}

impl Sensor {
    /// The delayed reading of `now` (`values` hold the true one, and are replaced by the sensed one).
    fn delayed(buf: &mut Option<HistoryBuffer>, delay_s: f64, period_s: f64, now: f64, values: &mut [f64], tmp: &mut Vec<f64>)
        -> R<()> {
        if delay_s <= 0.0 {
            return Ok(());
        }
        let b = match buf {
            Some(b) => b,
            None => {
                let capacity = (delay_s / period_s).ceil() as usize + 3;
                let spec = HistoryChannelSpec::new(values.len(), capacity, delay_s, 0.0, 0.0, HistoryInterp::ZeroOrderHold)
                    .map_err(err("sensing history"))?;
                buf.insert(HistoryBuffer::new(spec, now, values).map_err(err("sensing history"))?)
            }
        };
        b.insert(now, values).map_err(err("sensing history"))?;
        tmp.clear();
        tmp.resize(values.len(), 0.0);
        b.read_delayed(now, tmp).map_err(err("sensing history"))?;
        values.copy_from_slice(tmp);
        Ok(())
    }
}

/// What the controller did last period, for the HUD and the tests.
#[derive(Clone, Debug, Default)]
pub struct Telemetry {
    pub com: [f64; 3],
    pub com_vel: [f64; 3],
    pub dcm: [f64; 2],
    pub dcm_ref: [f64; 2],
    pub vrp: [f64; 2],
    /// Feet in contact as planned, one flag per foot.
    pub stance: Vec<bool>,
    /// Planned footholds `[x, y, yaw]` of the swinging feet (empty while standing).
    pub plan: Vec<[f64; 3]>,
    /// Vertical contact force per foot [N] (from the world).
    pub foot_fz: Vec<f64>,
    pub qp_failures: usize,
    pub qp_iterations: usize,
    pub qp_solves: usize,
    /// Largest horizontal slip of a planted foot since it landed [m], over all stances.
    pub max_slip: f64,
    /// While the world reads the feet's floor contacts back (`World::set_slip_readback`; empty otherwise): the stances
    /// that have ended since the caller last emptied this list, and each foot's present one.
    pub stances: Vec<Stance>,
    pub stance_now: Vec<Option<Stance>>,
    pub steps_taken: usize,
    /// Docking: each foot's distance off its foothold when it counts as off (0 when on it), whether an arm is held, and
    /// whether a docking step is wanted.
    pub dock_why: [f64; 4],
    /// Where the robot stands: where its body rests over its feet (the middle of its feet, moved by `rest_offset`), on
    /// the floor (x, y) [m]. A place to stand is this point; a figure's root stands there.
    pub station: [f64; 2],
    /// Centre-of-mass acceleration the controller asked for last period.
    pub com_acc_des: [f64; 3],
    /// The VRP the DCM feedback asked for before it was clamped to the support polygon.
    pub vrp_raw: [f64; 2],
    /// Sole centre of each foot (world) and how many of its contact points the QP used.
    pub feet_pos: Vec<[f64; 3]>,
    pub contact_points: Vec<usize>,
    /// The last touchdown: phase time, foot, where it landed (sole centre) and where it was aimed `[x, y, yaw]`, and
    /// whether the floor carried it (by force) or the swing ran out of time.
    pub touchdown: Option<(f64, usize, [f64; 3], [f64; 3], bool)>,
    /// Phase time of the step in progress (negative during the weight shift), and the swinging foot (−1 none).
    pub step_t: f64,
    pub swing: i32,
    /// The QP's own centre-of-mass acceleration (`J_com q̈`), its planned total contact force and the world's measured
    /// total contact force on the robot [N], last period.
    pub com_acc_qp: [f64; 3],
    pub force_plan: [f64; 3],
    pub force_world: [f64; 3],
    /// The QP's status last period.
    pub qp_status: String,
    /// Joint accelerations the QP planned last period (all dofs; zero where it was not solved).
    pub qdd_plan: Vec<f64>,
    /// Dofs whose planned torque was at its effort limit (within 1 %) last period.
    pub tau_at_limit: Vec<usize>,
    /// What the joints delivered in the world's last substep before this period, while the world reads it back
    /// (`World::set_torque_readback`; 0 and empty otherwise): the largest |τ| / effort among them, and the dofs above
    /// their effort. `tau_at_limit` is what was commanded; the world's servos add to it (see `world::TorqueReadback`).
    pub tau_real_max_ratio: f64,
    pub tau_real_over: Vec<usize>,
    /// The centre of mass's velocity-product acceleration `J̇_com v` the QP planned with, last period.
    pub com_jdot_v: [f64; 3],
    /// The planned contact force on each foot [N, world axes] and its free yaw moment, about the vertical through its
    /// centre of pressure [N·m]: the QP's forces at its contact points, summed, last period (zero for a foot with none,
    /// and for every foot when the QP failed).
    pub foot_force_plan: Vec<[f64; 4]>,
    /// While the shear probe is on ([`Controller::set_shear_probe`]; empty otherwise): the planned force on each foot
    /// again, from last period's QP solved once more with one kind of task asking for no acceleration of its own, one
    /// list per [`TaskKind::ALL`] entry (empty where that solve failed). What a kind of task adds to a foot's shear is
    /// the difference from `foot_force_plan`.
    pub foot_force_probe: Vec<Vec<[f64; 4]>>,
}

/// The kinds of task in the controller's QP, for the shear probe ([`Controller::set_shear_probe`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TaskKind {
    /// The centre of mass's horizontal acceleration (the DCM walk, or the quadruped's velocity tracking).
    ComXy,
    /// Its height.
    ComZ,
    /// The pelvis held while an arm works.
    PelvisHold,
    /// The base's roll and pitch held upright.
    BaseTilt,
    /// The base's yaw: the heading held and the commanded yaw rate.
    BaseYaw,
    /// Planted feet held still (braking what velocity they still have, a touchdown's included), pressed down and
    /// levelled: the hard rows of a touching foot and the soft rows of a hovering one.
    Stance,
    /// Swinging feet on their trajectories (position and yaw).
    Swing,
    /// Hand targets.
    Hands,
    /// The posture of every joint off the legs: arms (commanded or nominal), waist, torso and head.
    UpperBody,
    /// The legs' posture rows.
    Legs,
}

impl TaskKind {
    /// Every kind, in the order of [`Telemetry::foot_force_probe`].
    pub const ALL: [Self; 10] = [
        Self::ComXy,
        Self::ComZ,
        Self::PelvisHold,
        Self::BaseTilt,
        Self::BaseYaw,
        Self::Stance,
        Self::Swing,
        Self::Hands,
        Self::UpperBody,
        Self::Legs,
    ];
}

/// One foot's time on the floor: from the period it was first planted (planned in stance, and carrying over 5 % of the
/// robot's weight) to the last it was before the gait planned it off the floor again.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stance {
    pub foot: usize,
    /// World time of its first and last periods [s].
    pub from: f64,
    pub to: f64,
    /// Where its sole's centre was first planted (world x, y) [m], and the farthest the centre got from there.
    pub at: [f64; 2],
    pub slip_m: f64,
    /// What its floor contacts did: friction utilisation, the friction met, the path slid.
    pub floor: FootFloor,
}

#[derive(Clone)]
struct SlipRef {
    pos: [f64; 2],
    rot: M3,
    slip: [f64; 2],
}

/// A whole-body controller for one robot of the world.
pub struct Controller {
    pub id: String,
    pub kind: Kind,
    model: ArticulatedModel,
    ws: ArticulatedWorkspace,
    pattern: Arc<TreeSparsityPattern>,
    mass_sparse: TreeSparseMatrix,
    nv: usize,
    effort: Vec<f64>,
    actuated: Vec<bool>,
    sel: Vec<usize>,
    col: Vec<Option<usize>>,
    /// Per link: the QP columns of the dofs on its chain to the root, with those dofs, in column order (where its
    /// Jacobian rows can be nonzero).
    chain_cols: Vec<Vec<(usize, usize)>>,
    pub feet: Vec<Foot>,
    /// Per dof: its qpos address and position limits, for actuated scalar joints that have them.
    qlim: Vec<Option<(usize, f64, f64)>>,
    hands: Vec<usize>,
    grip_dofs: Vec<Vec<usize>>,
    hips: Vec<usize>,
    q_nom: Vec<f64>,
    /// Angles a caller commands for named joints (an arm worked by the kitchen's task layer), by qpos address. They
    /// replace the nominal posture for those joints and are tracked stiffly, through the robot's own dynamics.
    posture_cmd: Vec<Option<f64>>,
    /// Where each commanded joint's reference has got to: it moves toward the command at the joint's posture rate,
    /// so a far target is reached at a speed the motor can hold instead of saturating it and overshooting.
    posture_ref: Vec<Option<f64>>,
    /// How far each joint of a humanoid's free arm may swing from its posture ([`FREE_ARM_SWING`], or as far as it was
    /// when its arm was freed, closing in as it comes home), by qpos address; `None` while the joint is not free.
    free_swing: Vec<Option<f64>>,
    /// Joint name to (qpos address, dof address, lower, upper limit, posture rate rad/s), for
    /// [`Self::set_joint_posture`]. The rate is half the joint's speed limit, at most 2 rad/s.
    joint_index: Vec<(String, usize, usize, f64, f64, f64)>,
    /// Per link: what its name says about its joint, for the posture task's weights (names never change, so they are
    /// read once here rather than searched every period).
    posture_class: Vec<PostureClass>,
    pub mass: f64,
    ground: f64,
    /// Height of the centre of mass above the floor the controller holds now, walking and standing [m]: a humanoid
    /// sinks to walk and rises to stand (`zc` moves between them at 0.2 m/s), a quadruped keeps one height.
    zc: f64,
    zc_walk: f64,
    zc_stand: f64,
    /// Time standing still, no step and no command [s].
    still_t: f64,
    /// The centre of mass relative to the base while the robot stands with no arm commanded (followed over 0.2 s),
    /// in its heading frame (x, y) [m]: a humanoid standing holds its base there over its feet, wherever a commanded
    /// arm then puts its centre of mass.
    com_base0: [f64; 2],
    /// Where a standing humanoid's pelvis rests, arms at rest: forward and left of the middle of its feet in its heading
    /// frame [m]; learnt as `com_base0` is.
    pelvis_rest: Option<[f64; 2]>,
    /// The arm-dog's body at rest, arm at rest: forward and left of the middle of its feet in its heading frame, and
    /// its height above the floor [m].
    quad_rest: Option<[f64; 3]>,
    /// The body's rest offset over its feet (`rest_offset`) as it was when the robot was given its place to stand: its
    /// feet are placed by it, and where it stands is measured by it, until the place is cleared.
    dock_rest: Option<[f64; 2]>,
    /// Where the body is held now while an arm works: it starts where the body is and moves to its rest place at a
    /// walking pace (`slew_hold`).
    hold_pt: Option<[f64; 3]>,
    /// The mass of the links a commanded joint carries, and their centre of mass's height above the base when they were
    /// first held so: how far the held arm has since raised the centre of mass is not the body's height.
    arm_rise0: Option<(f64, f64)>,
    /// Where the base stood (world x, y, z) when an arm began to work with the robot standing on all its feet; it is
    /// held there until the arm is released or a step is taken.
    arm_hold: Option<[f64; 3]>,
    /// Time since the feet last moved (a step, or a commanded walk) [s].
    planted_t: f64,
    /// How far the base still has to turn to the heading it is steered to [rad].
    yaw_left: f64,
    /// Settled on its feet: no step to take and done turning (latched until it next steps or walks; `is_standing`).
    settled: bool,
    omega: f64,
    base_tilt0: M3,
    yaw_ref: f64,
    /// The base twist the gait follows: the caller's request saturated to [`Self::envelope`] and slewed toward it.
    cmd: [f64; 3],
    /// The caller's last base twist request.
    cmd_request: [f64; 3],
    /// A place to stand (x, y of the middle of the feet, and heading), for a quadruped docking more finely than its trot
    /// can steer: it steps each diagonal pair to footholds about it, then stands.
    stance_target: Option<[f64; 3]>,
    hand: Vec<Option<HandTarget>>,
    payload: Vec<f64>,
    gripper_closed: Vec<bool>,
    gait: Gait,
    qp: Vec<((usize, usize), QpWorkspace)>,
    last_size: (usize, usize),
    pool: ArenaPool,
    gate: CancelGate,
    pub telemetry: Telemetry,
    slip_ref: Vec<Option<SlipRef>>,
    last_tau_max: f64,
    scratch: Scratch,
    /// Noise and delay at its state reads ([`Self::set_sensing`]); `None` reads the world exactly.
    sensor: Option<Sensor>,
    /// The shear probe's QP workspace, once on ([`Self::set_shear_probe`]): its own, so the period's solve and its warm
    /// start are untouched.
    probe: Option<ShearProbe>,
    #[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
    stance_kernel: Option<stance_kernel::Readout>,
    /// Each foot's centre of pressure as last planned, from its sole's centre (world x, y): where the twist box is
    /// taken.
    foot_cop: Vec<Option<[f64; 2]>>,
    /// Whether a humanoid walking forward keeps its feet in the twist box ([`Self::set_twist_box`]).
    twist_box: bool,
}

/// The shear probe's memory: a QP workspace of the size it was last used at, its own arena and gate, and the linear
/// term and row bounds it varies.
struct ShearProbe {
    size: (usize, usize),
    qp: Option<QpWorkspace>,
    pool: ArenaPool,
    gate: CancelGate,
    lin: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    nz: Vec<(usize, f64)>,
}

/// One period's QP as solved (`QpProblem`'s parts), for the shear probe: equality rows of the planted feet from row
/// `eq0`, contact forces in units of `fs` [N].
struct QpParts<'a> {
    hess: &'a [f64],
    lin: &'a [f64],
    lower: &'a [f64],
    upper: &'a [f64],
    a_rows: &'a [f64],
    lo: &'a [f64],
    hi: &'a [f64],
    eq0: usize,
    fs: f64,
}

/// Borrow the actual last whole-body problem for independent native solves. Columns from
/// `force_start` are world contact forces in XYZ triples, each in units of `force_unit_n`.
/// The four friction inequalities per point precede any whole-foot twist bounds.
#[cfg(not(target_arch = "wasm32"))]
pub struct StanceQp<'a> {
    pub problem: QpProblem<'a>,
    pub force_start: usize,
    pub force_unit_n: f64,
    pub friction_rows: std::ops::Range<usize>,
    /// (dynamics row, local dof) for each torque-limited joint.
    pub torque_rows: &'a [(usize, usize)],
}

/// Where the QP's columns are: the controller's selected dofs, each link's chain columns (column, dof), and each dof's
/// column.
type Columns<'a> = (&'a [usize], &'a [Vec<(usize, usize)>], &'a [Option<usize>]);
/// The period's contact points (link, point in the link's frame) and each one's offset from its foot's sole centre
/// (world x, y).
type ContactArms<'a> = (&'a [(usize, [f64; 3])], &'a [[f64; 2]]);

/// The QP columns where a task row with support `at` is nonzero, and its entries there (as the Hessian is summed):
/// `support` is where the columns are.
fn row_nz(a: &[f64], at: Support, support: Columns<'_>, nz: &mut Vec<(usize, f64)>) {
    let (sel, chain_cols, col) = support;
    nz.clear();
    let mut take = |c: usize, d: usize| {
        if a[d] != 0.0 {
            nz.push((c, a[d]));
        }
    };
    match at {
        Support::Any => sel.iter().enumerate().for_each(|(c, &d)| take(c, d)),
        Support::Chain(link) => chain_cols[link].iter().for_each(|&(c, d)| take(c, d)),
        Support::Dof(d) => {
            if let Some(c) = col[d] {
                take(c, d);
            }
        }
    }
}

/// A walking humanoid's twist box: two rows per foot touching at two points or more,
/// `±Σ (d_k − c) × f_k ≤ TWIST_MU · Σ |d_k − c|·f_z,k` over its points (d their offsets `arms` from the sole's centre,
/// f their planned forces, the force variables from column `ns` of each n-wide row of `a_rows`), about `c`, its centre
/// of pressure as last planned (before that, the middle of its touching points). Rows from `r`; returns the next.
#[inline(never)]
fn twist_box(
    a_rows: &mut [f64],
    hi: &mut [f64],
    mut r: usize,
    (n, ns): (usize, usize),
    feet: &[Foot],
    (contacts, arms): ContactArms<'_>,
    cop: &[Option<[f64; 2]>],
) -> usize {
    for (i, f) in feet.iter().enumerate() {
        let on = |k: &usize| contacts[*k].0 == f.link;
        let points = (0..contacts.len()).filter(on).count();
        if points < 2 {
            continue;
        }
        let c = cop.get(i).copied().flatten().unwrap_or_else(|| {
            let s = (0..contacts.len())
                .filter(on)
                .fold([0.0; 2], |s, k| [s[0] + arms[k][0], s[1] + arms[k][1]]);
            [s[0] / points as f64, s[1] / points as f64]
        });
        for sgn in [1.0, -1.0] {
            let row = &mut a_rows[r * n..(r + 1) * n];
            for k in (0..contacts.len()).filter(on) {
                let d = [arms[k][0] - c[0], arms[k][1] - c[1]];
                row[ns + 3 * k] = -sgn * d[1];
                row[ns + 3 * k + 1] = sgn * d[0];
                row[ns + 3 * k + 2] = -TWIST_MU * d[0].hypot(d[1]);
            }
            hi[r] = 0.0;
            r += 1;
        }
    }
    r
}

/// Each foot's planned centre of pressure, as an offset from its sole's centre (`None` for a foot the plan loads with
/// under 1 % of the weight, and for every foot without a solution).
fn foot_cops(feet: &[Foot], (contacts, arms): ContactArms<'_>, x: Option<&[f64]>, out: &mut Vec<Option<[f64; 2]>>) {
    out.clear();
    out.resize(feet.len(), None);
    let Some(x) = x else { return };
    for (i, f) in feet.iter().enumerate() {
        let (mut fz, mut m) = (0.0, [0.0; 2]);
        for k in (0..contacts.len()).filter(|&k| contacts[k].0 == f.link) {
            fz += x[3 * k + 2];
            m = [m[0] + x[3 * k + 2] * arms[k][0], m[1] + x[3 * k + 2] * arms[k][1]];
        }
        if fz > 0.01 {
            out[i] = Some([m[0] / fz, m[1] / fz]);
        }
    }
}

/// Each foot's planned contact force [N] and its free yaw moment [N·m], the moment about its centre of pressure: the
/// forces `x` (three per contact point, in units of `fs`) of the points on its link, summed, and their moments at the
/// points' offsets `arms` from the sole's centre, less the summed force's at the centre of pressure; zero for every
/// foot without a solution.
fn foot_forces(feet: &[Foot], (contacts, arms): ContactArms<'_>, x: Option<&[f64]>, fs: f64, out: &mut Vec<[f64; 4]>) {
    out.clear();
    out.resize(feet.len(), [0.0; 4]);
    let Some(x) = x else { return };
    for (i, f) in feet.iter().enumerate() {
        let o = &mut out[i];
        let mut cop = [0.0; 2];
        for k in (0..contacts.len()).filter(|&k| contacts[k].0 == f.link) {
            for a in 0..3 {
                o[a] += x[3 * k + a] * fs;
            }
            o[3] += (arms[k][0] * x[3 * k + 1] - arms[k][1] * x[3 * k]) * fs;
            cop = [
                cop[0] + x[3 * k + 2] * fs * arms[k][0],
                cop[1] + x[3 * k + 2] * fs * arms[k][1],
            ];
        }
        if o[2] > 0.0 {
            o[3] -= (cop[0] * o[1] - cop[1] * o[0]) / o[2];
        }
    }
}

impl ShearProbe {
    /// Solve the period's QP once for each [`TaskKind`], that kind's rows asking only for their `b0` (their linear term
    /// moved by `w·a·(b − b0)`; a planted foot's hard rows bounded at theirs), cold, and put each solve's planned foot
    /// forces in `out` (an empty list where it found no optimum).
    #[inline(never)]
    #[allow(clippy::too_many_arguments)]
    fn run(
        &mut self,
        qp: &QpParts<'_>,
        tasks: &Tasks,
        eq_b0: &[f64],
        support: Columns<'_>,
        (feet, contacts): (&[Foot], ContactArms<'_>),
        out: &mut Vec<Vec<[f64; 4]>>,
    ) -> R<()> {
        let size = (qp.lin.len(), qp.lo.len());
        if self.size != size || self.qp.is_none() {
            self.qp = Some(QpWorkspace::new(size.0, size.1).map_err(err("shear probe QP workspace"))?);
            self.size = size;
        }
        let ns = qp.lin.len() - 3 * contacts.0.len();
        out.resize_with(TaskKind::ALL.len(), Vec::new);
        for (slot, kind) in out.iter_mut().zip(TaskKind::ALL) {
            copy_into(&mut self.lin, qp.lin);
            copy_into(&mut self.lo, qp.lo);
            copy_into(&mut self.hi, qp.hi);
            for r in (0..tasks.a.len()).filter(|&r| tasks.kind[r] == kind) {
                row_nz(&tasks.a[r], tasks.at[r], support, &mut self.nz);
                let db = tasks.w[r] * (tasks.b[r] - tasks.b0[r]);
                for &(c, a) in &self.nz {
                    self.lin[c] += a * db;
                }
            }
            if kind == TaskKind::Stance {
                for (k, &b0) in eq_b0.iter().enumerate() {
                    self.lo[qp.eq0 + k] = b0;
                    self.hi[qp.eq0 + k] = b0;
                }
            }
            let problem = QpProblem::new(qp.hess, &self.lin)
                .bounds(Some(qp.lower), Some(qp.upper))
                .constraints(qp.a_rows, Some(&self.lo), Some(&self.hi));
            let ws = self.qp.as_mut().expect("probe workspace");
            let key = StreamKey {
                seed: 7,
                kernel_id: 0x6b77_6263,
                tile: 0,
                iteration: 0,
            };
            let gate = &self.gate;
            let x = self.pool.scope(|arena| {
                let cx = Cx::new(gate, arena, key, Budget::INFINITE, ExecMode::Deterministic);
                solve_qp(&problem, ws, QpStart::Cold, &cx)
                    .ok()
                    .filter(|rep| rep.status == QpStatus::Optimal)
                    .map(|rep| rep.solution[ns..].to_vec())
            });
            match x {
                Some(x) => foot_forces(feet, contacts, Some(&x), qp.fs, slot),
                None => slot.clear(),
            }
        }
        Ok(())
    }
}

fn base_state() -> BaseState {
    BaseState::stationary(Se3::identity())
}

/// What a link's name says about its joint, for the posture task: a leg joint ("hip", "knee", "ankle", "thigh" or
/// "shank" in its name), the knee (a humanoid's "knee", a quadruped's "shank"), an arm joint ("shoulder", "elbow",
/// "wrist" or "forearm"), and its side ("left", "right").
#[derive(Clone, Copy)]
struct PostureClass {
    leg: bool,
    knee: bool,
    arm: bool,
    left: bool,
    right: bool,
}

impl PostureClass {
    fn of(name: &str, kind: Kind) -> Self {
        Self {
            leg: ["hip", "knee", "ankle", "thigh", "shank"].iter().any(|s| name.contains(s)),
            knee: match kind {
                Kind::Biped => name.contains("knee"),
                Kind::Quadruped => name.contains("shank"),
            },
            arm: ["shoulder", "elbow", "wrist", "forearm"].iter().any(|s| name.contains(s)),
            left: name.contains("left"),
            right: name.contains("right"),
        }
    }
}

/// Dense rows of a task: `a · q̈ = b`, weight `w` per row, and where each row can be nonzero. For the shear probe, each
/// row's kind and `b0`, what it asks with no acceleration of its own (its velocity-product term alone).
#[derive(Default)]
struct Tasks {
    a: Vec<Vec<f64>>,
    b: Vec<f64>,
    w: Vec<f64>,
    at: Vec<Support>,
    b0: Vec<f64>,
    kind: Vec<TaskKind>,
}
impl Tasks {
    fn push(&mut self, a: Vec<f64>, b: f64, w: f64, at: Support, (kind, b0): (TaskKind, f64)) {
        self.a.push(a);
        self.b.push(b);
        self.w.push(w);
        self.at.push(at);
        self.b0.push(b0);
        self.kind.push(kind);
    }
}

/// The dofs outside which a task row is zero: any (the centre of mass's rows), those of a link's chain to the root
/// (a Jacobian row of the link: [`Controller::rows_point`], [`Controller::rows_angular`]), or one (a posture or base
/// hold row). The Hessian is summed over each row's nonzeros, and they are looked for only there.
#[derive(Clone, Copy)]
enum Support {
    Any,
    Chain(usize),
    Dof(usize),
}

/// Memory [`Controller::update`] works in, kept from one control period to the next so that a period, once these have
/// grown to the robot's sizes, allocates nothing for them. Every buffer is emptied or overwritten before it is read:
/// none carries a value from one period into the next.
#[derive(Default)]
struct Scratch {
    /// The robot's configuration and velocity this period.
    q: Vec<f64>,
    v: Vec<f64>,
    /// The dense mass matrix, a zero joint acceleration and zero external wrenches for inverse dynamics, and the bias
    /// forces `h`.
    m: Vec<f64>,
    zeros: Vec<f64>,
    ext: Vec<Wrench>,
    h: Vec<f64>,
    /// The QP: Hessian and linear term, constraint rows and their bounds, the torque rows, variable bounds, solution.
    hess: Vec<f64>,
    lin: Vec<f64>,
    a_rows: Vec<f64>,
    lo: Vec<f64>,
    hi: Vec<f64>,
    torque_rows: Vec<(usize, usize)>,
    #[cfg(not(target_arch = "wasm32"))]
    force_unit_n: f64,
    lower: Vec<f64>,
    upper: Vec<f64>,
    x: Vec<f64>,
    /// What goes to the world: torques, planned accelerations, servo targets and gains.
    tau: Vec<f64>,
    qdd: Vec<f64>,
    q_des: Vec<f64>,
    kp: Vec<f64>,
    kd: Vec<f64>,
    /// Jacobian rows, and what holds them through a period: the centre of mass's three rows, the tasks, the stance
    /// feet's equality rows, each contact point's three rows, and one task row's nonzeros as the Hessian is summed.
    rows: Rows,
    jcom: [Vec<f64>; 3],
    tasks: Tasks,
    eq_rows: Vec<(Vec<f64>, f64)>,
    /// Each equality row's `b0` (as [`Tasks::b0`]; they are all a planted foot's).
    eq_b0: Vec<f64>,
    /// Each contact point's offset (world x, y) from its foot's sole centre ([0, 0] for a point on no foot).
    arms: Vec<[f64; 2]>,
    jc: Vec<[Vec<f64>; 3]>,
    nz: Vec<(usize, f64)>,
    /// The period's kinematics and velocity-product dynamics (their poses are the link poses); the links an arm the
    /// task layer holds carries; the links whose point motion is prepared, and that motion; contact forces on every
    /// link of the world.
    receipts: Receipts,
    /// Every link's frame this period, from those poses.
    frames: Vec<Frame>,
    carried: Vec<bool>,
    want: Vec<bool>,
    motion: Vec<Option<PreparedLinkPointMotion>>,
    forces: Vec<[f64; 3]>,
    /// Per foot: its vertical contact force and sole centre; the planned contact points; swing trajectories; the
    /// planned footholds and stance (these two and `foot_fz` become the telemetry's, whose last ones come back here).
    foot_fz: Vec<f64>,
    feet_centers: Vec<[f64; 3]>,
    contact_links: Vec<(usize, [f64; 3])>,
    swing_tasks: Vec<SwingTask>,
    plan: Vec<[f64; 3]>,
    stance: Vec<bool>,
    /// A support polygon's points and their hull; the dofs of commanded joints; which hands have targets.
    pts: Vec<[f64; 2]>,
    hull: Vec<[f64; 2]>,
    commanded: Vec<usize>,
    hand_active: Vec<bool>,
}

impl Scratch {
    /// Give last period's task, equality and contact rows back to the pool, emptying the lists that held them.
    fn recycle(&mut self) {
        self.rows.spare.append(&mut self.tasks.a);
        self.tasks.b.clear();
        self.tasks.w.clear();
        self.tasks.at.clear();
        self.tasks.b0.clear();
        self.tasks.kind.clear();
        self.eq_b0.clear();
        self.rows.spare.extend(self.eq_rows.drain(..).map(|(row, _)| row));
        self.rows.spare.extend(self.jc.drain(..).flatten());
    }
}

/// The robot's forward kinematics this period, and its inverse dynamics at zero joint acceleration under zero gravity,
/// as `fs-mbd`'s owned receipts: `prepare_point_motion` is offered only on those. They are filled from borrowed results
/// (the world's kinematics, the workspace's inverse dynamics), which the same code computes (`forward_kinematics` and
/// `inverse_dynamics` are that code run into newly allocated receipts), so the kinematics that give the link poses
/// serve the point motion as well, instead of being computed a second time. Only the fields `prepare_point_motion` and
/// `update` read are filled: the inverse dynamics' body wrenches stay empty.
struct Receipts {
    kin: Kinematics,
    id0: InverseDynamics,
}

impl Default for Receipts {
    fn default() -> Self {
        Self {
            kin: Kinematics { world_from_link: Vec::new(), body_twist: Vec::new() },
            id0: InverseDynamics { generalized_force: Vec::new(), body_acceleration: Vec::new(), body_wrench: Vec::new() },
        }
    }
}

/// `buf` emptied and refilled with a copy of `src`.
fn copy_into<T: Copy>(buf: &mut Vec<T>, src: &[T]) {
    buf.clear();
    buf.extend_from_slice(src);
}

/// A swinging foot's task this period: the foot, its target position, velocity and acceleration, and its target yaw and
/// yaw rate (NaN when its yaw is free).
type SwingTask = (usize, [f64; 3], [f64; 3], [f64; 3], f64, f64);

/// Jacobian rows handed out and taken back, so that a period's rows reuse the last period's memory.
#[derive(Default)]
struct Rows {
    spare: Vec<Vec<f64>>,
}

/// A link's rotation (row-major) and origin in the world this period: its pose converted once (`rot_of`, `pos_of`).
/// A pose's conversion composes its motor, and the period's Jacobian rows, world points and orientations would
/// otherwise convert the same few poses again on every visit, to the same values.
type Frame = (M3, [f64; 3]);

/// The world's axes: the directions `u` of the three rows [`Controller::rows_point`] and [`Controller::rows_angular`]
/// give, as the period's callers set them (`u[k] = 1.0` in a vector of zeros).
const AXES: [[f64; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Add a joint's term `w` at dof `d` to each of three rows along its axis.
fn add_axes(acc: &mut [Vec<f64>; 3], d: usize, w: [f64; 3]) {
    for (row, u) in acc.iter_mut().zip(AXES) {
        row[d] += dot(u, w);
    }
}

impl Rows {
    /// A row of `n` zeros, as `vec![0.0; n]`.
    fn zeroed(&mut self, n: usize) -> Vec<f64> {
        let mut row = self.spare.pop().unwrap_or_default();
        row.clear();
        row.resize(n, 0.0);
        row
    }

    /// A copy of `src`, as `src.to_vec()`.
    fn copy_of(&mut self, src: &[f64]) -> Vec<f64> {
        let mut row = self.spare.pop().unwrap_or_default();
        row.clear();
        row.extend_from_slice(src);
        row
    }

    /// A row read and done with.
    fn give(&mut self, row: Vec<f64>) {
        self.spare.push(row);
    }
}

/// `buf` emptied and refilled with `n` copies of `x`: what `vec![x; n]` makes, in memory kept from the last period.
fn refill<T: Clone>(buf: &mut Vec<T>, x: T, n: usize) -> &mut Vec<T> {
    buf.clear();
    buf.resize(n, x);
    buf
}

impl Controller {
    /// A controller for robot `id`, made from its links in the world and its present (standing) state: the feet are
    /// found by name (ankle roll links of a humanoid, shanks of a quadruped), their contact points are the lowest
    /// points of their colliders now, and the present posture becomes the nominal one.
    pub fn new(world: &mut World, id: &str) -> R<Self> {
        let links = world.owner_link_defs(id)?;
        let model = ArticulatedModel::new(links).map_err(err("controller model"))?;
        let nv = model.dof_count();
        let mut ws = ArticulatedWorkspace::new(&model);
        let pattern = model.tree_sparsity(TreeBoundary::Prescribed, nv * (nv + 1)).map_err(err("mass pattern"))?;
        let mass_sparse = TreeSparseMatrix::new(&pattern);
        let names: Vec<String> = model.links().iter().map(|l| l.name().to_owned()).collect();
        let mut effort = vec![0.0; nv];
        let mut actuated = vec![false; nv];
        let mut qlim = vec![None; nv];
        for (li, l) in model.links().iter().enumerate() {
            if let (Some(d), true) = (model.dof_adr(li), l.joint().is_scalar()) {
                effort[d] = l.joint().limits().map_or(50.0, |lim| lim.effort());
                actuated[d] = true;
                if let (Some(lim), Some(qa)) = (l.joint().limits(), model.qpos_adr(li)) {
                    qlim[d] = Some((qa, lim.lower(), lim.upper()));
                }
            }
        }
        let sel: Vec<usize> = (0..nv).filter(|&d| d < 6 || (actuated[d] && effort[d] >= QP_MIN_EFFORT)).collect();
        let mut col = vec![None; nv];
        for (c, &d) in sel.iter().enumerate() {
            col[d] = Some(c);
        }
        let chain_cols = (0..model.link_count())
            .map(|li| {
                let mut cols = Vec::new();
                let mut cursor = Some(li);
                while let Some(a) = cursor {
                    let l = &model.links()[a];
                    if let Some(d0) = model.dof_adr(a) {
                        cols.extend((d0..d0 + l.joint().dof_count()).filter_map(|d| col[d].map(|c| (c, d))));
                    }
                    cursor = l.parent();
                }
                cols.sort_unstable();
                cols
            })
            .collect();
        let (q, v) = world.owner_state(id)?;
        let kin = forward_kinematics_into(&model, base_state(), &q, &v, &mut ws).map_err(err("FK"))?;
        let poses: Vec<Se3> = kin.world_from_link.to_vec();
        let samples = world.owner_geom_samples(id)?;
        let spheres = world.owner_link_spheres(id)?;
        let find = |pred: &dyn Fn(&str) -> bool| -> Vec<usize> { (0..names.len()).filter(|&i| pred(&names[i])).collect() };
        let shanks = find(&|n: &str| n.contains("shank"));
        let kind = if shanks.len() == 4 { Kind::Quadruped } else { Kind::Biped };
        let world_point = |li: usize, p: [f64; 3]| add(pos_of(&poses[li]), mv(&rot_of(&poses[li]), p));
        let base_rot = rot_of(&poses[0]);
        let base_yaw = yaw_of(&base_rot);
        let heading = rz(base_yaw);
        let mut feet = Vec::new();
        let foot_links: Vec<usize> = match kind {
            Kind::Biped => {
                let left = find(&|n: &str| n.contains("left") && n.contains("ankle") && n.contains("roll"));
                let right = find(&|n: &str| n.contains("right") && n.contains("ankle") && n.contains("roll"));
                match (left.first(), right.first()) {
                    (Some(&l), Some(&r)) => vec![l, r],
                    _ => return Err(WorldError(format!("{id}: no left and right ankle roll links"))),
                }
            }
            Kind::Quadruped => {
                let leg = |a: &str, b: &str| {
                    shanks.iter().copied().find(|&i| names[i].contains(a) && names[i].contains(b))
                        .ok_or_else(|| WorldError(format!("{id}: no {a} {b} shank")))
                };
                vec![leg("fore", "left")?, leg("fore", "right")?, leg("hind", "left")?, leg("hind", "right")?]
            }
        };
        let mut ground = f64::INFINITY;
        for &fl in &foot_links {
            let pts: Vec<[f64; 3]> = samples.iter().filter(|(l, _)| *l == fl).map(|(_, p)| *p).collect();
            if pts.is_empty() {
                return Err(WorldError(format!("{id}: foot {} has no collider", names[fl])));
            }
            let wz: Vec<f64> = pts.iter().map(|p| world_point(fl, *p)[2]).collect();
            let zmin = wz.iter().copied().fold(f64::INFINITY, f64::min);
            ground = ground.min(zmin);
            let low: Vec<[f64; 3]> = pts.iter().zip(&wz).filter(|(_, z)| **z < zmin + 0.004).map(|(p, _)| *p).collect();
            let rot = rot_of(&poses[fl]);
            let (mut half_width, mut half_length) = (0.0, 0.0);
            let mut sphere = None;
            let points = if kind == Kind::Quadruped {
                let best_sphere = spheres
                    .iter()
                    .filter(|&&(l, _, _)| l == fl)
                    .map(|&(_, sc, r)| (world_point(fl, sc)[2] - r, sc, r))
                    .min_by(|a, b| a.0.total_cmp(&b.0));
                if let Some((sz, sc, r)) = best_sphere
                    && sz <= zmin + 1e-6
                {
                    ground = ground.min(sz);
                    sphere = Some((sc, r));
                    vec![add(sc, mv(&tr(&rot), [0.0, 0.0, -r]))]
                } else {
                    vec![low[0]]
                }
            } else {
                // The sole's rectangle along the robot's heading, at the lowest height, back in the link frame.
                let hw: Vec<[f64; 3]> = low.iter().map(|p| mv(&tr(&heading), world_point(fl, *p))).collect();
                let (x0, x1) = hw.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p[0]), a.1.max(p[0])));
                let (y0, y1) = hw.iter().fold((f64::INFINITY, f64::NEG_INFINITY), |a, p| (a.0.min(p[1]), a.1.max(p[1])));
                let zh = mv(&tr(&heading), [0.0, 0.0, zmin])[2];
                half_width = 0.5 * (y1 - y0);
                half_length = 0.5 * (x1 - x0);
                let corners = [[x0, y0, zh], [x1, y0, zh], [x1, y1, zh], [x0, y1, zh]];
                corners.iter().map(|c| mv(&tr(&rot), sub(mv(&heading, *c), pos_of(&poses[fl])))).collect()
            };
            let n = points.len() as f64;
            let center = [
                points.iter().map(|p| p[0]).sum::<f64>() / n,
                points.iter().map(|p| p[1]).sum::<f64>() / n,
                points.iter().map(|p| p[2]).sum::<f64>() / n,
            ];
            let rot0 = rot_of(&poses[fl]);
            feet.push(Foot { link: fl, points, center, sphere, half_width, half_length, rot0, yaw0: base_yaw });
        }
        let hands: Vec<usize> = match kind {
            Kind::Biped => {
                let left = find(&|n: &str| n.contains("left") && n.contains("wrist") && n.contains("yaw"));
                let right = find(&|n: &str| n.contains("right") && n.contains("wrist") && n.contains("yaw"));
                left.first().into_iter().chain(right.first()).copied().collect()
            }
            Kind::Quadruped => find(&|n: &str| n.contains("arm") && n.contains("wrist") && n.contains("roll")),
        };
        let grip_dofs: Vec<Vec<usize>> = match kind {
            Kind::Biped => ["left", "right"]
                .iter()
                .map(|side| {
                    (0..names.len())
                        .filter(|&i| names[i].contains(side) && names[i].contains("hand"))
                        .filter_map(|i| model.dof_adr(i))
                        .collect()
                })
                .collect(),
            Kind::Quadruped => vec![find(&|n: &str| n.contains("jaw")).into_iter().filter_map(|i| model.dof_adr(i)).collect()],
        };
        let hips: Vec<usize> = if kind == Kind::Quadruped {
            let hip = |a: &str, b: &str| find(&|n: &str| n.contains(a) && n.contains(b) && n.contains("hip")).first().copied();
            [("fore", "left"), ("fore", "right"), ("hind", "left"), ("hind", "right")].iter().filter_map(|(a, b)| hip(a, b)).collect()
        } else {
            Vec::new()
        };
        let mass: f64 = model.links().iter().map(|l| l.inertia().mass()).sum();
        let mut com = [0.0; 3];
        for (li, l) in model.links().iter().enumerate() {
            let c = l.inertia().center_of_mass();
            com = add(com, scale(world_point(li, [c.x, c.y, c.z]), l.inertia().mass() / mass));
        }
        // A humanoid walks with its knees bent (its centre of mass 12 % lower than in the straight-legged pose it is
        // imported in): a straight knee is a kinematic singularity, and at 7 % the G1's swing leg ran out of reach
        // before its foot met the floor (it hovered 1–3 cm up, 0.18 m ahead, knee straight). Standing still it rises to
        // 4 % (knees still bent) on a place to stand, near the height its figure stands at: crouched, Optimus stood
        // 10.8 cm below its figure, and its reach into a cold shelf, fitted at the figure's height, ran its elbow into
        // its shoulder.
        // The arm-dog's imported pose has straight legs too; it stands and walks 15 % lower, knees well bent. A quadruped
        // handed over with its knees already bent (Spot, at its home pose) stands and walks as it is.
        let foot_world = |f: &Foot| -> [f64; 3] {
            if let Some((sc, r)) = f.sphere {
                let c = world_point(f.link, sc);
                [c[0], c[1], c[2] - r]
            } else {
                world_point(f.link, f.center)
            }
        };
        let knees_bent = kind == Kind::Quadruped
            && feet.iter().all(|f| {
                let (knee, foot) = (pos_of(&poses[f.link]), foot_world(f));
                model.links()[f.link].parent().is_some_and(|thigh| {
                    let (a, b) = (sub(knee, pos_of(&poses[thigh])), sub(foot, knee));
                    let len = |x: [f64; 3]| (x[0] * x[0] + x[1] * x[1] + x[2] * x[2]).sqrt();
                    let cos = (a[0] * b[0] + a[1] * b[1] + a[2] * b[2]) / (len(a) * len(b)).max(1e-9);
                    cos.clamp(-1.0, 1.0).acos() > 0.5
                })
            });
        let crouch = if kind == Kind::Biped {
            0.12 * (com[2] - ground)
        } else if knees_bent {
            0.0
        } else {
            0.15 * (com[2] - ground)
        };
        let zc_walk = com[2] - ground - crouch;
        let zc_stand = if kind == Kind::Biped { com[2] - ground - 0.04 * (com[2] - ground) } else { zc_walk };
        let zc = zc_walk;
        let omega = (9.80665 / zc).sqrt();
        let com_base0 = {
            let b0 = pos_of(&poses[0]);
            let d = mv(&rz(-base_yaw), [com[0] - b0[0], com[1] - b0[1], 0.0]);
            [d[0], d[1]]
        };
        let base_tilt0 = mm(&rz(-base_yaw), &base_rot);
        let centers: Vec<[f64; 3]> = feet.iter().map(foot_world).collect();
        let gait = match kind {
            Kind::Biped => {
                let lateral = |c: [f64; 3]| mv(&tr(&heading), c)[1];
                let w0 = (lateral(centers[0]) - lateral(centers[1])).abs();
                let leg = (pos_of(&poses[0])[2] - ground).max(0.3);
                // Hip-roll range towards the other side (the smaller of the two limits: abduction is the larger).
                let adduction = model
                    .links()
                    .iter()
                    .enumerate()
                    .filter(|(i, _)| names[*i].contains("hip") && names[*i].contains("roll"))
                    .filter_map(|(_, l)| l.joint().limits())
                    .map(|lim| lim.lower().abs().min(lim.upper().abs()))
                    .fold(0.6_f64, f64::min);
                let cross_reach = 0.85 * (com[2] - ground) * adduction.sin();
                let landed = [
                    [centers[0][0], centers[0][1], base_yaw],
                    [centers[1][0], centers[1][1], base_yaw],
                ];
                Gait::Biped(Biped {
                    stance: [true, true],
                    w0,
                    t_ss: 0.20 + 0.20 * leg,
                    t_ds: 0.12,
                    swing_h: 0.04 + 0.04 * leg,
                    step_max: 0.30 * leg + 0.05,
                    step: None,
                    landed,
                    v_walk: 0.0,
                    v_over: 0.0,
                    cross_reach,
                    dock_steps: 0,
                    dock_for: None,
                    dock_wanted: false,
                    dock_shift: [0.0; 2],
                    dock_reached: None,
                })
            }
            Kind::Quadruped => {
                // Foot offsets about the centre of mass, not the base origin: the arm puts the quad-arm's centre of mass
                // 7.6 cm ahead of its base, and a foot pattern turned about the base swung the body round in an orbit
                // (0.7 m/s by the end of a 90° turn on the spot).
                let b = [com[0], com[1], 0.0];
                let nominal = core::array::from_fn(|j| {
                    let d = mv(&tr(&heading), sub([centers[j][0], centers[j][1], 0.0], b));
                    [d[0], d[1]]
                });
                Gait::Quad(Quad {
                    stance: [true; 4],
                    t_sw: 0.24,
                    swing_h: 0.07,
                    nominal,
                    step: None,
                    crawl: None,
                    crawl_tries: [0; 4],
                    crawl_yaw: None,
                    hold: [com[0], com[1]],
                    v_walk: 0.0,
                    v_over: 0.0,
                })
            }
        };
        // Knees are held bent (0.6 rad for a humanoid, 1.1 for the quadruped): the imported poses have them straight,
        // a kinematic singularity where the QP cannot tell flexing from hyperextending.
        // Flexion is the sign that carries the foot backward (along −x of the heading) when the knee turns.
        let mut q_nom = q.clone();
        {
            let bend = if kind == Kind::Biped { 0.6 } else { 1.1 };
            let back = |qq: &[f64], ws: &mut ArticulatedWorkspace, foot: usize, f: &Foot| -> R<f64> {
                let k = forward_kinematics_into(&model, base_state(), qq, &v, ws).map_err(err("FK"))?;
                let p = if let Some((sc, r)) = f.sphere {
                    let c = add(pos_of(&k.world_from_link[foot]), mv(&rot_of(&k.world_from_link[foot]), sc));
                    [c[0], c[1], c[2] - r]
                } else {
                    add(pos_of(&k.world_from_link[foot]), mv(&rot_of(&k.world_from_link[foot]), f.center))
                };
                Ok(mv(&tr(&heading), sub(p, pos_of(&k.world_from_link[0])))[0])
            };
            for (li, l) in model.links().iter().enumerate() {
                let is_knee = match kind {
                    Kind::Biped => names[li].contains("knee"),
                    Kind::Quadruped => names[li].contains("shank") && !knees_bent,
                };
                if let (true, Some(lim), Some(qa)) = (is_knee, l.joint().limits(), model.qpos_adr(li)) {
                    let f = match kind {
                        Kind::Biped => {
                            let side = if names[li].contains("left") { "left" } else { "right" };
                            feet.iter().find(|f| model.links()[f.link].name().contains(side))
                        }
                        Kind::Quadruped => feet.iter().find(|f| f.link == li),
                    };
                    let Some(f) = f else { continue };
                    let x0 = back(&q, &mut ws, f.link, f)?;
                    let mut qp = q.clone();
                    qp[qa] += 0.1;
                    let x1 = back(&qp, &mut ws, f.link, f)?;
                    let flex = if x1 < x0 { bend } else { -bend };
                    q_nom[qa] = f64::clamp(flex, lim.lower() + 0.05, lim.upper() - 0.05);
                }
            }
        }
        let nfeet = feet.len();
        let nhands = hands.len();
        let joint_names = world.joint_names(id)?;
        let mut joint_index = Vec::new();
        for (li, l) in model.links().iter().enumerate() {
            let (Some(d), Some(qa), true, Some(Some(name))) =
                (model.dof_adr(li), model.qpos_adr(li), l.joint().is_scalar(), joint_names.get(li))
            else {
                continue;
            };
            let (lo, hi, vmax) = l.joint().limits()
                .map_or((-f64::INFINITY, f64::INFINITY, 4.0), |lim| (lim.lower(), lim.upper(), lim.velocity()));
            joint_index.push((name.clone(), qa, d, lo, hi, (0.5 * vmax).min(2.0)));
        }
        let posture_cmd = vec![None; q.len()];
        let posture_ref = vec![None; q.len()];
        let free_swing = vec![None; q.len()];
        let posture_class = names.iter().map(|name| PostureClass::of(name, kind)).collect();
        Ok(Self {
            id: id.to_owned(),
            kind,
            model,
            ws,
            pattern,
            mass_sparse,
            nv,
            effort,
            actuated,
            sel,
            col,
            chain_cols,
            feet,
            qlim,
            hands,
            grip_dofs,
            hips,
            q_nom,
            posture_cmd,
            posture_ref,
            free_swing,
            joint_index,
            posture_class,
            mass,
            ground,
            zc,
            zc_walk,
            zc_stand,
            still_t: 0.0,
            com_base0,
            pelvis_rest: None,
            quad_rest: None,
            dock_rest: None,
            hold_pt: None,
            arm_rise0: None,
            arm_hold: None,
            planted_t: 0.0,
            yaw_left: 0.0,
            settled: false,
            omega,
            base_tilt0,
            yaw_ref: base_yaw,
            cmd: [0.0; 3],
            cmd_request: [0.0; 3],
            stance_target: None,
            hand: vec![None; nhands.max(1)],
            payload: vec![0.0; nhands.max(1)],
            gripper_closed: vec![false; nhands.max(1)],
            gait,
            qp: Vec::new(),
            last_size: (0, 0),
            pool: ArenaPool::new(ArenaConfig::default()),
            gate: CancelGate::new_clock_free(),
            telemetry: Telemetry { stance: vec![true; nfeet], foot_fz: vec![0.0; nfeet], ..Telemetry::default() },
            slip_ref: vec![None; nfeet],
            last_tau_max: 0.0,
            scratch: Scratch::default(),
            sensor: None,
            probe: None,
            #[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
            stance_kernel: None,
            foot_cop: Vec::new(),
            twist_box: true,
        })
    }

    /// Keep a humanoid's feet in the twist box while it walks forward (`true`, the default), or let them twist with
    /// their whole friction (`false`). The box is for a robot whose swing leg turns its loaded sole (`TWIST_MU`: the
    /// G1, which fell in 12 of 12 crossings onto a floor of 0.28 without it). Optimus's loaded feet planned 0.09 of
    /// their twist friction on average and 0.20 at the 95th percentile, within even that floor's, and it crosses that
    /// floor without the box (`tests/foot_shear.rs`); the kitchen page turns the box off for Optimus.
    pub fn set_twist_box(&mut self, on: bool) {
        self.twist_box = on;
    }

    /// Measure which tasks ask the feet for their shear (`true`), or stop (`false`, the default). Each period the QP is
    /// then solved once more for each [`TaskKind`], with that kind's rows asking for no acceleration of their own, in a
    /// workspace of its own; the planned foot forces go to [`Telemetry::foot_force_probe`]. The robot's motion is the
    /// same bit for bit either way.
    pub fn set_shear_probe(&mut self, on: bool) {
        self.probe = on.then(|| ShearProbe {
            size: (0, 0),
            qp: None,
            pool: ArenaPool::new(ArenaConfig::default()),
            gate: CancelGate::new_clock_free(),
            lin: Vec::new(),
            lo: Vec::new(),
            hi: Vec::new(),
            nz: Vec::new(),
        });
        self.telemetry.foot_force_probe.clear();
    }

    /// Base twist command: forward and lateral speed [m/s] in the robot's heading frame, yaw rate [rad/s].
    /// Read the robot's state through noise and delay ([`Sensing`]) from the next period on, or exactly (`None`). While
    /// sensing is on, the controller computes its robot's kinematics, mass matrix and bias forces itself, from the state it
    /// senses, rather than taking the world's (which are of the true state): its centre of mass, feet and capture point
    /// all see what it senses.
    pub fn set_sensing(&mut self, sensing: Option<Sensing>) {
        let robot = self.id.bytes().fold(0xcbf2_9ce4_8422_2325u64, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
        let mut vmax = vec![f64::INFINITY; self.nv];
        for (li, l) in self.model.links().iter().enumerate() {
            if let (Some(d), true, Some(lim)) = (self.model.dof_adr(li), l.joint().is_scalar(), l.joint().limits()) {
                vmax[d] = lim.velocity();
            }
        }
        self.sensor = sensing.map(|cfg| Sensor {
            cfg, robot, period: 0, state: None, feet: None, tmp: Vec::new(), read: Vec::new(), vmax,
        });
    }

    /// Its sensing settings, if any.
    #[must_use]
    pub fn sensing(&self) -> Option<Sensing> {
        self.sensor.as_ref().map(|s| s.cfg)
    }

    pub fn set_base_command(&mut self, vx: f64, vy: f64, wz: f64) {
        self.cmd_request = [vx, vy, wz].map(|c| if c.is_finite() { c } else { 0.0 });
    }

    /// The base twist this controller is shown to follow (tests/control.rs walks 3 m at 0.3 m/s and turns 90° at
    /// 0.5 rad/s, the quadruped 0.6 on the spot, and walks curves combining them; the quadruped follows 0.5 rad/s and turns
    /// more slowly, since a full-rate reversal on the trot slipped its feet 69 mm and dropped it): forward, backward and sideways speed [m/s],
    /// yaw rate [rad/s], and how fast the followed command may change (m/s², rad/s²). A request outside it is
    /// saturated, forward speed gives way to turning (half of it at the full yaw rate), a quadruped's forward and
    /// sideways speeds share an ellipse within those limits, and every change is slewed.
    #[must_use]
    pub fn envelope(&self) -> ([f64; 4], [f64; 2]) {
        match self.kind {
            Kind::Biped => ([0.3, 0.15, 0.1, 0.5], [0.4, 1.0]),
            Kind::Quadruped => ([0.3, 0.15, 0.1, 0.5], [0.4, 0.8]),
        }
    }

    /// Stand at a place: the middle of the feet at (x, y) [m], heading `yaw` [rad]; `None` returns to following the base
    /// command. A quadruped steps each diagonal pair onto footholds laid out about it (its stance, centred there and
    /// turned to the heading) until every foot is within 12 mm of its own, then stands; a biped steps each foot onto
    /// its own foothold, half its stance width to its side, one weight-shifted step at a time, until both are within
    /// 6 mm (at most six steps a place). A velocity command still takes precedence.
    pub fn set_stance_target(&mut self, target: Option<[f64; 3]>) {
        self.stance_target = target.filter(|t| t.iter().all(|x| x.is_finite()));
    }

    /// The base twist the gait follows now (the request after the envelope and slew).
    #[must_use]
    pub fn base_command(&self) -> [f64; 3] {
        self.cmd
    }

    /// Move the followed command one control period toward the saturated request.
    fn follow_request(&mut self, dt: f64) {
        let ([fwd, back, side, yaw], [acc, alpha]) = self.envelope();
        let [rx, ry, rw] = self.cmd_request;
        let w = rw.clamp(-yaw, yaw);
        let fwd_turning = fwd * (1.0 - 0.5 * w.abs() / yaw);
        let mut want = [rx.clamp(-back, fwd_turning), ry.clamp(-side, side), w];
        // A trotting quadruped's feet carry its forward and sideways speeds together, so the two share one ellipse.
        // Held in the box's corner (full speed ahead and aside, turning) with its arm folded over its back, the arm-dog
        // fell 5.2 s in; carrying the stock base (0.4 or 0.6 kg, its weight in the world as well as in the controller)
        // at 0.3 m/s ahead and 0.1 aside, its body sped off along a diagonal of its feet, to 0.9 m/s, and it fell 3 s in.
        if self.kind == Kind::Quadruped {
            let e = (want[0] / if want[0] >= 0.0 { fwd_turning } else { back }).hypot(want[1] / side);
            if e > 1.0 {
                want[0] /= e;
                want[1] /= e;
            }
        }
        for (k, limit) in [acc * dt, acc * dt, alpha * dt].into_iter().enumerate() {
            let step = (want[k] - self.cmd[k]).clamp(-limit, limit);
            self.cmd[k] = if (self.cmd[k] + step - want[k]).abs() < 1e-12 { want[k] } else { self.cmd[k] + step };
        }
    }

    /// A hand target (`side` 0 = left or the only arm), or none.
    pub fn set_hand_target(&mut self, side: usize, target: Option<HandTarget>) -> R<()> {
        let slot = self.hand.get_mut(side).ok_or_else(|| WorldError(format!("{} has no hand {side}", self.id)))?;
        *slot = target;
        Ok(())
    }

    /// Command named joints to angles [rad] (`NaN` hands a joint back to its nominal posture). The angles are clamped to
    /// the joints' limits and tracked by a stiff posture task in the QP, so the arm gets there with the robot's own
    /// torques, inertia and contacts. Leg joints are the gait's and are refused, as are names the robot does not have.
    pub fn set_joint_posture(&mut self, names: &[&str], q: &[f64]) -> R<()> {
        if names.len() != q.len() {
            return Err(WorldError(format!("{}: {} joint names for {} angles", self.id, names.len(), q.len())));
        }
        for (&name, &angle) in names.iter().zip(q) {
            let &(_, qa, d, lo, hi, _) = self
                .joint_index
                .iter()
                .find(|j| j.0 == name)
                .ok_or_else(|| WorldError(format!("{} has no joint {name}", self.id)))?;
            if self.feet_dofs().contains(&d) {
                return Err(WorldError(format!("{}: {name} carries a foot; the gait drives it", self.id)));
            }
            self.posture_cmd[qa] = if angle.is_nan() { None } else { Some(angle.clamp(lo, hi)) };
        }
        Ok(())
    }

    /// Dofs on the path from the base to any foot.
    fn feet_dofs(&self) -> Vec<usize> {
        let mut out = Vec::new();
        for f in &self.feet {
            let mut li = Some(f.link);
            while let Some(l) = li {
                if let Some(d) = self.model.dof_adr(l) {
                    if d >= 6 {
                        out.push(d);
                    }
                }
                li = self.model.links()[l].parent();
            }
        }
        out
    }

    /// Close (`true`) or open a hand's fingers or the jaw.
    pub fn set_gripper(&mut self, side: usize, closed: bool) {
        if let Some(g) = self.gripper_closed.get_mut(side) {
            *g = closed;
        }
    }

    /// A load held in a hand [kg]: its weight joins the dynamics the controller plans with.
    pub fn set_payload(&mut self, side: usize, mass: f64) {
        if let Some(p) = self.payload.get_mut(side) {
            *p = mass.max(0.0);
        }
    }

    /// Name of hand `side`'s link (for grasp welds).
    #[must_use]
    pub fn hand_link_name(&self, side: usize) -> Option<String> {
        self.hands.get(side).map(|&l| self.model.links()[l].name().to_owned())
    }

    /// World position of hand `side`'s link origin now.
    pub fn hand_position(&mut self, world: &mut World, side: usize) -> R<[f64; 3]> {
        let (q, v) = world.owner_state(&self.id)?;
        let kin = forward_kinematics_into(&self.model, base_state(), &q, &v, &mut self.ws).map_err(err("FK"))?;
        let l = *self.hands.get(side).ok_or_else(|| WorldError("no such hand".into()))?;
        Ok(pos_of(&kin.world_from_link[l]))
    }

    /// The rows `e_k · J(link, p)` along the world's three axes: [`World::point_jacobian`] (scale 1, `u` each axis)
    /// into three rows of zeros, from the period's frames and from one walk up the chain. Each joint's term (a unit
    /// vector, or an axis crossed with the lever arm) is computed once and dotted with each axis, so each row receives
    /// exactly the sums `point_jacobian` would add along its axis, in the same order; and the frames hold exactly what
    /// it converts each pose to on every visit.
    fn rows_point(&self, rows: &mut Rows, frames: &[Frame], link: usize, p: [f64; 3]) -> [Vec<f64>; 3] {
        let mut acc: [Vec<f64>; 3] = core::array::from_fn(|_| rows.zeroed(self.nv));
        let model = &self.model;
        let mut cursor = Some(link);
        while let Some(a) = cursor {
            let l = &model.links()[a];
            if let Some(d) = model.dof_adr(a) {
                let (m, o) = &frames[a];
                let r = sub(p, *o);
                let col = |c: usize| [m[c], m[3 + c], m[6 + c]];
                match l.joint().kind() {
                    JointKind::Free => {
                        for c in 0..3 {
                            let mut e = [0.0; 3];
                            e[c] = 1.0;
                            add_axes(&mut acc, d + c, e);
                            add_axes(&mut acc, d + 3 + c, cross(col(c), r));
                        }
                    }
                    JointKind::Ball => {
                        for c in 0..3 {
                            add_axes(&mut acc, d + c, cross(col(c), r));
                        }
                    }
                    JointKind::Revolute => {
                        let s = l.joint().motion_subspace().angular;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        add_axes(&mut acc, d, cross(ax, r));
                    }
                    JointKind::Prismatic => {
                        let s = l.joint().motion_subspace().linear;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        add_axes(&mut acc, d, ax);
                    }
                    _ => {}
                }
            }
            cursor = l.parent();
        }
        acc
    }

    /// The rows `e_k · Jω(link)` along the world's three axes: [`World::angular_jacobian`] (scale 1, `u` each axis),
    /// from the period's frames and one walk up the chain, as [`Self::rows_point`].
    fn rows_angular(&self, rows: &mut Rows, frames: &[Frame], link: usize) -> [Vec<f64>; 3] {
        let mut acc: [Vec<f64>; 3] = core::array::from_fn(|_| rows.zeroed(self.nv));
        let model = &self.model;
        let mut cursor = Some(link);
        while let Some(a) = cursor {
            let l = &model.links()[a];
            if let Some(d) = model.dof_adr(a) {
                let m = &frames[a].0;
                let col = |c: usize| [m[c], m[3 + c], m[6 + c]];
                match l.joint().kind() {
                    JointKind::Free => {
                        for c in 0..3 {
                            add_axes(&mut acc, d + 3 + c, col(c));
                        }
                    }
                    JointKind::Ball => {
                        for c in 0..3 {
                            add_axes(&mut acc, d + c, col(c));
                        }
                    }
                    JointKind::Revolute => {
                        let s = l.joint().motion_subspace().angular;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        add_axes(&mut acc, d, ax);
                    }
                    _ => {}
                }
            }
            cursor = l.parent();
        }
        acc
    }

    /// One control period: read the robot, plan, solve the QP, and send torques and servo targets to the world.
    #[allow(clippy::too_many_lines)]
    pub fn update(&mut self, world: &mut World, dt: f64) -> R<()> {
        #[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
        if let Some(kernel) = self.stance_kernel.as_mut() {
            kernel.begin_tick();
        }
        self.follow_request(dt);
        // The period's buffers, taken out of `self` so that they can be filled while `self` is borrowed, and put back
        // at the end (a period that fails drops them; the next one starts afresh).
        let mut sc = std::mem::take(&mut self.scratch);
        sc.recycle();
        world.owner_state_into(&self.id, &mut sc.q, &mut sc.v)?;
        self.telemetry.tau_real_max_ratio = 0.0;
        self.telemetry.tau_real_over.clear();
        if let Some(rb) = world.last_torques(&self.id) {
            for (k, &d) in rb.dof.iter().enumerate() {
                if rb.effort[k] > 0.0 {
                    let ratio = rb.tau[k].abs() / rb.effort[k];
                    self.telemetry.tau_real_max_ratio = self.telemetry.tau_real_max_ratio.max(ratio);
                    if ratio > 1.0 {
                        self.telemetry.tau_real_over.push(d);
                    }
                }
            }
        }
        // Sensing: the state as it was `delay_s` ago, with noise.
        if let Some(sn) = self.sensor.as_mut() {
            let (nq, cfg, now) = (sc.q.len(), sn.cfg, world.time());
            sn.tmp.clear();
            sn.tmp.extend_from_slice(&sc.q);
            sn.tmp.extend_from_slice(&sc.v);
            let mut joined = std::mem::take(&mut sn.tmp);
            Sensor::delayed(&mut sn.state, cfg.delay_s, dt, now, &mut joined, &mut sn.read)?;
            sc.q.copy_from_slice(&joined[..nq]);
            sc.v.copy_from_slice(&joined[nq..]);
            sn.tmp = joined;
            // Channels: 0 joint angles (after the root's 7 coordinates), 1 base linear velocity, 2 base angular velocity,
            // 3 joint velocities, 4 foot loads (below).
            let draw = |channel: u64, k: usize| sensed_normal(cfg.seed, sn.robot, sn.period, channel, k as u64);
            if cfg.sigma_q > 0.0 {
                for (k, x) in sc.q.iter_mut().enumerate().skip(7) {
                    *x += cfg.sigma_q * draw(0, k);
                }
            }
            for k in 0..sc.v.len() {
                let (channel, sigma) = match k {
                    0..3 => (1, cfg.sigma_v),
                    3..6 => (2, cfg.sigma_w),
                    _ => (3, cfg.sigma_qd),
                };
                if sigma > 0.0 {
                    sc.v[k] = (sc.v[k] + sigma * draw(channel, k)).clamp(-sn.vmax[k], sn.vmax[k]);
                }
            }
        }
        let (q, v) = (&sc.q, &sc.v);
        let nv = self.nv;
        let gravity = world.gravity();
        // Both inverse dynamics calls below take a zero joint acceleration and no external wrenches.
        let zeros: &[f64] = refill(&mut sc.zeros, 0.0, nv);
        let ext: &[Wrench] = refill(&mut sc.ext, Wrench::default(), self.model.link_count());
        // The robot's kinematics, mass matrix and bias forces `h` at this state: its part of the world's own, which the
        // world's next substep computes for the whole forest anyway, bit for bit what this controller's model of the
        // robot gives (`World::owner_dynamics_into`). Should the world refuse them (a state its next substep refuses
        // too), the controller computes them itself, and fails or not as it always did.
        // The world gives the link frames too, lowered from the same poses (`rot_of`, `pos_of` would give the same).
        if self.sensor.is_some()
            || world.owner_dynamics_into(&self.id, &mut sc.receipts.kin, &mut sc.frames, &mut sc.h, &mut sc.m).is_err()
        {
            {
                let kin = forward_kinematics_into(&self.model, base_state(), q, v, &mut self.ws).map_err(err("FK"))?;
                copy_into(&mut sc.receipts.kin.world_from_link, kin.world_from_link);
                copy_into(&mut sc.receipts.kin.body_twist, kin.body_twist);
            }
            sc.frames.clear();
            sc.frames.extend(sc.receipts.kin.world_from_link.iter().map(|p| (rot_of(p), pos_of(p))));
            crba_into(&self.model, q, &mut self.ws, &mut self.mass_sparse).map_err(err("CRBA"))?;
            let m = refill(&mut sc.m, 0.0, nv * nv);
            let vals = self.mass_sparse.values();
            for (i, (&start, &count)) in self.pattern.row_adr().iter().zip(self.pattern.row_nnz()).enumerate() {
                for a in start..start + count {
                    let j = self.pattern.col_ind()[a];
                    m[i * nv + j] = vals[a];
                    m[j * nv + i] = vals[a];
                }
            }
            let id = inverse_dynamics_into(&self.model, base_state(), q, v, zeros,
                Vec3::new(gravity[0], gravity[1], gravity[2]), ext, &mut self.ws)
                .map_err(err("RNEA"))?;
            copy_into(&mut sc.h, id.generalized_force);
        }
        let frames = &sc.frames;
        let m = &sc.m;
        let h = &mut sc.h;
        let world_point = |li: usize, p: [f64; 3]| add(frames[li].1, mv(&frames[li].0, p));
        // Payloads in hands: their weight acts at the hand.
        for (side, &pm) in self.payload.iter().enumerate() {
            if pm > 0.0 {
                if let Some(&hl) = self.hands.get(side) {
                    let p = frames[hl].1;
                    for (k, row) in self.rows_point(&mut sc.rows, frames, hl, p).into_iter().enumerate() {
                        for d in 0..nv {
                            h[d] -= row[d] * pm * gravity[k];
                        }
                        sc.rows.give(row);
                    }
                }
            }
        }
        // Centre of mass, and its Jacobian from the mass matrix: the root's linear velocity coordinates are world
        // translations, so its rows of `M v` are the robot's linear momentum and `J_com = M[0..3, :] / m`.
        let mut com = [0.0; 3];
        for (li, l) in self.model.links().iter().enumerate() {
            let c = l.inertia().center_of_mass();
            com = add(com, scale(world_point(li, [c.x, c.y, c.z]), l.inertia().mass() / self.mass));
        }
        // How far an arm the task layer holds (the links its commanded joints carry) has raised the centre of mass since
        // it was first held: a working humanoid stands its body, not its arm, at the height it is asked for.
        let arm_lift = {
            let links = self.model.links();
            let carried = refill(&mut sc.carried, false, links.len());
            let (mut ma, mut za) = (0.0, 0.0);
            for (li, l) in links.iter().enumerate() {
                let own = self.model.qpos_adr(li).is_some_and(|qa| self.posture_cmd.get(qa).is_some_and(Option::is_some));
                carried[li] = own || l.parent().is_some_and(|pa| pa < li && carried[pa]);
                if carried[li] {
                    let c = l.inertia().center_of_mass();
                    ma += l.inertia().mass();
                    za += l.inertia().mass() * world_point(li, [c.x, c.y, c.z])[2];
                }
            }
            if ma > 0.0 {
                let above = za / ma - frames[0].1[2];
                let r0 = *self.arm_rise0.get_or_insert((ma, above));
                if (r0.0 - ma).abs() > 1e-9 {
                    self.arm_rise0 = Some((ma, above));
                    0.0
                } else {
                    ma / self.mass * (above - r0.1)
                }
            } else {
                self.arm_rise0 = None;
                0.0
            }
        };
        let jcom = &mut sc.jcom;
        for (k, row) in jcom.iter_mut().enumerate() {
            row.clear();
            row.extend(m[k * nv..(k + 1) * nv].iter().map(|x| x / self.mass));
        }
        let jv = |row: &[f64]| row.iter().zip(v).map(|(a, b)| a * b).sum::<f64>();
        let com_vel = [jv(&jcom[0]), jv(&jcom[1]), jv(&jcom[2])];
        // Velocity-product accelerations (`J̇ v`): FrankenSim's RNEA at zero joint acceleration and zero gravity. Its
        // root linear force is the rate of linear momentum, so `J̇_com v` is that over the mass; feet, hands and the
        // base go through `fs-mbd`'s point-motion map. Task rows ask `J q̈ = a − J̇ v`.
        let zero = Vec3::new(0.0, 0.0, 0.0);
        {
            let id = inverse_dynamics_into(&self.model, base_state(), q, v, zeros, zero, ext, &mut self.ws)
                .map_err(err("RNEA"))?;
            copy_into(&mut sc.receipts.id0.generalized_force, id.generalized_force);
            copy_into(&mut sc.receipts.id0.body_acceleration, id.body_acceleration);
        }
        let (kin, id0) = (&sc.receipts.kin, &sc.receipts.id0);
        let jdot_com: [f64; 3] = core::array::from_fn(|k| id0.generalized_force[k] / self.mass);
        {
            let want = refill(&mut sc.want, false, self.model.link_count());
            want[0] = true;
            for f in &self.feet {
                want[f.link] = true;
            }
            for &h in &self.hands {
                want[h] = true;
            }
            sc.motion.clear();
            sc.motion.extend(want.iter()
                .enumerate()
                .map(|(l, &w)| if w { id0.prepare_point_motion(kin, l, zero).ok() } else { None }));
        }
        let motion = &sc.motion;
        let vv = |a: Vec3| [a.x, a.y, a.z];
        let bias_lin = |link: usize, p_world: [f64; 3]| -> [f64; 3] {
            // The point in link coordinates.
            let local = mv(&tr(&frames[link].0), sub(p_world, frames[link].1));
            motion[link]
                .and_then(|m| m.point_motion(Vec3::new(local[0], local[1], local[2])).ok())
                .map_or([0.0; 3], |m| vv(m.point_acceleration_world))
        };
        let bias_ang = |link: usize| -> [f64; 3] {
            motion[link]
                .and_then(|m| m.point_motion(zero).ok())
                .map_or([0.0; 3], |m| vv(m.angular_acceleration_world))
        };
        // Contact force on each foot from the world's last step.
        world.link_contact_forces_into(&mut sc.forces)?;
        let forces = &sc.forces;
        let range = world.owner_links(&self.id)?;
        self.telemetry.force_world = forces[range.clone()].iter().fold([0.0; 3], |a, f| add(a, *f));
        sc.foot_fz.clear();
        sc.foot_fz.extend(self.feet.iter().map(|f| forces[range.start + f.link][2]));
        if let Some(sn) = self.sensor.as_mut() {
            let (cfg, now) = (sn.cfg, world.time());
            Sensor::delayed(&mut sn.feet, cfg.delay_s, dt, now, &mut sc.foot_fz, &mut sn.read)?;
            if cfg.sigma_f > 0.0 {
                for (k, fz) in sc.foot_fz.iter_mut().enumerate() {
                    *fz += cfg.sigma_f * sensed_normal(cfg.seed, sn.robot, sn.period, 4, k as u64);
                }
            }
            sn.period += 1;
        }
        let foot_fz = &sc.foot_fz;
        let base_rot = frames[0].0;
        let base_pos = frames[0].1;
        let base_yaw = yaw_of(&base_rot);
        let heading = rz(base_yaw);
        let moving = self.cmd.iter().any(|c| c.abs() > 1e-6);
        // A load held in a hand is part of the body the feet balance: its mass (a point at the hand) joins the centre of
        // mass, its Jacobian and `J̇ v`, and the weight the feet carry.
        let m_load: f64 = self.payload.iter().sum();
        let m_total = self.mass + m_load;
        // (The centre of mass's Jacobian is reworked in place.)
        let (com, com_vel, jdot_com) = if m_load > 0.0 {
            let mut c = scale(com, self.mass);
            jcom.iter_mut().flatten().for_each(|x| *x *= self.mass);
            let mut jd = scale(jdot_com, self.mass);
            for (side, &pm) in self.payload.iter().enumerate() {
                let Some(&hl) = self.hands.get(side) else { continue };
                if pm <= 0.0 {
                    continue;
                }
                let ph = frames[hl].1;
                c = add(c, scale(ph, pm));
                for (jk, row) in jcom.iter_mut().zip(self.rows_point(&mut sc.rows, frames, hl, ph)) {
                    for d in 0..nv {
                        jk[d] += pm * row[d];
                    }
                    sc.rows.give(row);
                }
                jd = add(jd, scale(bias_lin(hl, ph), pm));
            }
            jcom.iter_mut().flatten().for_each(|x| *x /= m_total);
            let cv = [jv(&jcom[0]), jv(&jcom[1]), jv(&jcom[2])];
            (scale(c, 1.0 / m_total), cv, scale(jd, 1.0 / m_total))
        } else {
            (com, com_vel, jdot_com)
        };
        let mg = m_total * gravity[2].abs();

        let tasks = &mut sc.tasks;
        let contact_links = &mut sc.contact_links;
        contact_links.clear();
        // Rise to stand at a place to stand, sink to walk: standing height once the robot has stood still on its place
        // (a stance target, every foot on its foothold) for 0.4 s, walking height otherwise. Rising at every pause of a
        // walk, and sinking again before the next step, unsettled Optimus at a cooler and it fell. The DCM's natural
        // frequency follows the height.
        let stepping = match &self.gait {
            Gait::Biped(g) => g.step.is_some() || g.dock_wanted,
            Gait::Quad(g) => g.step.is_some() || g.crawl.is_some(),
        };
        self.still_t = if moving || stepping || self.stance_target.is_none() { 0.0 } else { self.still_t + dt };
        self.planted_t = if moving || stepping { 0.0 } else { self.planted_t + dt };
        if moving || stepping {
            // Feet that move take the pelvis's place with them.
            self.arm_hold = None;
        }
        if !moving && !stepping && self.posture_cmd.iter().all(Option::is_none) {
            let d = mv(&tr(&rz(base_yaw)), [com[0] - base_pos[0], com[1] - base_pos[1], 0.0]);
            let k = (dt / 0.2).min(1.0);
            self.com_base0 = [self.com_base0[0] + k * (d[0] - self.com_base0[0]), self.com_base0[1] + k * (d[1] - self.com_base0[1])];
        }
        let zc_target = if self.still_t < 0.4 { self.zc_walk } else { self.zc_stand };
        self.zc += (zc_target - self.zc).clamp(-0.2 * dt, 0.2 * dt);
        self.omega = (9.80665 / self.zc).sqrt();
        let omega = self.omega;
        let foot_world = |f: &Foot| -> [f64; 3] {
            if let Some((sc, r)) = f.sphere {
                let c = world_point(f.link, sc);
                [c[0], c[1], c[2] - r]
            } else {
                world_point(f.link, f.center)
            }
        };
        sc.feet_centers.clear();
        sc.feet_centers.extend(self.feet.iter().map(foot_world));
        let feet_centers = &sc.feet_centers;
        let foot_yaw = |i: usize| -> f64 {
            let f = &self.feet[i];
            f.yaw0 + yaw_of(&mm(&frames[f.link].0, &tr(&f.rot0)))
        };
        // Fixed while the robot has a place to stand: taken as it changed (the fallback follows the centre of mass
        // between crawls), it moved the arm-dog's footholds after each crawl, and it crawled at its dock for 30 s.
        if self.stance_target.is_none() {
            self.dock_rest = None;
        }
        let now_rest = self.rest_offset();
        let rest_off = match self.stance_target {
            Some(_) => *self.dock_rest.get_or_insert(now_rest),
            None => now_rest,
        };
        let swing_tasks = &mut sc.swing_tasks;
        swing_tasks.clear();
        let com_acc: [f64; 3];
        // Where a robot standing on all its feet holds its base while an arm works (below): x, y, and for the arm-dog z.
        let mut pelvis_hold: Option<[f64; 3]> = None;
        let plan_out = &mut sc.plan;
        plan_out.clear();
        sc.stance.clear();
        let (dcm_out, dcm_ref_out, vrp_out): ([f64; 2], [f64; 2], [f64; 2]);
        let mut steps_taken = 0usize;
        // The commanded turn waits while the arm-dog sets down a crawl foot or comes to rest before trotting: turning
        // on three feet, it slewed its centre of mass sideways at 0.44 m/s.
        let mut turn_held = false;

        match &mut self.gait {
            Gait::Biped(g) => {
                let t_step = g.t_ss + g.t_ds;
                let xi = [com[0] + com_vel[0] / omega, com[1] + com_vel[1] / omega];
                let measured = |i: usize| [feet_centers[i][0], feet_centers[i][1], foot_yaw(i)];
                let cmd = self.cmd;
                let w0 = g.w0;
                let step_max = g.step_max;
                let v_fwd = mv(&tr(&heading), com_vel)[0];
                g.v_walk += (dt / 0.8).min(1.0) * (if moving { v_fwd } else { 0.0 } - g.v_walk);
                // Integral of the overspeed (never of underspeed, so starting off winds nothing up).
                // (Only while a forward speed is commanded: `signum` of 0 is 1, and turning on the spot then backed
                // the robot away as if it were too fast.)
                // Overspeed is measured along the commanded direction, so walking backward is regulated the same way
                // (measured the plain way, a robot drifting forward under a backward command read as underspeed and
                // its correction pushed it further forward).
                let forward = cmd[0].abs() > 1e-6;
                g.v_over = if forward { (g.v_over + dt * (g.v_walk - cmd[0]) * cmd[0].signum()).clamp(0.0, 0.3) } else { 0.0 };
                let (v_walk, v_over) = (g.v_walk, g.v_over);
                let plan = |stance: [f64; 3], side: f64, moving: bool| -> [f64; 3] {
                    if moving {
                        let dyaw = (cmd[2] * t_step).clamp(-0.35, 0.35);
                        let ym = stance[2] + 0.5 * dyaw;
                        // Step length for the commanded speed less any measured overspeed and its integral (walking
                        // speed filtered over 0.8 s; never more than commanded, so starting off is not rushed):
                        // without that feedback the G1 walked 15 % fast, its DCM running a little ahead every step
                        // and each foothold lengthened to catch it; with the excess alone, still 7–8 % fast.
                        let v_plan = if forward {
                            cmd[0] - (((v_walk - cmd[0]) * cmd[0].signum()).max(0.0) + v_over) * cmd[0].signum()
                        } else {
                            cmd[0]
                        };
                        let fx = (v_plan * t_step).clamp(-0.5 * step_max, step_max);
                        let fy = (cmd[1] * t_step).clamp(-0.5 * step_max, 0.5 * step_max);
                        let mut lat = side * w0 + fy;
                        if side * lat < 0.75 * w0 {
                            lat = side * 0.75 * w0;
                        }
                        let d = mv(&rz(ym), [fx, lat, 0.0]);
                        [stance[0] + d[0], stance[1] + d[1], stance[2] + dyaw]
                    } else {
                        let d = mv(&rz(stance[2]), [0.0, side * w0, 0.0]);
                        [stance[0] + d[0], stance[1] + d[1], stance[2]]
                    }
                };
                let side_of = |i: usize| if i == 0 { 1.0 } else { -1.0 };
                // A place to stand, when no velocity is commanded: each foot's own foothold, half the stance width to
                // its side of the place, at the place's heading. A foot more than 6 mm or 0.03 rad off its own is
                // stepped onto it, one weight-shifted step at a time (the farther foot first), up to six steps a place:
                // walking stops wherever its last step lands, 1-2 cm from a dock, and a meal dock wants 8 mm.
                if g.dock_for != self.stance_target {
                    g.dock_for = self.stance_target;
                    g.dock_steps = 0;
                }
                // A walk takes the feet off the place they reached, and so does a place given more than the docking
                // tolerance away from it. (A place within it is the same one, to this resolution: the meal moves a
                // working robot's place by a few millimetres as it measures it. It is compared with the place the feet
                // reached, not with the last one given, so small moves do not add up.)
                g.dock_reached = g.dock_reached.filter(|r| {
                    !moving && self.stance_target.is_some_and(|t| {
                        (r[0] - t[0]).hypot(r[1] - t[1]) <= 0.006 && wrap(r[2] - t[2]).abs() <= 0.03
                    })
                });
                let dock: Option<[[f64; 3]; 2]> = if moving || g.dock_steps >= 6 {
                    None
                } else {
                    self.stance_target.map(|[x, y, yaw]| {
                        // The place is where the pelvis is to stand; the feet stand about it, back by its rest offset.
                        let o = mv(&rz(yaw), [rest_off[0], rest_off[1], 0.0]);
                        let (x, y) = (x - o[0], y - o[1]);
                        core::array::from_fn(|i| {
                            let d = mv(&rz(yaw), [0.0, side_of(i) * 0.5 * w0, 0.0]);
                            [x + d[0], y + d[1], yaw]
                        })
                    })
                };
                // The body turns to the place's heading as the feet do.
                if let (Some(_), Some([_, _, yaw])) = (dock, self.stance_target) {
                    self.yaw_ref = wrap(self.yaw_ref + wrap(yaw - self.yaw_ref).clamp(-0.4 * dt, 0.4 * dt));
                }
                // Once the feet have reached the place, and while an arm works on it, a foot is off its foothold only past
                // 2 cm or 0.15 rad: a reaching arm creeps a planted foot a few millimetres and twists it a few degrees
                // (Optimus's swinging out to the cold shelf, 0.06 rad), and re-docking for it sank Optimus to walking
                // height and stepped it about with its hand at the shelf's bar. Until then, and again once a foot has gone
                // that far off, the place is docked to 6 mm and 0.03 rad whatever the arms do: accepted within 2 cm while
                // carrying the produce tray, Optimus stood wherever its first two docking steps landed, 2.7 mm from its
                // place in one step order and 10.9 mm in another (a slightly different planted-foot slip during the
                // tray's settle was enough to swap them).
                let off_by = |i: usize, f: &[[f64; 3]; 2], tol_d: f64, tol_yaw: f64| -> f64 {
                    let m = measured(i);
                    let d = (m[0] - f[i][0]).hypot(m[1] - f[i][1]);
                    if d > tol_d || wrap(m[2] - f[i][2]).abs() > tol_yaw { d.max(1e-3) } else { 0.0 }
                };
                let arm_on = self.posture_cmd.iter().any(Option::is_some);
                if let (Some(f), None) = (&dock, &g.step) {
                    let within = |d: f64, yaw: f64| off_by(0, f, d, yaw) == 0.0 && off_by(1, f, d, yaw) == 0.0;
                    if within(0.006, 0.03) {
                        g.dock_reached = self.stance_target;
                    } else if !(arm_on && within(0.02, 0.15)) {
                        g.dock_reached = None;
                    }
                }
                let (tol_d, tol_yaw) = if arm_on && g.dock_reached.is_some() { (0.02, 0.15) } else { (0.006, 0.03) };
                let dock_off = |i: usize| -> f64 { dock.map_or(0.0, |f| off_by(i, &f, tol_d, tol_yaw)) };
                // Support polygon of the planned stance points (into `hull`, from `pts`).
                let support = |stance: [bool; 2], pts: &mut Vec<[f64; 2]>, hull: &mut Vec<[f64; 2]>| {
                    pts.clear();
                    for i in 0..2 {
                        if stance[i] {
                            for p in &self.feet[i].points {
                                let w = world_point(self.feet[i].link, *p);
                                pts.push([w[0], w[1]]);
                            }
                        }
                    }
                    hull2_into(pts, hull);
                };
                // The catch step's foothold, `t_left` seconds before touchdown: where the DCM will be by then, with the
                // VRP held at the point of the stance sole nearest it, plus 2 cm so it lands inside the new sole; no
                // further across than the swinging hip's adduction allows; and, when the swinging foot crosses the
                // stance foot's line, ahead of the stance foot's toe by 4 cm so the feet do not meet.
                let cross_reach = g.cross_reach;
                let catch_target = |stance_i: usize, swing_i: usize, t_left: f64| -> [f64; 3] {
                    let fs = &self.feet[stance_i];
                    let pts: Vec<[f64; 2]> =
                        fs.points.iter().map(|p| world_point(fs.link, *p)).map(|w| [w[0], w[1]]).collect();
                    let (e, _) = clamp_to_polygon(xi, &hull2(pts), 0.01);
                    let k = (omega * t_left.max(0.0)).exp();
                    let xi_t = [e[0] + k * (xi[0] - e[0]), e[1] + k * (xi[1] - e[1])];
                    let rs = feet_centers[stance_i];
                    let d = mv(&tr(&heading), [xi_t[0] - rs[0], xi_t[1] - rs[1], 0.0]);
                    let dir = if d[1] >= 0.0 { 1.0 } else { -1.0 };
                    let sw = mv(&tr(&heading), sub(feet_centers[swing_i], rs));
                    let limit = sw[1] + dir * cross_reach;
                    let ly = if dir > 0.0 { (d[1] + 0.02).min(limit) } else { (d[1] - 0.02).max(limit) };
                    let mut lx = d[0];
                    let fw = &self.feet[swing_i];
                    // Crossing the stance foot's line (or landing within a sole's width of it): pass it, and land, on
                    // the side the swinging foot is already on (ahead or behind), its sole clear of the other by 4 cm.
                    let crossing = ly * sw[1] < 0.0 || ly.abs() < fs.half_width + fw.half_width + 0.02;
                    if crossing {
                        let clear = fs.half_length + 0.01;
                        lx = if sw[0] >= 0.0 { lx.max(clear) } else { lx.min(-clear) };
                    }
                    let lx = lx.clamp(-step_max, step_max);
                    let w = mv(&heading, [lx, ly, 0.0]);
                    [rs[0] + w[0], rs[1] + w[1], measured(swing_i)[2]]
                };
                // Stand → step: a command, or a DCM outside the support (a push).
                if g.step.is_none() {
                    support([true, true], &mut sc.pts, &mut sc.hull);
                    let (_, out) = clamp_to_polygon(xi, &sc.hull, 0.0);
                    // Only from a settled stand: the DCM within 3 cm of the middle of the feet and the centre of mass
                    // under 5 cm/s. Docking straight off a walk, still drifting 7 cm/s sideways, the first docking
                    // step's weight shift ran the DCM out of the support and the robot caught itself 34 cm away.
                    // (The DCM's place at rest: the middle of the feet, moved by where the arms carry the centre of mass.)
                    let mid_feet = [(feet_centers[0][0] + feet_centers[1][0]) * 0.5, (feet_centers[0][1] + feet_centers[1][1]) * 0.5];
                    let rest0 = mv(&rz(base_yaw), [self.com_base0[0], self.com_base0[1], 0.0]);
                    let at_rest = [mid_feet[0] + com[0] - base_pos[0] - rest0[0], mid_feet[1] + com[1] - base_pos[1] - rest0[1]];
                    g.dock_wanted = !moving && (dock_off(0) > 0.0 || dock_off(1) > 0.0);
                    // A docking step stands on one sole. With an arm straight out the centre of mass rests up to 10 cm
                    // ahead of the feet, at that sole's toes: the step began with nothing left to brake with, and
                    // Optimus, its hand just off the tray and its next place 12 cm behind it, ran forward off its toes
                    // and fell. The body first leans back until the centre of mass is `DOCK_INSET` inside the sole.
                    g.dock_shift = if g.dock_wanted && arm_on {
                        let o = mv(&tr(&heading), [at_rest[0] - mid_feet[0], at_rest[1] - mid_feet[1], 0.0]);
                        let inside = |x: f64, half: f64, inset: f64| x.clamp(-(half - inset).max(0.0), (half - inset).max(0.0));
                        let f = &self.feet[0];
                        let to = [inside(o[0], f.half_length, DOCK_INSET[0]), inside(o[1], f.half_width, DOCK_INSET[1])];
                        let w = mv(&heading, [to[0] - o[0], to[1] - o[1], 0.0]);
                        [w[0], w[1]]
                    } else {
                        [0.0; 2]
                    };
                    let at_rest = [at_rest[0] + g.dock_shift[0], at_rest[1] + g.dock_shift[1]];
                    let settled = (xi[0] - at_rest[0]).hypot(xi[1] - at_rest[1]) < 0.03
                        && com_vel[0].hypot(com_vel[1]) < 0.05;
                    self.telemetry.dock_why = [dock_off(0), dock_off(1), f64::from(u8::from(arm_on)), f64::from(u8::from(g.dock_wanted))];
                    let docking = !moving && out <= 0.01 && settled && g.dock_wanted;
                    // A step taken on purpose waits until the robot has sunk to walking height (at most 0.4 s from
                    // standing); a catch step never waits.
                    let low = self.zc <= self.zc_walk + 0.01;
                    if out > 0.01 || ((moving || docking) && low) {
                        let mid = [(feet_centers[0][0] + feet_centers[1][0]) * 0.5, (feet_centers[0][1] + feet_centers[1][1]) * 0.5];
                        let left_dir = mv(&heading, [0.0, 1.0, 0.0]);
                        let lat = (xi[0] - mid[0]) * left_dir[0] + (xi[1] - mid[1]) * left_dir[1];
                        let push = out > 0.01 && !moving;
                        // A push swings the foot on the far side from it: the near foot carries the weight the push
                        // threw onto it, and unloading it first would let the DCM run away twice as fast.
                        let swing = if push {
                            if lat > 0.0 { 1 } else { 0 }
                        } else if let (true, Some(f)) = (docking, dock) {
                            // The first step onto a place, both feet off: the one whose foothold lies farther out from
                            // the other foot as it stands, so the stance opens and then closes. The farther one off is
                            // the same foot by geometry and the other by a few millimetres of slip: closing first to a
                            // place 10 cm aside, Optimus stood on feet 12 cm apart, overbalanced and fell. (Within 1 cm,
                            // or with one foot off, the farther one off.) After it, the farther one off: a first step
                            // that lands 8 mm short leaves both feet off still, and opening again and again, the G1
                            // stepped that foot all six times with its other 19 cm from its foothold.
                            let out = |i: usize| {
                                let o = measured(1 - i);
                                side_of(i) * mv(&tr(&heading), [f[i][0] - o[0], f[i][1] - o[1], 0.0])[1]
                            };
                            let opens = out(0) - out(1);
                            if g.dock_steps == 0 && dock_off(0) > 0.0 && dock_off(1) > 0.0 && opens.abs() > 0.01 {
                                if opens > 0.0 { 0 } else { 1 }
                            } else if dock_off(0) >= dock_off(1) {
                                0
                            } else {
                                1
                            }
                        } else if cmd[1] > 0.05 || cmd[2] > 0.05 {
                            0
                        } else {
                            1
                        };
                        let stance = measured(1 - swing);
                        let ms = measured(swing);
                        let prep = if push { 0.0 } else { 0.3 };
                        let t_catch = 0.7 * g.t_ss;
                        let nominal = if push {
                            catch_target(1 - swing, swing, t_catch + 0.03)
                        } else if let (true, Some(f)) = (docking, dock) {
                            g.dock_steps += 1;
                            f[swing]
                        } else {
                            plan(stance, side_of(swing), moving)
                        };
                        g.step = Some(BStep {
                            swing,
                            t: -prep,
                            lift: [ms[0], ms[1], feet_centers[swing][2], ms[2]],
                            nominal,
                            target: nominal,
                            touched: false,
                            landed_at: 0.0,
                            t_ss: if push { t_catch } else { g.t_ss },
                            prep,
                            mid: xi,
                            hold: 0.0,
                            catch_step: push,
                            uncross: false,
                            dock: docking,
                            // A docking step starts from a settled stand, its DCM at `at_rest`. Planned about the bare
                            // feet, Optimus's produce tray (the centre of mass 5 cm ahead of its feet) read as a 14 cm
                            // DCM error predicted at touchdown, and each re-docking foothold moved 2-3 cm ahead. (With no
                            // arm posture commanded that offset is the body's own sway of a millimetre or two, and the
                            // plan stays on the feet.)
                            stand_off: (docking && arm_on).then(|| [at_rest[0] - mid_feet[0], at_rest[1] - mid_feet[1]]),
                        });
                    }
                }
                let standing_on_both = g.step.is_none();
                // The pelvis's hold (while an arm works, standing) starts again from where the pelvis is at each stand:
                // kept through a walk, the next stand held the pelvis toward where the last one had, as far back as it
                // walked, and drove the DCM there, out past a foot (Optimus carrying the produce tray, stopped and
                // started by the meal's gate, its legs then met under it), and pulled each docking step back.
                if !standing_on_both {
                    self.hold_pt = None;
                }
                let (vrp_nom, xi_ref, stance_now, polygon_stance) = if let Some(st) = &mut g.step {
                    st.t += dt;
                    let s = 1 - st.swing;
                    let stance_pose = measured(s);
                    let r0 = [stance_pose[0], stance_pose[1]];
                    // The DCM plan's points: the feet, moved by where the arms carry the centre of mass (`stand_off`, a
                    // docking step's only). `rv` is the stance foot's, and `onto` where the VRP goes through the double
                    // support that follows a landing at a given point: onto the foot that landed or, for a stand, to the
                    // middle of the two.
                    let stand_off = st.stand_off;
                    let rv = stand_off.map_or(r0, |o| [r0[0] + o[0], r0[1] + o[1]]);
                    let onto = move |p: [f64; 2]| stand_off.map_or(p, |o| core::array::from_fn(|a| (r0[a] + p[a]) * 0.5 + o[a]));
                    // The foot lifts only once the DCM has crossed at least 1 cm inside the stance foot (toward the
                    // swing side): from the outer side it would diverge outward, past what the sole's VRP can catch.
                    // The weight shift holds up to 0.15 s longer for that. A catch step after a push never waits.
                    // Unless the DCM is already outside the stance sole itself (the VRP's 1 cm margin moves only
                    // the VRP), on the sole's half away from the swinging foot: no wait brings it back, and the
                    // swinging foot, kept to its own side, cannot catch it. The step becomes a catch step before the
                    // foot moves: its foothold from the DCM, across the stance foot if it must, and the other foot's
                    // catch after it. Lifting regardless once the hold ran out, Optimus (its produce tray held out,
                    // docking 8 cm to its left, the world's centre of pressure 2-5 cm inside the edge the VRP was sent
                    // to) lifted its left foot with the DCM 6 mm beyond the right sole, caught itself with the right
                    // foot only after the left had landed, 33 cm out, and fell (two world shifts of an earlier
                    // fall-rate ensemble, seeds 118 and 124).
                    if st.prep > 0.0 && st.t >= 0.0 && st.t < dt && !st.catch_step {
                        let fs = &self.feet[s];
                        let pts: Vec<[f64; 2]> =
                            fs.points.iter().map(|p| world_point(fs.link, *p)).map(|w| [w[0], w[1]]).collect();
                        let (_, beyond) = clamp_to_polygon(xi, &hull2(pts), 0.01);
                        let lateral =
                            mv(&rz(-stance_pose[2]), [xi[0] - r0[0], xi[1] - r0[1], 0.0])[1];
                        if beyond > 0.0 && side_of(st.swing) * lateral < 0.0 {
                            let t_catch = 0.7 * g.t_ss;
                            let nominal = catch_target(s, st.swing, t_catch + 0.03);
                            st.catch_step = true;
                            st.dock = false;
                            st.stand_off = None;
                            st.t_ss = t_catch;
                            st.nominal = nominal;
                            st.target = nominal;
                        }
                    }
                    if st.prep > 0.0 && st.t >= 0.0 && st.t < dt && st.hold < 0.15 && !st.catch_step
                    {
                        let lateral =
                            mv(&rz(-stance_pose[2]), [xi[0] - rv[0], xi[1] - rv[1], 0.0])[1];
                        if side_of(st.swing) * lateral < 0.01 {
                            st.t = -dt * 0.5;
                            st.hold += dt;
                        }
                    }
                    let (t_ss, t_ds) = (st.t_ss, g.t_ds);
                    // The DCM plan through a given next foothold `r1` and two more planned steps: returns the DCM at
                    // the end of this step's single support and at the end of its double support (see `dcm_plan`).
                    // Walking or stopping, the plan has the same shape (two more steps, the stopping ones placed
                    // beside the last, then rest between the last two feet), so a new command moves footholds but
                    // never makes the reference jump: a jump at the stop command was what tipped Optimus over.
                    // (Not so for a docking step with an arm on, which a stand follows: it ends at rest between its two
                    // feet. Planned with more steps to come, it handed the standing balance a DCM 9 cm past its place,
                    // and Optimus, yanked back off its toes, slid a foot 24 mm and fell in the step after.)
                    let plan_dcm = |r1: [f64; 3]| -> ([f64; 2], [f64; 2]) {
                        if stand_off.is_some() {
                            return dcm_plan(&[rv, onto([r1[0], r1[1]])], t_ss, t_ds, omega);
                        }
                        // The stance foot, `r1`, the two steps after it, and rest between those two.
                        let mut r = [r0, [r1[0], r1[1]], [0.0; 2], [0.0; 2], [0.0; 2]];
                        let mut prev = r1;
                        let mut side = side_of(s);
                        for slot in &mut r[2..4] {
                            let nxt = plan(prev, side, moving);
                            *slot = [nxt[0], nxt[1]];
                            prev = nxt;
                            side = -side;
                        }
                        r[4] = [(r[2][0] + r[3][0]) * 0.5, (r[2][1] + r[3][1]) * 0.5];
                        dcm_plan(&r, t_ss, t_ds, omega)
                    };
                    // A catch step re-aims its foothold from the DCM as it swings (moving it at most 1.5 m/s).
                    if st.catch_step && st.t >= 0.0 && st.t < 0.7 * t_ss && !st.touched {
                        let want = catch_target(s, st.swing, t_ss - st.t + 0.03);
                        let step = [want[0] - st.target[0], want[1] - st.target[1]];
                        let len = (step[0] * step[0] + step[1] * step[1]).sqrt();
                        let k = if len > 1.5 * dt { 1.5 * dt / len } else { 1.0 };
                        st.target = [st.target[0] + k * step[0], st.target[1] + k * step[1], want[2]];
                    }
                    // Step adjustment: the predicted DCM at touchdown, against the nominal plan's, moves the foothold.
                    if !st.catch_step && st.t >= 0.0 && st.t < 0.6 * t_ss && !st.touched {
                        let (ss_end_nom, _) = plan_dcm(st.nominal);
                        let kk = (omega * (t_ss - st.t)).exp();
                        let meas = [rv[0] + kk * (xi[0] - rv[0]), rv[1] + kk * (xi[1] - rv[1])];
                        // Only the part of the predicted error the VRP cannot take back by moving within the sole for
                        // the rest of the swing moves the foothold: all of it along the step, beyond 1 cm across it
                        // (an early lateral error, amplified by the remaining time, otherwise pulls the foot inward).
                        let err_w = [meas[0] - ss_end_nom[0], meas[1] - ss_end_nom[1], 0.0];
                        let err_l = mv(&rz(-stance_pose[2]), err_w);
                        let across = if self.feet[s].half_width > 0.02 { 0.01 } else { 0.0 };
                        let reach = [0.0, across * (kk - 1.0)];
                        let res: [f64; 2] =
                            core::array::from_fn(|a| err_l[a].signum() * (err_l[a].abs() - reach[a]).max(0.0));
                        let d_w = mv(&rz(stance_pose[2]), [res[0], res[1], 0.0]);
                        let mut d = [d_w[0], d_w[1]];
                        // A docking step keeps its foothold unless the DCM strays more than 2 cm from its plan (a
                        // push, or a robot still moving): then the foothold moves by what lies beyond that.
                        if st.dock {
                            let dl = d[0].hypot(d[1]);
                            let k = if dl > 0.02 { (dl - 0.02) / dl } else { 0.0 };
                            d = [d[0] * k, d[1] * k];
                        }
                        let dl = (d[0] * d[0] + d[1] * d[1]).sqrt();
                        let lim = 1.2 * g.step_max;
                        if dl > lim {
                            d = [d[0] * lim / dl, d[1] * lim / dl];
                        }
                        let t = [st.nominal[0] + d[0], st.nominal[1] + d[1], st.nominal[2]];
                        // Keep the foot on its own side of the stance foot, as far out as the plan keeps it (0.75 of the
                        // stance width), and within reach: let in to 0.6, sidestepping Optimus's closing steps brought
                        // its knees together, and they struck and tripped it.
                        let local = mv(&rz(-stance_pose[2]), [t[0] - r0[0], t[1] - r0[1], 0.0]);
                        let side = side_of(st.swing);
                        let ly = if side * local[1] < 0.75 * w0 { side * 0.75 * w0 } else { local[1] };
                        let ly = ly.clamp(-(w0 + 0.4), w0 + 0.4);
                        let lx = local[0].clamp(-g.step_max, g.step_max);
                        let back = mv(&rz(stance_pose[2]), [lx, ly, 0.0]);
                        // The foothold moves at most 1 m/s, so the swinging foot is never asked to jump.
                        let want = [r0[0] + back[0], r0[1] + back[1]];
                        let step = [want[0] - st.target[0], want[1] - st.target[1]];
                        let len = (step[0] * step[0] + step[1] * step[1]).sqrt();
                        let k = if len > 1.0 * dt { 1.0 * dt / len } else { 1.0 };
                        st.target = [st.target[0] + k * step[0], st.target[1] + k * step[1], t[2]];
                    }
                    // The DCM reference and the VRP that produces it. Weight shift (first step only): a constant VRP
                    // carrying the DCM from where it was (`mid`) to the start of single support in exactly `prep`
                    // seconds. Single support: the stance foot (the nominal plan's reference, so VRP feedback keeps
                    // regulating speed while the foothold absorbs what it cannot). Double support, from touchdown:
                    // a straight line from the stance foot to where the swing foot landed.
                    let (xi_ref, vrp_nom) = if st.t < 0.0 {
                        let (ss_end, _) = plan_dcm(st.nominal);
                        let e = (-omega * t_ss).exp();
                        let ini = [rv[0] + e * (ss_end[0] - rv[0]), rv[1] + e * (ss_end[1] - rv[1])];
                        let ep = (omega * st.prep).exp();
                        let p = [(ep * st.mid[0] - ini[0]) / (ep - 1.0), (ep * st.mid[1] - ini[1]) / (ep - 1.0)];
                        let k = (omega * (st.t + st.prep)).exp();
                        let at = [p[0] + k * (st.mid[0] - p[0]), p[1] + k * (st.mid[1] - p[1])];
                        // A held lift-off holds the DCM too: the shift's own VRP, 15 cm the other side of it, went on
                        // driving it out over the stance foot while the reference waited.
                        (at, if st.hold > 0.0 { at } else { p })
                    } else if !st.touched && st.catch_step {
                        // Catching: the stance sole pushes back as hard as it can, at its point nearest the DCM.
                        let fs = &self.feet[s];
                        let pts: Vec<[f64; 2]> =
                            fs.points.iter().map(|p| world_point(fs.link, *p)).map(|w| [w[0], w[1]]).collect();
                        let (e, _) = clamp_to_polygon(xi, &hull2(pts), 0.01);
                        (xi, e)
                    } else if !st.touched {
                        let (ss_end, _) = plan_dcm(st.nominal);
                        let k = (omega * (st.t - t_ss)).exp();
                        ([rv[0] + k * (ss_end[0] - rv[0]), rv[1] + k * (ss_end[1] - rv[1])], rv)
                    } else {
                        let landed = feet_centers[st.swing];
                        let (_, ds_end) = plan_dcm([landed[0], landed[1], st.target[2]]);
                        let b = onto([landed[0], landed[1]]);
                        let tau = (st.t - st.landed_at).clamp(0.0, t_ds);
                        let sl = [(b[0] - rv[0]) / (omega * t_ds), (b[1] - rv[1]) / (omega * t_ds)];
                        let e = (omega * (tau - t_ds)).exp();
                        let vrp: [f64; 2] = core::array::from_fn(|a| rv[a] + (b[a] - rv[a]) * tau / t_ds);
                        (core::array::from_fn(|a| vrp[a] + sl[a] + (ds_end[a] - b[a] - sl[a]) * e), vrp)
                    };
                    let mut stance = [true, true];
                    if st.t >= 0.0 && !st.touched {
                        stance[st.swing] = false;
                        // Touchdown: early by force after 60 % of the swing, or at its end.
                        // Touchdown only when the floor carries the foot. A swing that runs out of time keeps reaching
                        // down (0.3 m/s, to 3 cm below the floor) rather than declaring a support it does not have; it
                        // gives up only 0.3 s late.
                        // Contact is the floor taking 3 % of the weight on the foot, or a sole corner within 3 mm of it
                        // (a corner that lands first carries little until the rest of the sole comes down).
                        let sw = &self.feet[st.swing];
                        let lowest = sw.points.iter().map(|p| world_point(sw.link, *p)[2]).fold(f64::INFINITY, f64::min);
                        // Only late in the swing and near the foothold (a foot tipped at lift-off can graze the floor).
                        let off = ((feet_centers[st.swing][0] - st.target[0]).powi(2)
                            + (feet_centers[st.swing][1] - st.target[1]).powi(2))
                        .sqrt();
                        let by_force = st.t > 0.7 * st.t_ss
                            && (off < if st.dock { 0.004 } else { 0.05 } || st.t >= st.t_ss)
                            && (foot_fz[st.swing] > 0.03 * mg || lowest < self.ground + 0.003);
                        if by_force || st.t >= st.t_ss + 0.3 {
                            st.touched = true;
                            st.landed_at = st.t;
                            stance[st.swing] = true;
                            self.telemetry.touchdown = Some((st.t, st.swing, feet_centers[st.swing], st.target, by_force));
                        } else {
                            let s_ = (st.t / st.t_ss).min(1.0);
                            let (b, bd, bdd) = minjerk(s_);
                            let tss = st.t_ss;
                            let ground = self.ground + self.feet[st.swing].center[2] - self.feet[st.swing].points[0][2];
                            let dz = ground - st.lift[2];
                            let hz = g.swing_h;
                            let late = (st.t - tss).max(0.0);
                            let reach = (0.3 * late).min(0.03);
                            // Along and across the heading: together, or (crossing over, then uncrossing) one after
                            // the other, so the swinging foot passes clear of the planted one.
                            let staged = |a: f64| {
                                let (u, du, ddu) = minjerk((s_ - a) / 0.65);
                                (u, du / 0.65, ddu / (0.65 * 0.65))
                            };
                            let first = {
                                let (u, du, ddu) = minjerk(s_ / 0.6);
                                (u, du / 0.6, ddu / 0.36)
                            };
                            let (ba, bc) = if st.catch_step {
                                (first, staged(0.35))
                            } else if st.uncross {
                                (staged(0.35), first)
                            } else {
                                ((b, bd, bdd), (b, bd, bdd))
                            };
                            let dw = [st.target[0] - st.lift[0], st.target[1] - st.lift[1], 0.0];
                            let dh = mv(&tr(&heading), dw);
                            let hx = mv(&heading, [1.0, 0.0, 0.0]);
                            let hy = mv(&heading, [0.0, 1.0, 0.0]);
                            let xy = |k: usize, i: usize| -> f64 {
                                let (a, c) = match i {
                                    0 => (ba.0, bc.0),
                                    1 => (ba.1 / tss, bc.1 / tss),
                                    _ => (ba.2 / (tss * tss), bc.2 / (tss * tss)),
                                };
                                hx[k] * dh[0] * a + hy[k] * dh[1] * c
                            };
                            let p = [
                                st.lift[0] + xy(0, 0),
                                st.lift[1] + xy(1, 0),
                                st.lift[2] + dz * b + hz * bump(s_).0 - reach,
                            ];
                            let pd = [
                                xy(0, 1),
                                xy(1, 1),
                                dz * bd / tss + hz * bump(s_).1 / tss - if late > 0.0 && reach < 0.03 { 0.3 } else { 0.0 },
                            ];
                            let pdd = [
                                xy(0, 2),
                                xy(1, 2),
                                dz * bdd / (tss * tss) + hz * bump(s_).2 / (tss * tss),
                            ];
                            let yaw = st.lift[3] + wrap(st.target[2] - st.lift[3]) * b;
                            let yawd = wrap(st.target[2] - st.lift[3]) * bd / tss;
                            swing_tasks.push((st.swing, p, pd, pdd, yaw, yawd));
                        }
                    }
                    (vrp_nom, xi_ref, stance, stance)
                } else {
                    // Standing: the pelvis aimed where it rests over the middle of the feet (where its centre of mass,
                    // arms at rest, is over them), the centre of mass wherever the arms then put it, so long as that
                    // stays 3 cm inside the feet. Centred on the feet instead, a reaching robot slid its whole body back
                    // (39 mm with an arm raised), and Optimus's straight arm stopped 16 mm short of a cold-shelf bar its
                    // figure, posed over its feet, reaches.
                    // An arm moving over a still pelvis moves the centre of mass too: that velocity (the centre of mass's
                    // relative to the pelvis) is the reach's, not an error to brake. Read as one, it pushed the pelvis
                    // back as the arm swung out and let it drift home over the next second, under a hand closing on a
                    // bar (5.6 mm on a G1, 6.5 mm on Optimus at the cold shelf, a finger into the tray).
                    let mid = [(feet_centers[0][0] + feet_centers[1][0]) * 0.5, (feet_centers[0][1] + feet_centers[1][1]) * 0.5];
                    let rest = mv(&rz(base_yaw), [self.com_base0[0], self.com_base0[1], 0.0]);
                    let reach_v = [com_vel[0] - v[0], com_vel[1] - v[1]];
                    // While an arm works the pelvis is held where it rests over these feet, arms at rest (learnt below,
                    // where the robot actually stands: the DCM leaves it up to 7 mm off the place above, and the centre
                    // of mass 12 mm above its height). Held where it happened to stand when the arm began, Optimus was
                    // held 6 cm back after a docking step and its arm stopped 16 mm short.
                    let arm_working = !moving && self.posture_cmd.iter().any(Option::is_some);
                    let rel = mv(&tr(&rz(base_yaw)), [base_pos[0] - mid[0], base_pos[1] - mid[1], 0.0]);
                    // (Not while given a place to stand: the feet are placed by it there, and a rest learnt as the robot
                    // rose onto its place moved its footholds after it, step after step.)
                    if !arm_working && self.planted_t > 0.0 && self.stance_target.is_none() {
                        let k = (dt / 0.2).min(1.0);
                        let r = self.pelvis_rest.get_or_insert([rel[0], rel[1]]);
                        *r = [r[0] + k * (rel[0] - r[0]), r[1] + k * (rel[1] - r[1])];
                    }
                    // (Leaning back by `dock_shift` while a docking step is due.)
                    let back = g.dock_shift;
                    let pelvis_at = match (arm_working, self.pelvis_rest) {
                        (true, Some(r)) => {
                            let pr = mv(&rz(base_yaw), [r[0], r[1], 0.0]);
                            let to = [mid[0] + pr[0] + back[0], mid[1] + pr[1] + back[1], f64::NAN];
                            let h = slew_hold(&mut self.hold_pt, to, base_pos, dt);
                            [h[0], h[1]]
                        }
                        _ => {
                            self.hold_pt = None;
                            [mid[0] - rest[0] + back[0], mid[1] - rest[1] + back[1]]
                        }
                    };
                    let want = [
                        pelvis_at[0] + com[0] - base_pos[0] + reach_v[0] / omega,
                        pelvis_at[1] + com[1] - base_pos[1] + reach_v[1] / omega,
                    ];
                    support([true, true], &mut sc.pts, &mut sc.hull);
                    let (held, out) = clamp_to_polygon(want, &sc.hull, 0.03);
                    if out <= 0.0 && arm_working && self.pelvis_rest.is_some() {
                        // While an arm works (held always, the pelvis kept a docked G1 from rising its full 2 cm). Its
                        // height is the body's own centre of mass's (below).
                        pelvis_hold = Some([pelvis_at[0], pelvis_at[1], f64::NAN]);
                    }
                    (held, held, [true, true], [true, true])
                };
                // End of step: next step or stand.
                let mut finished = false;
                if let Some(st) = &g.step {
                    // A catch step's double support is brief: the next catch, if one is needed, cannot wait.
                    let t_ds = if st.catch_step { 0.03 } else { g.t_ds };
                    if st.touched && st.t >= st.landed_at + t_ds {
                        finished = true;
                    }
                }
                if finished {
                    let st = g.step.take().expect("step");
                    steps_taken += 1;
                    g.landed[st.swing] = measured(st.swing);
                    let s = 1 - st.swing;
                    let rel = mv(&rz(-foot_yaw(st.swing)), sub(feet_centers[s], feet_centers[st.swing]));
                    let side_ok = (rel[1] - side_of(s) * w0).abs() < 0.03 && rel[0].abs() < 0.03;
                    support([true, true], &mut sc.pts, &mut sc.hull);
                    let (_, out) = clamp_to_polygon(xi, &sc.hull, 0.0);
                    if out <= 0.0 && ((dock.is_some() && !moving) || (st.dock && moving)) {
                        // Stand. Docking, the next docking step, if a foot is still off its foothold, starts with its
                        // own weight shift. A walk commanded while a docking step swung starts from this stand too, as
                        // any walk does: with its own weight shift, its first foot the one the command leads with.
                        // Chained on at once, the next step swung the docking step's stance foot 0.13 s after the
                        // landing, the DCM still over that foot and 10.7 cm off a reference the walk had moved to the
                        // other side: Optimus, re-centring after the wash and sent on to the washed tray mid-step, ran
                        // off sideways over its swinging foot and fell (world shift seeds 112 and 123, and the dry
                        // floor's meal segment seed 5).
                    } else if moving || !side_ok || out > 0.0 {
                        // The foot that was stance swings next. Standing, if the DCM is still outside both feet, that
                        // next step is another catch (after a catch, its swing is staged across first, uncrossing).
                        let catch_again = out > 0.0 && !moving;
                        let stance_pose = measured(st.swing);
                        let t_catch = 0.7 * g.t_ss;
                        let nominal = if catch_again {
                            catch_target(st.swing, s, t_catch + 0.03)
                        } else {
                            plan(stance_pose, side_of(s), moving)
                        };
                        let ms = measured(s);
                        // The next step's single support follows at once: the double support that just ended already
                        // carried the VRP onto its stance foot.
                        g.step = Some(BStep {
                            swing: s,
                            t: 0.0,
                            lift: [ms[0], ms[1], feet_centers[s][2], ms[2]],
                            nominal,
                            target: nominal,
                            touched: false,
                            landed_at: 0.0,
                            t_ss: if catch_again { t_catch } else { g.t_ss },
                            prep: 0.0,
                            mid: xi,
                            hold: 0.0,
                            catch_step: catch_again,
                            uncross: st.catch_step,
                            dock: false,
                            stand_off: None,
                        });
                    }
                }
                g.stance = stance_now;
                // DCM feedback → VRP, clamped to the support of the feet planted now.
                support(polygon_stance, &mut sc.pts, &mut sc.hull);
                // Standing on both feet the DCM is held twice as stiffly: the pelvis is back over the feet within a
                // tenth of a second of an arm stopping, not a third.
                let kxi = if standing_on_both { 6.0 } else { 3.0 };
                let raw = [
                    vrp_nom[0] + (1.0 + kxi / omega) * (xi[0] - xi_ref[0]),
                    vrp_nom[1] + (1.0 + kxi / omega) * (xi[1] - xi_ref[1]),
                ];
                let (vrp, _) = clamp_to_polygon(raw, &sc.hull, 0.01);
                self.telemetry.vrp_raw = raw;
                com_acc = [
                    omega * omega * (com[0] - vrp[0]),
                    omega * omega * (com[1] - vrp[1]),
                    // An arm held by the task layer is left out of the height: kept on the whole centre of mass, the
                    // body sank under a raised arm to take the arm's added height off it (17 mm for Optimus's reach
                    // to the cold shelf, the hand short of the bar).
                    if self.posture_cmd.iter().any(Option::is_some) && !moving {
                        120.0 * (self.ground + self.zc - (com[2] - arm_lift)) - 22.0 * v[2]
                    } else {
                        120.0 * (self.ground + self.zc - com[2]) - 22.0 * com_vel[2]
                    },
                ];
                dcm_out = xi;
                dcm_ref_out = xi_ref;
                vrp_out = vrp;
                if let Some(st) = &g.step {
                    self.telemetry.step_t = st.t;
                    self.telemetry.swing = if st.touched || st.t < 0.0 { -1 } else { st.swing as i32 };
                } else {
                    self.telemetry.step_t = 0.0;
                    self.telemetry.swing = -1;
                }
                for i in 0..2 {
                    if stance_now[i] {
                        // Forces only where the sole touches: corners within 8 mm of the floor. A planted foot with
                        // none is hovering and supports nothing (it is pressed down below, not held still).
                        let f = &self.feet[i];
                        for p in f.points.iter().copied().filter(|p| world_point(f.link, *p)[2] < self.ground + 0.008) {
                            contact_links.push((f.link, p));
                        }
                    }
                }
                sc.stance.extend_from_slice(&stance_now);
                if let Some(st) = &g.step {
                    plan_out.push(st.target);
                }
            }
            Gait::Quad(g) => {
                // Trotting speed regulated like the humanoids' step length: the forward command less any measured
                // overspeed and its integral (without it the trot ran 21 % fast). The integral also makes up a
                // shortfall, up to 0.15 m/s. The trot realises about 0.26 m/s² less forward acceleration than the QP
                // plans (8 N on 32 kg, measured in `dbg_quad_trot_arm_pose`, whichever way the arm is held). With the
                // arm held out level, its centre of mass 9 cm ahead of the base, the body leaned far enough forward
                // over its feet to make that up; with the arm stowed over the body (2.6 cm ahead) nothing did, and a
                // 0.3 m/s command settled at 0.21 m/s and 0.08 m/s at none. A shortfall is summed only while the trot
                // is not gaining speed (its filtered speed rising under 0.05 m/s²): a trot gathering speed from a
                // stop is short of its command without anything to make up, and summing that overshot by 16 %.
                let v_fwd = mv(&tr(&heading), com_vel)[0];
                let v_walk_was = g.v_walk;
                g.v_walk += (dt / 0.8).min(1.0) * (if moving { v_fwd } else { 0.0 } - g.v_walk);
                // Along the commanded direction, as for the humanoids.
                let forward = self.cmd[0].abs() > 1e-6;
                let sign = self.cmd[0].signum();
                let gaining = (g.v_walk - v_walk_was) / dt * sign > 0.05;
                let short = ((self.cmd[0] - g.v_walk) * sign).max(0.0);
                // Turning or stepping sideways, the trot is held back on purpose (the envelope gives speed way to
                // turning), and any shortfall being made up fades over half a second: made up in a turn, it drove an
                // overdriven curve fast enough to spin the robot out of the turn's reversal.
                let turning = self.cmd[2].abs() > 0.25 || self.cmd[1].abs() > 0.05;
                let settling = g.step.as_ref().is_some_and(|st| st.settle.is_some());
                g.v_over = if !forward {
                    0.0
                } else if settling {
                    g.v_over
                } else if short > 0.0 && (gaining || turning) {
                    if turning && g.v_over < 0.0 { g.v_over * (1.0 - dt / 0.5) } else { g.v_over }
                } else {
                    (g.v_over + dt * (g.v_walk - self.cmd[0]) * sign).clamp(-0.15, 0.3)
                };
                let vx_eff = if forward {
                    self.cmd[0] - (((g.v_walk - self.cmd[0]) * sign).max(0.0) + g.v_over) * sign
                } else {
                    0.0
                };
                let v_des = mv(&heading, [vx_eff, self.cmd[1], 0.0]);
                // A place to stand, when no velocity is commanded: the footholds about it, and whether any foot is not
                // yet on its own (then it keeps stepping, pair by pair, onto them).
                // Its heading: the place's, or turned farther than `CRAWL_TURN_MAX` from the body's, that far round.
                if g.crawl.is_none()
                    || g.crawl_yaw
                        .is_some_and(|(place, _)| self.stance_target != Some(place))
                {
                    g.crawl_yaw = None;
                }
                let foot_yaw: Option<(f64, bool)> =
                    self.stance_target.map(|[_, _, yaw]| match g.crawl_yaw {
                        Some((_, held)) => (held, true),
                        None => {
                            let e = wrap(yaw - base_yaw);
                            if e.abs() > CRAWL_TURN_MAX {
                                (wrap(base_yaw + CRAWL_TURN_MAX.copysign(e)), true)
                            } else {
                                (yaw, false)
                            }
                        }
                    });
                let place = self
                    .stance_target
                    .zip(foot_yaw)
                    .map(|([x, y, _], (yaw, _))| [x, y, yaw]);
                let footholds: Option<[[f64; 2]; 4]> = if moving { None } else {
                    place.map(|[x, y, yaw]| {
                        let mean = [0, 1].map(|k| g.nominal.iter().map(|n| n[k]).sum::<f64>() / 4.0);
                        let ro = mv(&rz(yaw), [rest_off[0], rest_off[1], 0.0]);
                        let (x, y) = (x - ro[0], y - ro[1]);
                        core::array::from_fn(|j| {
                            let o = mv(&rz(yaw), [g.nominal[j][0] - mean[0], g.nominal[j][1] - mean[1], 0.0]);
                            [x + o[0], y + o[1]]
                        })
                    })
                };
                // While the arm works, crawling starts again only when where it stands is off its place (10 mm, inside
                // the meal's 12 mm: outside that the meal has the arm drawn in, and between them it stood idle; or
                // 0.05 rad of heading), not for any one foot: each crawl step shifts the body over three feet and
                // pitches it, an arm swinging out creeps a planted foot past 12 mm, and re-seating feet at its dock the
                // arm-dog crawled eleven times in 17 s, its arm dipped under the pantry shelf's lip by its body.
                let arm_on = self.posture_cmd.iter().any(Option::is_some);
                // Rolling spherical feet shift their floor contact patch by ~(r / z_leg) * Δbase while the body leans
                // over three legs during a crawl shift and roll back once the body centres over all four feet; undo
                // that temporary roll when testing whether the feet are seated on their footholds.
                let foot_roll: [[f64; 2]; 4] = {
                    let mean_f = [0, 1].map(|k| feet_centers.iter().map(|p| p[k]).sum::<f64>() / 4.0);
                    let ro_now = mv(&rz(base_yaw), [rest_off[0], rest_off[1], 0.0]);
                    let z_leg = (base_pos[2] - self.ground).max(0.2);
                    let shift = [base_pos[0] - (mean_f[0] + ro_now[0]), base_pos[1] - (mean_f[1] + ro_now[1])];
                    core::array::from_fn(|j| match self.feet[j].sphere {
                        Some((_, r)) => {
                            let a = (r / z_leg).min(0.25);
                            let c = a / (1.0 - a);
                            [c * shift[0], c * shift[1]]
                        }
                        None => [0.0, 0.0],
                    })
                };
                let foot_neutral: [[f64; 2]; 4] = core::array::from_fn(|j| {
                    [feet_centers[j][0] - foot_roll[j][0], feet_centers[j][1] - foot_roll[j][1]]
                });
                let station_off = |[x, y, yaw]: [f64; 3]| -> bool {
                    let o = mv(&rz(base_yaw), [rest_off[0], rest_off[1], 0.0]);
                    let st = [foot_neutral.iter().map(|p| p[0]).sum::<f64>() / 4.0 + o[0],
                        foot_neutral.iter().map(|p| p[1]).sum::<f64>() / 4.0 + o[1]];
                    (st[0] - x).hypot(st[1] - y) > 0.010 || wrap(yaw - base_yaw).abs() > 0.05
                };
                self.telemetry.dock_why = [rest_off[0], rest_off[1], f64::from(u8::from(arm_on)),
                    g.crawl.as_ref().map_or(-1.0, |c| c.leg as f64)];
                let resettle = g.crawl.is_none() && footholds.is_some_and(|f| if arm_on {
                    station_off(self.stance_target.expect("footholds come from a stance target"))
                } else {
                    let [x, y, yaw] = self.stance_target.expect("footholds come from a stance target");
                    let o = mv(&rz(base_yaw), [rest_off[0], rest_off[1], 0.0]);
                    let st = [foot_neutral.iter().map(|p| p[0]).sum::<f64>() / 4.0 + o[0],
                        foot_neutral.iter().map(|p| p[1]).sum::<f64>() / 4.0 + o[1]];
                    let seated = (st[0] - x).hypot(st[1] - y) < 0.008 && wrap(yaw - base_yaw).abs() < 0.04
                        && (0..4).all(|j| (foot_neutral[j][0] - f[j][0]).hypot(foot_neutral[j][1] - f[j][1]) < 0.025);
                    !seated && (0..4).any(|j| {
                        let (dx, dy) = (foot_neutral[j][0] - f[j][0], foot_neutral[j][1] - f[j][1]);
                        dx * dx + dy * dy > 0.012 * 0.012
                    })
                });
                // While it crawls onto a place to stand (below), the trot stands. Its place taken away (or told to
                // walk) with a crawl foot in the air, that foot is first set down where it was going: taken for standing,
                // the arm-dog stood on it in the air as the trot lifted the other pair, and fell carrying the stock base.
                let landing = footholds.is_none() && g.crawl.as_ref().is_some_and(|c| !c.shifting);
                // Given its place with a trot pair in the air, that pair lands first: counted as planted there, two feet
                // held nothing up, the body dropped 12 cm onto one that came down 30 cm out, and the arm-dog fell.
                let airborne = g.step.as_ref().is_some_and(|st| st.t >= 0.0);
                let crawling = landing || (footholds.is_some() && (g.crawl.is_some() || (resettle && !airborne)));
                if crawling {
                    g.step = None;
                }
                // Trot when told to, and also when standing still is not holding: a quadruped whose centre of mass
                // is still moving (as it may be when a stop lands it on an awkward set of feet) steps to catch it.
                // With the arm working, the body's own velocity: the arm swinging moves the centre of mass over still
                // feet (read as drift, a fast swing set the arm-dog trotting at its dock).
                let drift_v = if self.posture_cmd.iter().any(Option::is_some) { [v[0], v[1]] } else { [com_vel[0], com_vel[1]] };
                // On a place to stand, only a shove sets it trotting (0.4 m/s): ending a crawl it brings its body back
                // over the middle of its feet at some 0.25 m/s, and taken for drift that trotted its feet off their
                // footholds, to crawl back onto them, for 30 s at the stock base.
                let drift_limit = if self.stance_target.is_some() { 0.4 } else { 0.15 };
                let drifting = !crawling && (drift_v[0] * drift_v[0] + drift_v[1] * drift_v[1]).sqrt() > drift_limit;
                if g.step.is_none() && !crawling && (moving || drifting) {
                    // Set off from where its feet balance it, at rest: off a crawl step 45 cm long, still moving
                    // back at 0.38 m/s, the first pair lifted with the centre of mass beside the other two, and the
                    // arm-dog fell sideways carrying the stock base.
                    let x = {
                        let c = diagonals_cross(feet_centers);
                        [c[0], c[1]]
                    };
                    let off = (com[0] - x[0]).hypot(com[1] - x[1]);
                    let speed = com_vel[0].hypot(com_vel[1]);
                    let settle = (moving && (off > 0.03 || speed > 0.15)).then_some(x);
                    g.step = Some(QStep {
                        pair: 0,
                        t: if settle.is_some() { -1.0 } else { 0.0 },
                        lift: [[0.0; 3]; 4],
                        target: [[0.0; 2]; 4],
                        aimed: [false; 4],
                        settle,
                    });
                    if let Some(st) = &mut g.step {
                        for j in 0..4 {
                            st.lift[j] = feet_centers[j];
                        }
                    }
                }
                let mut stance = [true; 4];
                let mut finished = false;
                let pausing = g.step.as_ref().is_some_and(|st| st.t < 0.0);
                if pausing {
                    if let Some(st) = &mut g.step {
                        st.t += dt;
                        if let Some(x) = st.settle {
                            let e = (com[0] - x[0]).hypot(com[1] - x[1]);
                            if (e < 0.015 && com_vel[0].hypot(com_vel[1]) < 0.08) || st.t > -0.2 {
                                st.settle = None;
                                st.t = 0.0;
                                for j in 0..4 {
                                    st.lift[j] = feet_centers[j];
                                }
                            }
                        }
                    }
                } else if let Some(st) = &mut g.step {
                    st.t += dt;
                    let swing: [usize; 2] = if st.pair == 0 { [0, 3] } else { [1, 2] };
                    let tsw = g.t_sw;
                    let mean = [0, 1].map(|k| g.nominal.iter().map(|n| n[k]).sum::<f64>() / 4.0);
                    for &j in &swing {
                        stance[j] = false;
                        if st.t < 0.7 * tsw || st.t <= dt * 1.5 {
                            let rem = (tsw - st.t).max(0.0);
                            let base_td = add([com[0], com[1], 0.0], scale([com_vel[0], com_vel[1], 0.0], rem));
                            let yaw_td = base_yaw + self.cmd[2] * rem;
                            let off = mv(&rz(yaw_td), [g.nominal[j][0] - mean[0], g.nominal[j][1] - mean[1], 0.0]);
                            let kr = 0.5 * (self.zc / 9.80665).sqrt();
                            let want = [
                                base_td[0] + off[0] + 0.5 * tsw * v_des[0] + kr * (com_vel[0] - v_des[0]),
                                base_td[1] + off[1] + 0.5 * tsw * v_des[1] + kr * (com_vel[1] - v_des[1]),
                            ];
                            // Set at lift-off, then moved at most 1.5 m/s so the swinging foot is never asked to jump.
                            // (Set outright the first time in each swing: deciding that by the swing's clock missed
                            // the second pair, whose target was then dragged from the body centre at 1.5 m/s.)
                            if !st.aimed[j] {
                                st.aimed[j] = true;
                                st.target[j] = want;
                            } else {
                                let d = [want[0] - st.target[j][0], want[1] - st.target[j][1]];
                                let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
                                let k = if len > 1.5 * dt { 1.5 * dt / len } else { 1.0 };
                                st.target[j] = [st.target[j][0] + k * d[0], st.target[j][1] + k * d[1]];
                            }
                        }
                        let s_ = (st.t / tsw).min(1.0);
                        let (b, bd, bdd) = minjerk(s_);
                        // The foot point is its sphere's lowest point: on the floor it sits at ground height.
                        let lift = st.lift[j];
                        let dz = self.ground - lift[2];
                        let hz = g.swing_h;
                        // Past the end of the swing without contact, keep reaching down for the floor.
                        let late = ((st.t - tsw) / 0.05).clamp(0.0, 1.0);
                        let p = [
                            lift[0] + (st.target[j][0] - lift[0]) * b,
                            lift[1] + (st.target[j][1] - lift[1]) * b,
                            lift[2] + dz * b + hz * bump(s_).0 - 0.02 * late,
                        ];
                        let pd = [
                            (st.target[j][0] - lift[0]) * bd / tsw,
                            (st.target[j][1] - lift[1]) * bd / tsw,
                            dz * bd / tsw + hz * bump(s_).1 / tsw - if late > 0.0 && late < 1.0 { 0.4 } else { 0.0 },
                        ];
                        let pdd = [
                            (st.target[j][0] - lift[0]) * bdd / (tsw * tsw),
                            (st.target[j][1] - lift[1]) * bdd / (tsw * tsw),
                            dz * bdd / (tsw * tsw) + hz * bump(s_).2 / (tsw * tsw),
                        ];
                        swing_tasks.push((j, p, pd, pdd, f64::NAN, 0.0));
                        plan_out.push([st.target[j][0], st.target[j][1], f64::NAN]);
                    }
                    // Past the end of its swing a pair that touches has landed, however lightly: it is given no load
                    // until it counts as planted. Waiting 0.1 s more for that load, the body ran ahead of the two feet
                    // still carrying it, at up to 1.7 m/s on a 0.3 m/s command, and the arm-dog fell.
                    let landed = st.t > 0.6 * tsw && swing.iter().all(|&j| foot_fz[j] > 0.08 * mg)
                        || st.t >= tsw && swing.iter().all(|&j| foot_fz[j] > 0.0);
                    if landed || st.t >= tsw + 0.1 {
                        finished = true;
                    }
                }
                if finished {
                    let st = g.step.as_mut().expect("step");
                    steps_taken += 2;
                    let speed = (com_vel[0] * com_vel[0] + com_vel[1] * com_vel[1]).sqrt();
                    if !moving && speed < TROT_STOP_M_S {
                        g.step = None;
                        g.hold = [com[0], com[1]];
                        swing_tasks.clear();
                        stance = [true; 4];
                    } else {
                        st.pair = 1 - st.pair;
                        st.aimed = [false; 4];
                        // A moment on all four feet before the other pair lifts.
                        st.t = -0.03;
                        for j in 0..4 {
                            st.lift[j] = feet_centers[j];
                        }
                        swing_tasks.clear();
                        stance = [true; 4];
                    }
                }
                if g.step.is_none() && !moving {
                    // Standing still: hold the latched position. On a place to stand, keep the crawl's centred hold as
                    // the body returns over its four feet (~0.25 m/s) instead of re-latching off-centre mid-return.
                    let speed = (com_vel[0] * com_vel[0] + com_vel[1] * com_vel[1]).sqrt();
                    if self.stance_target.is_none() && speed > 0.2 {
                        g.hold = [com[0], com[1]];
                    }
                }
                let hold_gain = if g.step.is_none() { 25.0 } else { 0.0 };
                let mut acc = if g.step.is_none() && !moving && self.stance_target.is_some() {
                    let (ex, ey) = (g.hold[0] - com[0], g.hold[1] - com[1]);
                    let elen = ex.hypot(ey);
                    let k = if elen > 0.14 { 0.14 / elen } else { 1.0 };
                    [
                        25.0 * ex * k - 10.0 * com_vel[0],
                        25.0 * ey * k - 10.0 * com_vel[1],
                        120.0 * (self.ground + self.zc - com[2]) - 22.0 * com_vel[2],
                    ]
                } else {
                    [
                        4.0 * (v_des[0] - com_vel[0]) + hold_gain * (g.hold[0] - com[0]),
                        4.0 * (v_des[1] - com_vel[1]) + hold_gain * (g.hold[1] - com[1]),
                        120.0 * (self.ground + self.zc - com[2]) - 22.0 * com_vel[2],
                    ]
                };
                if g.step.is_some() {
                    g.hold = [com[0], com[1]];
                }
                if let Some(x) = g.step.as_ref().and_then(|st| st.settle) {
                    acc[0] = 25.0 * (x[0] - com[0]) - 10.0 * com_vel[0];
                    acc[1] = 25.0 * (x[1] - com[1]) - 10.0 * com_vel[1];
                    turn_held = true;
                }
                // Standing while the arm works, the body holds where it rests over its four feet, arm at rest (learnt
                // standing with no arm held: forward and left of their middle in its heading frame, and its height), and
                // the centre of mass goes wherever the arm puts it. Holding the centre of mass instead moved the body
                // against the arm, 4 cm up and down and 2 cm across as it reached for the stock base; held where it
                // stood when the arm began, it was held where its last crawl step had shifted it, 7 cm aside.
                let arm_working = !moving && !crawling && g.step.is_none() && self.posture_cmd.iter().any(Option::is_some);
                let c4 = [0, 1].map(|k| feet_centers.iter().map(|p| p[k]).sum::<f64>() / feet_centers.len() as f64);
                if !moving && !crawling && g.step.is_none() && !arm_working && self.planted_t > 0.3 && self.stance_target.is_none() {
                    let rel = mv(&tr(&rz(base_yaw)), [base_pos[0] - c4[0], base_pos[1] - c4[1], 0.0]);
                    let k = (dt / 0.2).min(1.0);
                    let z = base_pos[2] - self.ground;
                    let r = self.quad_rest.get_or_insert([rel[0], rel[1], z]);
                    *r = [r[0] + k * (rel[0] - r[0]), r[1] + k * (rel[1] - r[1]), r[2] + k * (z - r[2])];
                }
                if !arm_working {
                    self.arm_hold = None;
                    self.hold_pt = None;
                } else {
                    // Its height is where it stood once its feet had been still half a second (the arm begins standing,
                    // done stepping): held at a height learnt standing, it stood 6 cm above its figure's and reached from
                    // there; left to the centre of mass, it rode up and down 10 cm under the arm; taken the moment its
                    // last crawl step ended, it was held 2.3 cm low, still rising, and its wrist met the stock base's rim.
                    // Until then its height is the centre of mass's, as standing.
                    let a = if self.planted_t >= QUAD_HEIGHT_SETTLE_S {
                        *self.arm_hold.get_or_insert(base_pos)
                    } else {
                        [base_pos[0], base_pos[1], f64::NAN]
                    };
                    let target = match self.quad_rest {
                        Some(r) => {
                            let o = mv(&rz(base_yaw), [r[0], r[1], 0.0]);
                            [c4[0] + o[0], c4[1] + o[1], a[2]]
                        }
                        None => a,
                    };
                    let h = slew_hold(&mut self.hold_pt, target, base_pos, dt);
                    g.hold = [h[0] + com[0] - base_pos[0], h[1] + com[1] - base_pos[1]];
                    acc = [
                        25.0 * (h[0] - base_pos[0]) - 10.0 * v[0],
                        25.0 * (h[1] - base_pos[1]) - 10.0 * v[1],
                        if h[2].is_finite() { 120.0 * (h[2] - base_pos[2]) - 22.0 * v[2] } else { acc[2] },
                    ];
                    pelvis_hold = Some(h);
                }
                // Crawling onto a place to stand: before each leg lifts, the centre of mass moves over the middle of
                // the other three feet; then that foot swings straight onto its foothold. Legs already within 12 mm of
                // theirs are passed over, and each is stepped at most four times in a crawl (a foot that lands 13 mm off its
                // foothold twice had the arm-dog re-stepping it at its dock for as long as it stood there); when all
                // are, it stands with the centre of mass where the stance has it.
                if let (true, Some(f), Some((yaw, turn_capped))) = (crawling, footholds, foot_yaw) {
                    let mean = [0, 1].map(|k| g.nominal.iter().map(|n| n[k]).sum::<f64>() / 4.0);
                    let m = mv(&rz(yaw), [mean[0], mean[1], 0.0]);
                    if g.crawl.is_none() {
                        g.crawl_tries = [0; 4];
                    }
                    let tries = g.crawl_tries;
                    // Done once it stands on its place (6 mm, 0.03 rad) on reasonable feet (each within 25 mm of its
                    // foothold): each swing lands some 15 mm short of its plan, and seating every foot to 12 mm took a
                    // second pass round all four, the robot meanwhile standing 3.7 mm from its place.
                    let placed = {
                        let o = mv(&rz(base_yaw), [rest_off[0], rest_off[1], 0.0]);
                        let st = [foot_neutral.iter().map(|p| p[0]).sum::<f64>() / 4.0 + o[0],
                            foot_neutral.iter().map(|p| p[1]).sum::<f64>() / 4.0 + o[1]];
                        let [x, y, _] = self.stance_target.expect("footholds come from a stance target");
                        (st[0] - x).hypot(st[1] - y) < 0.006 && wrap(yaw - base_yaw).abs() < 0.03
                            && (0..4).all(|j| (foot_neutral[j][0] - f[j][0]).hypot(foot_neutral[j][1] - f[j][1]) < 0.025)
                    };
                    let off = |j: usize| {
                        let (dx, dy) = (foot_neutral[j][0] - f[j][0], foot_neutral[j][1] - f[j][1]);
                        !placed && tries[j] < 4 && dx * dx + dy * dy > 0.012 * 0.012
                    };
                    let next_from = |k0: usize| (0..4).map(|i| (k0 + i) % 4).find(|&k| off(CREEP[k]));
                    if g.crawl.is_none() {
                        g.crawl = next_from(0).map(|k| {
                            let p = feet_centers[CREEP[k]];
                            Crawl { leg: k, shifting: true, t: 0.0, lift: p, target: [p[0], p[1]] }
                        });
                        if let Some(c) = &g.crawl {
                            g.crawl_tries[CREEP[c.leg]] += 1;
                        }
                        let target = self
                            .stance_target
                            .expect("footholds come from a stance target");
                        g.crawl_yaw = (turn_capped && g.crawl.is_some()).then_some((target, yaw));
                    }
                    // The body turns to the place's heading as the feet do.
                    self.yaw_ref = wrap(self.yaw_ref + wrap(yaw - self.yaw_ref).clamp(-0.4 * dt, 0.4 * dt));
                    let center = {
                        let c = [0, 1].map(|k| foot_neutral.iter().map(|p| p[k]).sum::<f64>() / 4.0);
                        [c[0] - m[0], c[1] - m[1]]
                    };
                    let mut goal = center;
                    let mut done = false;
                    if let Some(cr) = &mut g.crawl {
                        let j = CREEP[cr.leg];
                        let others = [0, 1].map(|k| (0..4).filter(|&i| i != j).map(|i| feet_centers[i][k]).sum::<f64>() / 3.0);
                        goal = others;
                        cr.t += dt;
                        if cr.shifting {
                            let e = ((com[0] - others[0]).powi(2) + (com[1] - others[1]).powi(2)).sqrt();
                            let v = (com_vel[0] * com_vel[0] + com_vel[1] * com_vel[1]).sqrt();
                            if (e < 0.02 && v < 0.05) || cr.t > 1.2 {
                                cr.shifting = false;
                                cr.t = 0.0;
                                cr.lift = feet_centers[j];
                            }
                        } else {
                            let tsw = CRAWL_SWING_S;
                            stance[j] = false;
                            // Plant shifted by `foot_roll[j]` so the sphere rolls onto `f[j]` when the body centres.
                            cr.target = [f[j][0] + foot_roll[j][0], f[j][1] + foot_roll[j][1]];
                            let (p, pd, pdd) = crawl_swing(cr.lift, cr.target, cr.t, self.ground, g.swing_h);
                            swing_tasks.push((j, p, pd, pdd, f64::NAN, 0.0));
                            plan_out.push([cr.target[0], cr.target[1], f64::NAN]);
                            if (cr.t > 0.6 * tsw && foot_fz[j] > 0.08 * mg) || cr.t >= tsw + 0.1 {
                                steps_taken += 1;
                                stance[j] = true;
                                match next_from((cr.leg + 1) % 4).filter(|&k| CREEP[k] != j || off(j)) {
                                    Some(k) => {
                                        let p = feet_centers[CREEP[k]];
                                        *cr = Crawl { leg: k, shifting: true, t: 0.0, lift: p, target: [p[0], p[1]] };
                                        g.crawl_tries[CREEP[k]] = g.crawl_tries[CREEP[k]].saturating_add(1);
                                    }
                                    None => done = true,
                                }
                            }
                        }
                    }
                    if done {
                        g.crawl = None;
                        goal = center;
                    }
                    if g.crawl.is_none() {
                        g.hold = goal;
                    }
                    let (ex, ey) = (goal[0] - com[0], goal[1] - com[1]);
                    let elen = ex.hypot(ey);
                    let k = if elen > 0.14 { 0.14 / elen } else { 1.0 };
                    acc = [
                        25.0 * ex * k - 10.0 * com_vel[0],
                        25.0 * ey * k - 10.0 * com_vel[1],
                        acc[2],
                    ];
                } else if landing {
                    turn_held = true;
                    let cr = g.crawl.as_mut().expect("a crawl foot in the air");
                    let j = CREEP[cr.leg];
                    let others = [0, 1].map(|k| (0..4).filter(|&i| i != j).map(|i| feet_centers[i][k]).sum::<f64>() / 3.0);
                    cr.t += dt;
                    stance[j] = false;
                    let (p, pd, pdd) = crawl_swing(cr.lift, cr.target, cr.t, self.ground, g.swing_h);
                    swing_tasks.push((j, p, pd, pdd, f64::NAN, 0.0));
                    plan_out.push([cr.target[0], cr.target[1], f64::NAN]);
                    if (cr.t > 0.6 * CRAWL_SWING_S && foot_fz[j] > 0.08 * mg) || cr.t >= CRAWL_SWING_S + 0.1 {
                        steps_taken += 1;
                        stance[j] = true;
                        g.crawl = None;
                    }
                    g.hold = [com[0], com[1]];
                    let (ex, ey) = (others[0] - com[0], others[1] - com[1]);
                    let elen = ex.hypot(ey);
                    let k = if elen > 0.14 { 0.14 / elen } else { 1.0 };
                    acc = [
                        25.0 * ex * k - 10.0 * com_vel[0],
                        25.0 * ey * k - 10.0 * com_vel[1],
                        acc[2],
                    ];
                } else if g.crawl.take().is_some() {
                    g.hold = [com[0], com[1]];
                }
                com_acc = acc;
                g.stance = stance;
                for j in 0..4 {
                    if stance[j] {
                        if let Some((sc, r)) = self.feet[j].sphere {
                            let p = add(sc, mv(&tr(&frames[self.feet[j].link].0), [0.0, 0.0, -r]));
                            contact_links.push((self.feet[j].link, p));
                        } else {
                            for p in &self.feet[j].points {
                                contact_links.push((self.feet[j].link, *p));
                            }
                        }
                    }
                }
                sc.stance.extend_from_slice(&stance);
                dcm_out = [com[0] + com_vel[0] / omega, com[1] + com_vel[1] / omega];
                dcm_ref_out = dcm_out;
                vrp_out = [com[0], com[1]];
            }
        }
        let stance_out = &sc.stance;

        // ---- tasks ----
        // Centre of mass. An arm the caller commands is not used to correct it: its motion still moves the centre of
        // mass (the physics is the world's), and the legs and torso balance that, instead of the light arm being
        // pulled off its commanded angle.
        sc.commanded.clear();
        sc.commanded.extend(self.joint_index.iter().filter(|j| self.posture_cmd[j.1].is_some()).map(|j| j.2));
        let commanded = &sc.commanded;
        for k in 0..3 {
            let mut row = sc.rows.copy_of(&jcom[k]);
            for &d in commanded {
                row[d] = 0.0;
            }
            let kind = if k < 2 { TaskKind::ComXy } else { TaskKind::ComZ };
            tasks.push(row, com_acc[k] - jdot_com[k], 100.0, Support::Any, (kind, -jdot_com[k]));
        }
        self.telemetry.com_jdot_v = jdot_com;
        // A humanoid standing on both feet while an arm works holds its pelvis (where, above). The
        // centre of mass task alone leaves the arm's own acceleration to shove it (the arm's joints are kept out of that
        // task), and the legs, posture-weighted, realise only part of the correction: at the cold shelf Optimus's pelvis
        // was thrown 3 cm by the reach and crept 6.5 mm back while its hand closed on the tray's bar, a finger into the
        // tray. Held, it moves about a millimetre (`a_standing_humanoid_holds_its_pelvis_still_while_reaching`). The
        // DCM above aims for the same place, so the two agree at rest; balance stays the DCM's, and the hold lapses
        // when the centre of mass nears the edge of the feet. It outweighs an arm's own tracking: weighted below it, the
        // QP dropped the arm-dog's body 1 cm while its shoulder was at its torque limit (a falling body eases the
        // shoulder); held first, the arm lags instead.
        if let Some(hold) = pelvis_hold {
            let w_hold = if self.kind == Kind::Quadruped { 2500.0 } else { 1000.0 };
            for k in (0..3).filter(|&k| hold[k].is_finite()) {
                let mut row = sc.rows.zeroed(nv);
                row[k] = 1.0;
                tasks.push(
                    row,
                    400.0 * (hold[k] - base_pos[k]) - 40.0 * v[k],
                    w_hold,
                    Support::Dof(k),
                    (TaskKind::PelvisHold, 0.0),
                );
            }
        }
        // Base orientation: upright as when made, yaw following the command.
        if !turn_held {
            self.yaw_ref = wrap(self.yaw_ref + self.cmd[2] * dt);
        }
        if self.kind == Kind::Biped {
            // Heading between the feet's.
            let fy0 = yaw_of(&mm(&frames[self.feet[0].link].0, &tr(&self.feet[0].rot0))) + self.feet[0].yaw0;
            let fy1 = yaw_of(&mm(&frames[self.feet[1].link].0, &tr(&self.feet[1].rot0))) + self.feet[1].yaw0;
            let mid = fy0 + 0.5 * wrap(fy1 - fy0);
            self.yaw_ref = mid + wrap(self.yaw_ref - mid).clamp(-0.25, 0.25);
        }
        self.yaw_left = wrap(self.yaw_ref - base_yaw).abs();
        // Settled once no step is left to take and the body is done turning (the arm-dog, its feet on its place, was
        // still turning 27 mrad when the meal reached for the stock base, and the turn swung its arm 13 mm into the
        // pot); unsettled only by its next step or walk, not by an arm's swing deflecting it a few mrad.
        let gait_still = !moving && match &self.gait {
            Gait::Biped(g) => g.step.is_none() && !g.dock_wanted,
            Gait::Quad(g) => g.step.is_none() && g.crawl.is_none(),
        };
        let height_still = self.kind != Kind::Quadruped || self.planted_t >= QUAD_HEIGHT_SETTLE_S;
        if !gait_still {
            self.settled = false;
        } else if self.yaw_left < 0.006 && height_still {
            self.settled = true;
        }
        let r_des = mm(&rz(self.yaw_ref), &self.base_tilt0);
        let e_r = rotvec(&mm(&r_des, &tr(&base_rot)));
        // The base's angular rows give its angular velocity and are its orientation task's rows.
        let base_rows = self.rows_angular(&mut sc.rows, frames, 0);
        let w_base: [f64; 3] = core::array::from_fn(|k| jv(&base_rows[k]));
        // While an arm works with the body held (above), its orientation is held as firmly: the arm-dog's arm swinging
        // out to the stock base turned its body 31 mrad, and turned back the body swept the arm 13 mm into the pot.
        let (kr, dr, wr) = if pelvis_hold.is_some() { (400.0, 40.0, 1000.0) } else { (120.0, 22.0, 40.0) };
        let ba = bias_ang(0);
        for (k, row) in base_rows.into_iter().enumerate() {
            // A held turn (above) holds the yaw rate too: asked for the command's rate against a held heading, the body
            // settled some 0.09 rad ahead of it.
            let wdes = if k == 2 && !turn_held { self.cmd[2] } else { 0.0 };
            let kind = if k < 2 { TaskKind::BaseTilt } else { TaskKind::BaseYaw };
            tasks.push(
                row,
                kr * e_r[k] + dr * (wdes - w_base[k]) - ba[k],
                wr,
                Support::Chain(0),
                (kind, -ba[k]),
            );
        }
        // Stance feet held still: hard rows `J_foot q̈ = −k v_foot` (`J̇ v` neglected at walking speeds), one set per foot
        // (sole centre and rotation for a humanoid, the point for a quadruped), so no row depends on another.
        let eq_rows = &mut sc.eq_rows;
        for (i, f) in self.feet.iter().enumerate() {
            if !stance_out.get(i).copied().unwrap_or(false) {
                continue;
            }
            // A planted foot the floor does not yet carry is pressed down rather than held where it hovers; one with no
            // point on the floor at all is only asked (softly) to come down, flat, where it is.
            let unloaded = foot_fz.get(i).copied().unwrap_or(0.0) < 0.02 * mg;
            let touching = contact_links.iter().any(|(l, _)| *l == f.link);
            let pw = foot_world(f);
            let ba = bias_ang(f.link);
            // A rolling foot sphere's no-slip constraint is `d/dt (v(c) + ω × [0, 0, -r]) = 0`: the world offset
            // `[0, 0, -r]` does not rotate with the shank, so its velocity-product acceleration is `a_bias(c) +
            // α_bias × [0, 0, -r]`, without the material point's `ω × (ω × [0, 0, -r])` centripetal term.
            let bl = if let Some((sc, r)) = f.sphere {
                let bc = bias_lin(f.link, world_point(f.link, sc));
                [bc[0] - r * ba[1], bc[1] + r * ba[0], bc[2]]
            } else {
                bias_lin(f.link, pw)
            };
            // A sole tilted onto an edge comes down onto that edge as it is turned flat (below). Turned flat about its
            // centre with the centre held at its height, its loaded edge would have had to rise off the floor, and the
            // floor kept it tilted: Optimus, carrying the produce tray and stopping from a walk, stood 0.6 s on its left
            // heel with the toe 2 cm up, then on one front corner of its right sole, which turned 36° about that corner.
            // The descent is the height of the sole's centre over its lowest corner (less 1 mm: a flat sole is left be).
            let lift = if self.kind == Kind::Biped {
                let low = f.points.iter().map(|p| world_point(f.link, *p)[2]).fold(f64::INFINITY, f64::min);
                (pw[2] - low - 0.001).max(0.0)
            } else {
                0.0
            };
            for (k, row) in self.rows_point(&mut sc.rows, frames, f.link, pw).into_iter().enumerate() {
                let vel = jv(&row);
                let press = if k == 2 && unloaded { if touching { -2.0 } else { -3.0 } } else { 0.0 };
                let seat = if k == 2 { (SOLE_LEVEL * lift).min(0.1 * SOLE_LEVEL) } else { 0.0 };
                let b = (-10.0 * vel).clamp(-5.0, 5.0) + press - seat - bl[k];
                if touching {
                    eq_rows.push((row, b));
                    sc.eq_b0.push(-bl[k]);
                } else {
                    tasks.push(row, b, 200.0, Support::Chain(f.link), (TaskKind::Stance, -bl[k]));
                }
            }
            if self.kind == Kind::Biped {
                // A planted sole is turned flat (its tilt from the pose it was made in, yaw kept), so it rests on all
                // its corners rather than rolling on an edge.
                let r = frames[f.link].0;
                let rel = mm(&r, &tr(&f.rot0));
                let flat = mm(&rz(yaw_of(&rel)), &f.rot0);
                let tilt = rotvec(&mm(&flat, &tr(&r)));
                for (k, row) in self.rows_angular(&mut sc.rows, frames, f.link).into_iter().enumerate() {
                    let w = jv(&row);
                    let level = if k < 2 { (SOLE_LEVEL * tilt[k]).clamp(-SOLE_LEVEL / 3.0, SOLE_LEVEL / 3.0) } else { 0.0 };
                    let b = (-10.0 * w).clamp(-20.0, 20.0) + level - ba[k];
                    if touching {
                        eq_rows.push((row, b));
                        sc.eq_b0.push(-ba[k]);
                    } else {
                        tasks.push(row, b, 40.0, Support::Chain(f.link), (TaskKind::Stance, -ba[k]));
                    }
                }
            }
        }
        // Swing feet on their trajectories.
        for &(fi, p, pd, pdd, yaw, yawd) in swing_tasks.iter() {
            let f = &self.feet[fi];
            // A rolling foot sphere's bottom sits a constant `[0, 0, -r]` below its centre in the world frame, so its
            // world velocity and acceleration equal the sphere centre's without `ω × [0, 0, -r]` shank-pitch coupling.
            let (pw, ref_pt) = if let Some((sc, r)) = f.sphere {
                let c = world_point(f.link, sc);
                ([c[0], c[1], c[2] - r], c)
            } else {
                let pw = world_point(f.link, f.center);
                (pw, pw)
            };
            let bl = bias_lin(f.link, ref_pt);
            for (k, row) in self.rows_point(&mut sc.rows, frames, f.link, ref_pt).into_iter().enumerate() {
                let vel = jv(&row);
                tasks.push(
                    row,
                    pdd[k] + 250.0 * (p[k] - pw[k]) + 32.0 * (pd[k] - vel) - bl[k],
                    100.0,
                    Support::Chain(f.link),
                    (TaskKind::Swing, -bl[k]),
                );
            }
            if yaw.is_finite() {
                let rd = mm(&rz(yaw - f.yaw0), &f.rot0);
                let e = rotvec(&mm(&rd, &tr(&frames[f.link].0)));
                let ba = bias_ang(f.link);
                for (k, row) in self.rows_angular(&mut sc.rows, frames, f.link).into_iter().enumerate() {
                    let w = jv(&row);
                    let wd = if k == 2 { yawd } else { 0.0 };
                    tasks.push(
                        row,
                        150.0 * e[k] + 25.0 * (wd - w) - ba[k],
                        40.0,
                        Support::Chain(f.link),
                        (TaskKind::Swing, -ba[k]),
                    );
                }
            }
        }
        // Hands.
        let hand_active = refill(&mut sc.hand_active, false, self.hands.len());
        for (side, target) in self.hand.iter().enumerate() {
            let (Some(t), Some(&hl)) = (target, self.hands.get(side)) else { continue };
            hand_active[side] = true;
            let (pt, rt) = if t.base_frame {
                let hdg = rz(base_yaw);
                (add([base_pos[0], base_pos[1], 0.0], mv(&hdg, t.p)), mm(&hdg, &t.r))
            } else {
                (t.p, t.r)
            };
            let pw = frames[hl].1;
            let bl = bias_lin(hl, pw);
            for (k, row) in self.rows_point(&mut sc.rows, frames, hl, pw).into_iter().enumerate() {
                let vel = jv(&row);
                tasks.push(
                    row,
                    250.0 * (pt[k] - pw[k]) - 32.0 * vel - bl[k],
                    30.0,
                    Support::Chain(hl),
                    (TaskKind::Hands, -bl[k]),
                );
            }
            let e = rotvec(&mm(&rt, &tr(&frames[hl].0)));
            let ba = bias_ang(hl);
            for (k, row) in self.rows_angular(&mut sc.rows, frames, hl).into_iter().enumerate() {
                let w = jv(&row);
                tasks.push(
                    row,
                    60.0 * e[k] - 15.0 * w - ba[k],
                    3.0,
                    Support::Chain(hl),
                    (TaskKind::Hands, -ba[k]),
                );
            }
        }
        // Posture: every joint toward its nominal angle (weaker on the legs, which the tasks above move).
        let arm_walking = self.kind == Kind::Quadruped && (moving || stepping);
        let at_work = self.kind == Kind::Biped && self.posture_cmd.iter().any(Option::is_some);
        // Which arms (left, right) have a joint at a commanded posture: those are at work, not free.
        let mut arm_at_work = [false; 2];
        for (li, l) in self.model.links().iter().enumerate() {
            let (Some(qa), true) = (self.model.qpos_adr(li), l.joint().is_scalar()) else {
                continue;
            };
            let c = self.posture_class[li];
            if at_work && c.arm && self.posture_cmd[qa].is_some() {
                arm_at_work[0] |= c.left;
                arm_at_work[1] |= c.right;
            }
        }
        for (li, l) in self.model.links().iter().enumerate() {
            let (Some(d), Some(qa), true) = (self.model.dof_adr(li), self.model.qpos_adr(li), l.joint().is_scalar()) else { continue };
            if self.col[d].is_none() {
                continue;
            }
            let PostureClass { leg, knee, arm, left, right } = self.posture_class[li];
            let arm_driven = self.hands.iter().enumerate().any(|(side, _)| {
                hand_active.get(side).copied().unwrap_or(false)
                    && arm
                    && (self.kind == Kind::Quadruped || if side == 0 { left } else { right })
            });
            let mut row = sc.rows.zeroed(nv);
            row[d] = 1.0;
            // (The joint's posture rate is looked up only for a commanded joint.)
            if let Some(target) = self.posture_cmd[qa]
                && let Some(&(.., rate)) = self.joint_index.iter().find(|j| j.1 == qa)
            {
                // A commanded arm joint: its reference moves toward the command at the posture rate, and the joint
                // tracks the reference stiffly (about 7 Hz, near-critically damped) with its rate fed forward. The
                // arm-dog walking moves its arm more gently: re-posed 0.2 rad at a time as it trotted with the stock
                // base, the swinging pot set it running sideways, and it fell.
                let rate = if arm_walking { rate.min(QUAD_WALKING_ARM_RATE) } else { rate };
                let r = self.posture_ref[qa].get_or_insert(q[qa]);
                let step = (target - *r).clamp(-rate * dt, rate * dt);
                *r += step;
                let r = *r;
                tasks.push(
                    row,
                    2000.0 * (r - q[qa]) + 80.0 * (step / dt - v[d]),
                    20.0,
                    Support::Dof(d),
                    (TaskKind::UpperBody, 0.0),
                );
                continue;
            }
            self.posture_ref[qa] = None;
            let free_arm = at_work
                && arm
                && !arm_driven
                && !(left && arm_at_work[0])
                && !(right && arm_at_work[1]);
            if free_arm {
                let off = q[qa] - self.q_nom[qa];
                let swing = self.free_swing[qa]
                    .map_or(off.abs(), |s| s.min(off.abs()))
                    .max(FREE_ARM_SWING);
                self.free_swing[qa] = Some(swing);
                let headed = off + v[d] * FREE_ARM_LOOKAHEAD;
                if off.abs() > swing {
                    // A free arm past its edge (an overshoot): brought back to it.
                    let edge = self.q_nom[qa] + swing.copysign(off);
                    tasks.push(
                        row,
                        400.0 * (edge - q[qa]) - 40.0 * v[d],
                        20.0,
                        Support::Dof(d),
                        (TaskKind::UpperBody, 0.0),
                    );
                    continue;
                }
                if headed.abs() > swing && v[d] * headed > 0.0 {
                    // A free arm headed past its edge: slowed to stop there.
                    let gap = (swing - off * headed.signum()).max(0.01);
                    tasks.push(
                        row,
                        -v[d] * v[d].abs() / (2.0 * gap),
                        20.0,
                        Support::Dof(d),
                        (TaskKind::UpperBody, 0.0),
                    );
                    continue;
                }
            } else {
                self.free_swing[qa] = None;
            }
            let w = if arm_driven { 0.05 } else if knee { 0.5 } else if leg { 0.02 } else { 2.0 };
            let kind = if leg || knee {
                TaskKind::Legs
            } else {
                TaskKind::UpperBody
            };
            tasks.push(
                row,
                40.0 * (self.q_nom[qa] - q[qa]) - 12.0 * v[d],
                w,
                Support::Dof(d),
                (kind, 0.0),
            );
        }

        // ---- QP ----
        // Unknowns: q̈ of the selected dofs, then each contact point's force in units of the robot's weight (so both
        // blocks are of order one).
        let ns = self.sel.len();
        let nc = contact_links.len();
        let n = ns + 3 * nc;
        let fs = mg;
        #[cfg(not(target_arch = "wasm32"))]
        {
            sc.force_unit_n = fs;
        }
        let n_act = self.sel.iter().filter(|&&d| d >= 6).count();
        let n_eq = eq_rows.len();
        // A humanoid walking forward, its hands free, keeps each foot's twist within the twist box (`twist_box`):
        // turning in place, docking and working with its hands it has its feet's whole friction.
        let twist_on = self.twist_box
            && self.kind == Kind::Biped
            && moving
            && self.cmd[0].abs() > 0.05
            && self.hand.iter().all(Option::is_none);
        let n_twist = if twist_on {
            2 * self
                .feet
                .iter()
                .filter(|f| contact_links.iter().filter(|(l, _)| *l == f.link).count() >= 2)
                .count()
        } else {
            0
        };
        let rows_m = 6 + n_act + n_eq + 4 * nc + n_twist;
        // (Summed through slices: indexed through the buffers' `Vec`s, every element's add reloaded the buffer's
        // address and length. `w · aᵢ` is the left product of both `w · aᵢ · b` and `w · aᵢ · aⱼ`.)
        let hess: &mut [f64] = refill(&mut sc.hess, 0.0, n * n);
        let lin: &mut [f64] = refill(&mut sc.lin, 0.0, n);
        let nz = &mut sc.nz;
        for (((a, &b), &w), &at) in tasks.a.iter().zip(&tasks.b).zip(&tasks.w).zip(&tasks.at) {
            // The row's nonzero QP columns, in column order: a row is zero outside its support, so the support's
            // columns give the same list a scan of every column would.
            nz.clear();
            let mut take = |c: usize, d: usize| {
                if a[d] != 0.0 {
                    nz.push((c, a[d]));
                }
            };
            match at {
                Support::Any => self.sel.iter().enumerate().for_each(|(c, &d)| take(c, d)),
                Support::Chain(link) => self.chain_cols[link].iter().for_each(|&(c, d)| take(c, d)),
                Support::Dof(d) => {
                    if let Some(c) = self.col[d] {
                        take(c, d);
                    }
                }
            }
            for &(ci, ai) in nz.iter() {
                let wa = w * ai;
                lin[ci] -= wa * b;
                let hrow = &mut hess[ci * n..(ci + 1) * n];
                for &(cj, aj) in nz.iter() {
                    hrow[cj] += wa * aj;
                }
            }
        }
        // Regularisation relative to the strongest task: FrankenSim's QP treats a Hessian whose smallest squared pivot
        // is below 1e-6 of its largest as singular and falls back to slow proximal rounds.
        let max_diag = (0..ns).map(|c| hess[c * n + c]).fold(1.0, f64::max);
        let reg = (1e-4 * max_diag).max(1e-3);
        for c in 0..ns {
            hess[c * n + c] += reg;
        }
        for c in ns..n {
            hess[c * n + c] += reg;
        }
        // Each contact point's offset from its foot's sole centre, for the feet's planned yaw moments.
        sc.arms.clear();
        sc.arms.extend(
            contact_links
                .iter()
                .map(|&(link, p)| match self.feet.iter().position(|f| f.link == link) {
                    Some(i) => {
                        let w = world_point(link, p);
                        [w[0] - feet_centers[i][0], w[1] - feet_centers[i][1]]
                    }
                    None => [0.0; 2],
                }),
        );
        // Contact Jacobians (world axes), nv each.
        let jc = &mut sc.jc;
        let rows = &mut sc.rows;
        jc.extend(contact_links.iter().map(|&(link, p)| self.rows_point(rows, frames, link, world_point(link, p))));
        let a_rows = refill(&mut sc.a_rows, 0.0, rows_m * n);
        let lo = refill(&mut sc.lo, f64::NEG_INFINITY, rows_m);
        let hi = refill(&mut sc.hi, f64::INFINITY, rows_m);
        let torque_rows = &mut sc.torque_rows;
        torque_rows.clear();
        for &d in &self.sel {
            if d >= 6 {
                torque_rows.push((6 + torque_rows.len(), d));
            }
        }
        // Base dynamics rows (equalities), then torque rows.
        // (Rows are written through slices of the row and of `M`'s row: indexed whole, every element paid for its
        // address arithmetic and two bounds checks.)
        let fill_dyn = |row: usize, d: usize, a_rows: &mut [f64]| {
            let (accel, forces) = a_rows[row * n..(row + 1) * n].split_at_mut(ns);
            let m_d = &m[d * nv..(d + 1) * nv];
            for (a, &dj) in accel.iter_mut().zip(&self.sel) {
                *a = m_d[dj];
            }
            for (f, jk) in forces.as_chunks_mut::<3>().0.iter_mut().zip(jc.iter()) {
                for axis in 0..3 {
                    f[axis] = -jk[axis][d] * fs;
                }
            }
        };
        for d in 0..6 {
            fill_dyn(d, d, a_rows);
            lo[d] = -h[d];
            hi[d] = -h[d];
        }
        for &(row, d) in torque_rows.iter() {
            fill_dyn(row, d, a_rows);
            lo[row] = -self.effort[d] - h[d];
            hi[row] = self.effort[d] - h[d];
        }
        let mut r = 6 + n_act;
        for (row, b) in eq_rows.iter() {
            for (a, &d) in a_rows[r * n..r * n + ns].iter_mut().zip(&self.sel) {
                *a = row[d];
            }
            lo[r] = *b;
            hi[r] = *b;
            r += 1;
        }
        for k in 0..nc {
            let (fx, fy, fz) = (ns + 3 * k, ns + 3 * k + 1, ns + 3 * k + 2);
            for (cx, sgn) in [(fx, 1.0), (fx, -1.0), (fy, 1.0), (fy, -1.0)] {
                a_rows[r * n + cx] = sgn;
                a_rows[r * n + fz] = -MU_PLAN;
                hi[r] = 0.0;
                r += 1;
            }
        }
        if twist_on {
            r = twist_box(
                a_rows,
                hi,
                r,
                (n, ns),
                &self.feet,
                (&contact_links[..], &sc.arms),
                &self.foot_cop,
            );
        }
        debug_assert_eq!(r, rows_m);
        let lower = refill(&mut sc.lower, f64::NEG_INFINITY, n);
        let upper = refill(&mut sc.upper, f64::INFINITY, n);
        // Joint limits as acceleration bounds: no joint is planned past its stop (less a 0.02 rad margin) within the
        // next 80 ms. The world holds the stops with constraint rows; a QP that ignored them would plan motion the
        // stops then refuse (a straight knee, for one, pushed into hyperextension).
        for (c, &d) in self.sel.iter().enumerate() {
            let Some((qa, lo_q, hi_q)) = self.qlim[d] else { continue };
            let horizon = 0.08;
            let reach = |target: f64| 2.0 * (target - q[qa] - v[d] * horizon) / (horizon * horizon);
            let lo = reach(lo_q + 0.02).clamp(-2000.0, 2000.0);
            let hi = reach(hi_q - 0.02).clamp(-2000.0, 2000.0);
            let (lo, hi) = if lo <= hi { (lo, hi) } else { (0.5 * (lo + hi), 0.5 * (lo + hi)) };
            lower[c] = lo;
            upper[c] = hi;
        }
        for k in 0..nc {
            lower[ns + 3 * k + 2] = 0.0;
            upper[ns + 3 * k + 2] = 4.0;
        }
        let size = (n, rows_m);
        let warm = self.last_size == size;
        if !self.qp.iter().any(|(s, _)| *s == size) {
            if self.qp.len() >= 8 {
                self.qp.remove(0);
            }
            self.qp.push((size, QpWorkspace::new(n, rows_m).map_err(err("QP workspace"))?));
        }
        let qpw = &mut self.qp.iter_mut().find(|(s, _)| *s == size).expect("qp").1;
        let problem = QpProblem::new(hess, lin).bounds(Some(lower), Some(upper)).constraints(a_rows, Some(lo), Some(hi));
        let key = StreamKey { seed: 7, kernel_id: 0x6b77_6263, tile: 0, iteration: 0 };
        let gate = &self.gate;
        // The solution lives in the arena only for the scope: it is copied out, into memory kept between periods.
        let solution = &mut sc.x;
        let (status, iterations) = self.pool.scope(|arena| {
            let cx = Cx::new(gate, arena, key, Budget::INFINITE, ExecMode::Deterministic);
            match solve_qp(&problem, qpw, if warm { QpStart::Warm } else { QpStart::Cold }, &cx) {
                Ok(rep) => {
                    #[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
                    if let Some(kernel) = self.stance_kernel.as_mut() {
                        kernel.solved(self.telemetry.qp_solves + 1, &rep);
                    }
                    solution.clear();
                    solution.extend_from_slice(rep.solution);
                    Ok((rep.status, rep.iterations))
                }
                Err(e) => Err(e),
            }
        }).map_err(err("QP"))?;
        let x = &sc.x;
        self.last_size = size;
        self.telemetry.qp_solves += 1;
        self.telemetry.qp_iterations = iterations;
        self.telemetry.qp_status.clear();
        let _ = write!(self.telemetry.qp_status, "{status:?}");
        let tau = refill(&mut sc.tau, 0.0, nv);
        let qdd = refill(&mut sc.qdd, 0.0, nv);
        if status == QpStatus::Optimal {
            for (c, &d) in self.sel.iter().enumerate() {
                qdd[d] = x[c];
            }
            self.telemetry.com_acc_qp = core::array::from_fn(|k| jcom[k].iter().zip(qdd.iter()).map(|(a, b)| a * b).sum());
            self.telemetry.force_plan =
                core::array::from_fn(|k| (0..nc).map(|i| x[ns + 3 * i + k]).sum::<f64>() * fs);
            let inertial = |d: usize| {
                let mut t = h[d];
                let m_d = &m[d * nv..(d + 1) * nv];
                for (&dj, &xc) in self.sel.iter().zip(&x[..ns]) {
                    t += m_d[dj] * xc;
                }
                t
            };
            #[cfg(all(feature = "stance-kernel", not(target_arch = "wasm32")))]
            let generated = self.stance_kernel.as_mut().is_some_and(|kernel| {
                kernel.apply(stance_kernel::Inputs {
                    gravity, contacts: contact_links, jacobian: jc, fractions: x[ns..].as_chunks::<3>().0,
                    force_unit_n: fs, joints: torque_rows, effort: &self.effort, velocity: v,
                    rows: a_rows, upper: hi, force_start: ns, first_face: 6 + n_act + n_eq,
                }, inertial, tau)
            });
            #[cfg(not(all(feature = "stance-kernel", not(target_arch = "wasm32"))))]
            let generated = false;
            if !generated {
                for &(_, d) in torque_rows.iter() {
                    let mut t = inertial(d);
                    for (jk, f) in jc.iter().zip(x[ns..].as_chunks::<3>().0) {
                        for axis in 0..3 {
                            t -= jk[axis][d] * f[axis] * fs;
                        }
                    }
                    tau[d] = t.clamp(-self.effort[d], self.effort[d]);
                }
            }
        } else {
            // No solution this period: gravity and Coriolis compensation, the servos holding the posture.
            self.telemetry.qp_failures += 1;
            for &(_, d) in torque_rows.iter() {
                tau[d] = h[d].clamp(-self.effort[d], self.effort[d]);
            }
        }
        let optimal = status == QpStatus::Optimal;
        foot_forces(
            &self.feet,
            (&contact_links[..], &sc.arms),
            optimal.then(|| &x[ns..]),
            fs,
            &mut self.telemetry.foot_force_plan,
        );
        foot_cops(
            &self.feet,
            (&contact_links[..], &sc.arms),
            optimal.then(|| &x[ns..]),
            &mut self.foot_cop,
        );
        if let (Some(probe), true) = (self.probe.as_mut(), optimal) {
            let parts = QpParts {
                hess: &hess[..],
                lin: &lin[..],
                lower: &lower[..],
                upper: &upper[..],
                a_rows: &a_rows[..],
                lo: &lo[..],
                hi: &hi[..],
                eq0: 6 + n_act,
                fs,
            };
            probe.run(
                &parts,
                &*tasks,
                &sc.eq_b0,
                (&self.sel, &self.chain_cols, &self.col),
                (&self.feet, (&contact_links[..], &sc.arms)),
                &mut self.telemetry.foot_force_probe,
            )?;
        } else if self.probe.is_some() {
            self.telemetry.foot_force_probe.clear();
        }
        // Servo targets: where this acceleration takes each joint one period ahead (low gain); weak joints held at
        // their posture or gripper angle (ordinary gain).
        let q_des = &mut sc.q_des;
        q_des.clear();
        q_des.extend_from_slice(q);
        let kp = refill(&mut sc.kp, 0.0, nv);
        let kd = refill(&mut sc.kd, 0.0, nv);
        for (li, l) in self.model.links().iter().enumerate() {
            let (Some(d), Some(qa), true) = (self.model.dof_adr(li), self.model.qpos_adr(li), l.joint().is_scalar()) else { continue };
            if self.col[d].is_some() {
                q_des[qa] = q[qa] + v[d] * dt + 0.5 * qdd[d] * dt * dt;
                kp[d] = 0.2 * self.effort[d];
                kd[d] = 0.02 * self.effort[d];
                // The world's servo damps toward zero velocity (implicitly, at the next velocity): feed its damping of the
                // present velocity forward, so it only resists the change in velocity the QP did not plan.
                tau[d] += kd[d] * v[d];
            } else {
                let mut target = self.posture_cmd[qa].map_or(self.q_nom[qa], |c| self.posture_ref[qa].unwrap_or(c));
                for (side, dofs) in self.grip_dofs.iter().enumerate() {
                    if dofs.contains(&d) && self.gripper_closed.get(side).copied().unwrap_or(false) {
                        target = 1.1;
                    }
                }
                q_des[qa] = target;
                kp[d] = 4.0 * self.effort[d];
                kd[d] = 0.15 * self.effort[d];
            }
        }
        // The quadruped's jaw is a QP joint: its gripper command moves its posture target instead.
        if self.kind == Kind::Quadruped {
            if let Some(dofs) = self.grip_dofs.first() {
                for &d in dofs {
                    if let Some(li) = (0..self.model.link_count()).find(|&li| self.model.dof_adr(li) == Some(d)) {
                        if let Some(qa) = self.model.qpos_adr(li) {
                            self.q_nom[qa] = if self.gripper_closed[0] { 0.0 } else { 0.6 };
                        }
                    }
                }
            }
        }
        self.last_tau_max = tau.iter().fold(0.0, |a: f64, t| a.max(t.abs()));
        self.telemetry.tau_at_limit.clear();
        self.telemetry.tau_at_limit
            .extend((0..nv).filter(|&d| self.effort[d] > 0.0 && tau[d].abs() >= 0.99 * self.effort[d]));
        self.telemetry.qdd_plan.clear();
        self.telemetry.qdd_plan.extend_from_slice(qdd);
        world.set_controls(&self.id, tau, q_des, kp, kd)?;

        // Telemetry: slip of planted feet.
        let readback = world.slip_readback();
        self.telemetry.stance_now.resize(if readback { self.feet.len() } else { 0 }, None);
        for (i, f) in self.feet.iter().enumerate() {
            let planted = stance_out.get(i).copied().unwrap_or(false) && foot_fz[i] > 0.05 * mg;
            let c = foot_world(f);
            let slip_now = match (planted, self.slip_ref[i].as_mut()) {
                (true, None) => {
                    self.slip_ref[i] = Some(SlipRef { pos: [c[0], c[1]], rot: frames[f.link].0, slip: [0.0, 0.0] });
                    0.0
                }
                (true, Some(sr)) => {
                    let s = if let Some((_, r)) = f.sphere {
                        let dtheta = rotvec(&mm(&frames[f.link].0, &tr(&sr.rot)));
                        sr.slip[0] += (c[0] - sr.pos[0]) - r * dtheta[1];
                        sr.slip[1] += (c[1] - sr.pos[1]) + r * dtheta[0];
                        sr.pos = [c[0], c[1]];
                        sr.rot = frames[f.link].0;
                        sr.slip[0].hypot(sr.slip[1])
                    } else {
                        ((c[0] - sr.pos[0]).powi(2) + (c[1] - sr.pos[1]).powi(2)).sqrt()
                    };
                    self.telemetry.max_slip = self.telemetry.max_slip.max(s);
                    s
                }
                (false, _) => {
                    self.slip_ref[i] = None;
                    0.0
                }
            };
            if readback {
                // Taken every period: what a swinging foot brushed the floor with is no stance's.
                let floor = world.take_foot_floor(range.start + f.link);
                if planted {
                    let time = world.time();
                    let st = self.telemetry.stance_now[i].get_or_insert(Stance {
                        foot: i, from: time, to: time, at: [c[0], c[1]], slip_m: 0.0, floor: FootFloor::EMPTY,
                    });
                    st.to = time;
                    let s = if f.sphere.is_some() { slip_now } else { (c[0] - st.at[0]).hypot(c[1] - st.at[1]) };
                    st.slip_m = st.slip_m.max(s);
                    st.floor.add(&floor);
                } else if !stance_out.get(i).copied().unwrap_or(false) {
                    // (A landing foot that bounces, unloaded for a period or two, is still in the same stance.)
                    self.telemetry.stances.extend(self.telemetry.stance_now[i].take());
                }
            }
        }
        self.telemetry.com = com;
        self.telemetry.com_vel = com_vel;
        self.telemetry.com_acc_des = com_acc;
        self.telemetry.dcm = dcm_out;
        self.telemetry.dcm_ref = dcm_ref_out;
        self.telemetry.vrp = vrp_out;
        // This period's lists become the telemetry's; the telemetry's last ones come back as buffers for the next period.
        std::mem::swap(&mut self.telemetry.stance, &mut sc.stance);
        std::mem::swap(&mut self.telemetry.plan, &mut sc.plan);
        std::mem::swap(&mut self.telemetry.foot_fz, &mut sc.foot_fz);
        self.telemetry.feet_pos.clear();
        self.telemetry.feet_pos.extend_from_slice(feet_centers);
        {
            let n = feet_centers.len().max(1) as f64;
            let o = mv(&rz(base_yaw), [rest_off[0], rest_off[1], 0.0]);
            self.telemetry.station = [
                feet_centers.iter().map(|p| p[0]).sum::<f64>() / n + o[0],
                feet_centers.iter().map(|p| p[1]).sum::<f64>() / n + o[1],
            ];
        }
        self.telemetry.contact_points.clear();
        self.telemetry.contact_points
            .extend(self.feet.iter().map(|f| contact_links.iter().filter(|(l, _)| *l == f.link).count()));
        self.telemetry.steps_taken += steps_taken;
        let _ = (&self.actuated, &self.hips);
        self.scratch = sc;
        Ok(())
    }

    /// The last completed update's problem, without access to the live warm start or world.
    /// Before the first update or after an update error there are no rows to replay.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn last_stance_qp(&self) -> Option<StanceQp<'_>> {
        let sc = &self.scratch;
        if sc.lin.is_empty() {
            return None;
        }
        let first = 6 + sc.torque_rows.len() + sc.eq_rows.len();
        Some(StanceQp {
            problem: QpProblem::new(&sc.hess, &sc.lin)
                .bounds(Some(&sc.lower), Some(&sc.upper))
                .constraints(&sc.a_rows, Some(&sc.lo), Some(&sc.hi)),
            force_start: self.sel.len(),
            force_unit_n: sc.force_unit_n,
            friction_rows: first..first + 4 * sc.contact_links.len(),
            torque_rows: &sc.torque_rows,
        })
    }

    /// The posture the controller returns to (the configuration it was made in).
    #[must_use]
    pub fn q_nominal(&self) -> &[f64] {
        &self.q_nom
    }

    /// Largest joint torque magnitude sent last period [N·m].
    #[must_use]
    pub fn last_tau_max(&self) -> f64 {
        self.last_tau_max
    }

    /// Where the body rests over the middle of its feet, forward and left in its heading frame [m]: as learnt standing
    /// with no arm held (a humanoid's pelvis rests some 3.5 cm behind the middle of its feet), else where its centre of
    /// mass would be over that middle.
    #[must_use]
    pub fn rest_offset(&self) -> [f64; 2] {
        let fallback = [-self.com_base0[0], -self.com_base0[1]];
        match self.kind {
            Kind::Biped => self.pelvis_rest.unwrap_or(fallback),
            Kind::Quadruped => self.quad_rest.map_or(fallback, |r| [r[0], r[1]]),
        }
    }

    /// Whether the robot is standing still (no step in progress).
    #[must_use]
    pub fn is_standing(&self) -> bool {
        // Not while it still means to step: a humanoid with a docking step pending, or the arm-dog crawling onto its
        // place. Between two crawl steps all four feet are down, and taken for standing the arm-dog was given its
        // pickup and reached out while it still had feet to seat, its arm dragged about by each crawl shift.
        // Nor while its body is still turning to its heading, nor (the arm-dog) before its feet have been still half a
        // second, its body still rising from its last crawl step (see `settled`).
        self.settled
    }
}

/// Step the world `dt` seconds with every controller acting each control period.
///
/// The control period is always exactly [`CONTROL_DT`] (two world substeps): the call runs whole periods until the
/// world's clock is within half a period of `time + dt`, so how a caller slices time never changes the motion.
pub fn step_controlled(world: &mut World, controllers: &mut [Controller], dt: f64) -> R<()> {
    let end = world.time() + dt;
    while world.time() + 0.5 * CONTROL_DT < end {
        for c in controllers.iter_mut() {
            c.update(world, CONTROL_DT)?;
        }
        world.step(CONTROL_DT)?;
    }
    Ok(())
}
