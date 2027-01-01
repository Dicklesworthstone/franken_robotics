//! The kitchen's physical world on FrankenSim.
//!
//! Dynamic bodies (robots, props, door leaves) live in one `fs_mbd` articulated forest and are advanced by
//! `step_discrete_metric_into` with [`ArticulatedIntegrator::DiscreteMetric`]: RNEA bias, CRBA, the implicit
//! `M + hD + h²K` metric with the robots' PD servos inside it, and compliant constraint rows solved in that metric.
//! Contacts come from `fs_contact::multiccd::collide_convex` (GJK/EPA with up to four-point face patches, analytic
//! kernels where they exist) between posed colliders. This module adds what FrankenSim leaves to its caller: the
//! world's bookkeeping, the broad phase, and turning contacts, joint limits and grasps into constraint rows.
//! Patrol fixtures follow the accepted motion of the scene's rack and hinges. Like a fixed wall, a prescribed
//! surface has no unknown dofs, but its point velocity enters all three contact rows.
//!
//! - Contact normal rows follow FrankenSim's robotics referee (workload H): impedance 0.9, time constant 20 ms,
//!   `aref = -B·vn - K·d·dist`.
//! - Friction: each substep is solved twice. The first solve has normal, limit and grasp rows; its normal forces
//!   bound the two friction rows of the second, final solve at `μ·f_n` each, with the normal force taken from the
//!   frictionless solve of the same step. A contact sliding faster than [`SLIP_ALIGN_MPS`] (relative to the surface
//!   it slides on, a moving fixture's own motion taken out) has its two rows turned in its tangent plane so that the
//!   first lies along its slip: sliding friction then opposes the slip at `μ·f_n` whatever its direction (the
//!   isotropic Coulomb cone), where two rows bounded on a fixed basis gave up to `√2·μ·f_n` at 45° and bent a sliding
//!   path toward the basis axes. A contact at rest keeps FrankenSim's basis (for the floor, the world's x and y axes),
//!   whose box of `μ·f_n` per axis is its static capacity (μ along an axis, up to `√2·μ` between them).
//! - Speculative contacts (continuous collision): each pair is queried with a margin that grows with the pair's
//!   closing speed over the substep. A separated contact gets a row that forbids closing faster than its gap allows
//!   within the substep (`J·v_next ≥ -gap/h`), so thin plates and doors are not tunnelled through.
//! - Joint limits: unilateral rows from 20 mrad inside each limit.
//! - Grasps: a weld between a robot link and a prop: three point rows and three rotation rows, bilateral.

use std::collections::{BTreeMap, BTreeSet};

use fs_contact::multiccd::{
    ColliderPose, ColliderShape, ContactPoint, ContactQuery, ConvexHull, GeneralContactConfig, GjkEpaScratch,
    PosedConvexCollider, collide_convex,
};
use fs_ga::{Mat3, Quat, Twist, Vec3, Wrench};
use fs_ga::lie::{Se3, So3};
use fs_io::urdf::UrdfParseOptions;
use fs_mbd::articulated::discrete_metric::{
    ArticulatedIntegrator, CompliantConstraintRow, DiscreteMetricInputs, DiscreteMetricWorkspace,
    step_discrete_metric_from_mass_into,
};
use fs_mbd::articulated::tree_sparse::{crba_into, crba_into_masked};
use fs_mbd::articulated::{
    ArticulatedModel, ArticulatedWorkspace, BaseState, JointKind, JointLimitPolicy, JointLimits, JointModel, Kinematics,
    Link, SpatialInertia,
    differentiate_pos_into, forward_kinematics_into, inverse_dynamics_into,
};
use fs_mbd_material::robot_import::{LoweredShape, RobotImportOptions, import_urdf_str};
use fs_query::gjk_epa::{CcdConfig, ConvexGeom, PosedConvex, ccd_query};

mod drives;
pub use drives::MotorDuty;

/// Contact normal impedance and time constant (FrankenSim robotics referee, workload H).
const D_IMP: f64 = 0.90;
const TIMECONST: f64 = 0.020;
const K_C: f64 = 1.0 / (D_IMP * D_IMP * TIMECONST * TIMECONST);
const B_C: f64 = 2.0 / (D_IMP * TIMECONST);
const R_NORMAL: f64 = 0.012;
const R_TANGENT: f64 = 0.018;
/// Grasp welds and joint limits: stiffer than contact, the same impedance law.
const R_WELD: f64 = 0.012;
const R_LIMIT: f64 = 0.004;
/// Smallest detection margin [m]; the speculative margin adds the pair's closing travel over the substep.
const MARGIN_MIN: f64 = 0.002;
/// How far past a moving pair's contact margin the narrow phase proves it separated [m]: the proof then stands until
/// the two geoms have moved, between them, that far (see `SepProof`).
const SEP_LOOKAHEAD: f64 = 0.03;
/// Slack on a separation proof [m], far above the rounding in the GJK bound and the motion bound.
const SEP_SLACK: f64 = 1e-6;
const MARGIN_MAX: f64 = 0.25;
/// The solver workspace's starting row capacity; it doubles on demand up to `ROW_CAP`. FrankenSim's dual solve keeps
/// two dense capacity² matrices, so capacity is memory: 2048 rows hold 64 MB (wasm has 4 GB in all).
const ROW_START: usize = 256;
const ROW_CAP: usize = 2048;
/// Rows kept free of contacts within [`ROW_CAP`], for joint limits and welds.
const ROW_RESERVE: usize = 256;
/// Contacts kept between any two things in a substep (see `World::cull_contacts`). A foot flat on the floor makes
/// four to six; eight leaves every ordinary contact alone.
const CONTACTS_PER_PAIR: usize = 8;
/// A joint-limit row engages this far inside the limit [rad or m].
const LIMIT_ENGAGE: f64 = 0.02;
/// A contact slipping faster than this [m/s] at the start of a substep has its friction rows aligned with its slip.
/// Slower, its rows keep FrankenSim's basis: a 1 m/s slide spends its last 15 µm there, a planted foot all of its stance.
const SLIP_ALIGN_MPS: f64 = 0.01;
/// Sleep thresholds for a passive damped fallen robot (`kp == 0`, `tau == 0`, no controller, resting on a surface).
/// Keeps every active, falling, or limb-settling robot awake until its root and all scalar joints stay still
/// continuously for [`ROBOT_SLEEP_TIME_S`], then freezes its tree via `tree_awake` and wakes it immediately on any
/// approaching body, moving fixture, command, load change, or grasp.
const ROBOT_SLEEP_LIN_MPS: f64 = 3e-3;
const ROBOT_SLEEP_ANG_RPS: f64 = 3e-2;
const ROBOT_SLEEP_JOINT_RPS: f64 = 5e-2;
const ROBOT_SLEEP_TIME_S: f64 = 0.4;

/// A world-frame result failed.
#[derive(Debug)]
pub struct WorldError(pub String);
impl std::fmt::Display for WorldError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl std::error::Error for WorldError {}
type R<T> = Result<T, WorldError>;
fn err<E: std::fmt::Debug>(what: &str) -> impl FnOnce(E) -> WorldError + '_ {
    move |e| WorldError(format!("{what}: {e:?}"))
}

/// A collider shape: an analytic primitive or one of the world's hulls.
#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Prim(ColliderShape),
    Hull(usize),
}

#[derive(Clone, Debug)]
struct GeomDef {
    /// Link index within its owner.
    link: usize,
    local: Se3,
    shape: Shape,
    /// Bounding radius about the geom's local origin [m].
    radius: f64,
    mu: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum OwnerKind {
    Robot,
    Prop,
    Door,
}

#[derive(Clone, Debug)]
struct Owner {
    id: String,
    kind: OwnerKind,
    links: Vec<Link>,
    joint_names: Vec<Option<String>>,
    geoms: Vec<GeomDef>,
    /// Current state in the owner's own (local) coordinates.
    q: Vec<f64>,
    v: Vec<f64>,
    /// Local link pairs that never collide (adjacent links, and pairs already touching in the imported pose).
    excludes: BTreeSet<(usize, usize)>,
    /// Passive spring (door closers): local dof, stiffness [N·m/rad], reference [rad], damping [N·m·s/rad].
    springs: Vec<(usize, f64, f64, f64)>,
    /// Consecutive still substeps (props) or simulated still time [s] (passive damped robots), and whether the owner
    /// sleeps (props: exact counter-gravity hold; passive damped robots: masked out via `tree_awake` with none of their
    /// contacts or joint limits in the solve until something moving comes within reach or commands them).
    still: usize,
    still_s: f64,
    asleep: bool,
}

#[derive(Clone, Debug)]
struct StaticGeom {
    pose: ColliderPose,
    shape: Shape,
    aabb: [f64; 6],
    mu: f64,
    /// The fixture it belongs to: a link's contacts with one fixture are culled together, however many boxes make it.
    group: usize,
}

/// A rigid assembly of boxes in one moving pivot frame, shared by all of a fixture's contacts.
/// The broad phase transforms a candidate into this frame once, even for a rack with hundreds of parts.
struct MovingFixture {
    id: usize,
    mu: f64,
    from: [f64; 4],
    to: [f64; 4],
    start: f64,
    duration: f64,
    boxes: Vec<([f64; 3], [f64; 3])>,
    lo: [f64; 3],
    hi: [f64; 3],
    radius: f64,
    pivot: ColliderPose,
    velocity: [f64; 3],
    yaw_rate: f64,
    speed_bound: f64,
}

impl MovingFixture {
    /// Evaluate from the accepted clock, never by incrementing a previous attempt. If the solver retries with
    /// two half-steps the first starts at the original pose and the second at the halfway pose.
    fn sample(&mut self, time: f64, h: f64) {
        let t = ((time - self.start) / self.duration).clamp(0.0, 1.0);
        let rate = (1.0 / self.duration).min((1.0 - t) / h);
        let delta = [0, 1, 2, 3].map(|k| self.to[k] - self.from[k]);
        self.velocity = [0, 1, 2].map(|k| rate * delta[k]);
        self.yaw_rate = rate * delta[3];
        self.speed_bound = norm(self.velocity) + self.yaw_rate.abs() * self.radius;
        let (s, c) = (self.from[3] + t * delta[3]).sin_cos();
        self.pivot = ColliderPose {
            position: [0, 1, 2].map(|k| self.from[k] + t * delta[k]),
            rotation: [[c, -s, 0.0], [s, c, 0.0], [0.0, 0.0, 1.0]],
        };
    }

    fn point_velocity(&self, point: [f64; 3]) -> [f64; 3] {
        let [x, y, _] = sub(point, self.pivot.position);
        let [vx, vy, vz] = self.velocity;
        [vx - self.yaw_rate * y, vy + self.yaw_rate * x, vz]
    }

    fn near(&self, centre: [f64; 3], reach: f64) -> bool {
        (0..3).all(|k| centre[k] + reach >= self.lo[k] && centre[k] - reach <= self.hi[k])
    }
}

/// Fixed geometry binned by its box on a grid of cubes, so a moving geom meets only the statics around it (a kitchen's
/// fixtures are some twenty thousand boxes, and a shelving unit's column holds hundreds of them, shelf over shelf).
#[derive(Clone, Debug, Default)]
struct StaticGrid {
    origin: [f64; 3],
    /// Cells along x, y and z.
    n: [usize; 3],
    /// Cell `(i, j, k)`, numbered `(k·ny + j)·nx + i`, holds `entries[start[cell]..start[cell + 1]]`, in static order.
    start: Vec<u32>,
    /// A static's index, and the first cell along each axis that its box is in.
    entries: Vec<(u32, [u16; 3])>,
    /// Each static's box (`StaticGeom::aabb`), by index: what the narrow phase reads of the statics it meets, close
    /// together.
    aabb: Vec<[f64; 6]>,
}

/// The grid's cell [m]: about a hand's width, a shelf's height.
const STATIC_CELL: f64 = 0.25;
/// Most cells along x and y (100 m), and along z (4 m); farther statics share the edge cells.
const STATIC_CELLS_XY: usize = 400;
const STATIC_CELLS_Z: usize = 16;

impl StaticGrid {
    /// The cell along `axis` of a coordinate: it never decreases as the coordinate grows.
    fn cell(&self, axis: usize, x: f64) -> usize {
        (((x - self.origin[axis]) / STATIC_CELL).floor().max(0.0) as usize).min(self.n[axis].saturating_sub(1))
    }
}

/// One contact of the last step, for readback.
#[derive(Clone, Copy, Debug)]
pub struct ContactRecord {
    /// Global link of each side, or `-1` for the static world.
    pub link_a: i64,
    pub link_b: i64,
    pub point: [f64; 3],
    /// From a toward b.
    pub normal: [f64; 3],
    pub distance: f64,
    /// Normal and two friction forces [N] (on b; a takes the opposite).
    pub force: [f64; 3],
    pub tangent1: [f64; 3],
    pub tangent2: [f64; 3],
}

/// What one owner's contacts did over every substep since it was last read ([`World::take_bumper`]): the strongest
/// total contact force between it and any one other body, and the contact impulse.
///
/// A body pair is one of the owner's links and one other thing: a link of another owner, another link of its own, or one
/// fixture of the static world. The pair's force in a substep is the magnitude of the sum of its contact forces over all
/// of its points: a box pressed flat on a wall by 50 N reads 50 N, not the 12.5 N on each of its four corners. What the
/// owner stands on is never counted: the floor plane, and a fixture's upward face (|n_z| > 0.7) under a foot link
/// (`ankle`, `toe`, `foot`, `shank` or `sole` in its name) or touched within 5 cm of the floor (the rule the page's
/// bumper has always used, `web/src/kitchen/world_fleet.ts`).
///
/// Every substep counts, halved ones too (the accumulator is filled at the end of each substep that succeeds): an impact
/// that lasts one substep of a 1/30 s tick is in the tick's reading whichever substep it falls in. Contact rows stop a
/// closing velocity within one substep, so an impact's peak force scales as 1/h while its impulse converges:
/// `substep_s` is the substep the peak was read in, and `impulse_ns` is the measure that does not depend on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Bumper {
    /// The strongest pair force with anything but the owner itself [N], the owner's link in that pair (a global link
    /// index, −1 when there was none), the other side (a global link index, or −1 for the static world), the pair's
    /// point (its points weighted by their normal forces), and the length of the substep it was read in [s].
    pub peak_n: f64,
    pub link: i64,
    pub other: i64,
    pub point: [f64; 3],
    pub substep_s: f64,
    /// The strongest pair force with anything but the owner itself in the last substep of the reading [N]: the force at
    /// the reading's instant.
    pub last_n: f64,
    /// Σ h·|F| over every substep and every pair with anything but the owner itself [N·s].
    pub impulse_ns: f64,
    /// The strongest pair force between two of the owner's own links [N], and those two links (−1 when none).
    pub self_peak_n: f64,
    pub self_link: i64,
    pub self_other: i64,
    /// Simulated time [s] and substeps the reading covers, and the shortest of those substeps [s] (0 when none).
    pub span_s: f64,
    pub substeps: usize,
    pub min_substep_s: f64,
}

impl Bumper {
    /// A reading of no substeps.
    pub const EMPTY: Self = Self {
        peak_n: 0.0, link: -1, other: -1, point: [0.0; 3], substep_s: 0.0, last_n: 0.0, impulse_ns: 0.0, self_peak_n: 0.0,
        self_link: -1, self_other: -1, span_s: 0.0, substeps: 0, min_substep_s: 0.0,
    };
}

/// How close to the floor a fixture's upward face counts as ground for [`Bumper`] [m].
const BUMPER_GROUND_M: f64 = 0.05;

/// A patch of the floor with a friction of its own: wet, greasy or frosted. Inside the rectangle `bounds` a contact with
/// the floor plane has the zone's `mu`, whatever the friction of what touches it; the pair rule used everywhere else
/// (the larger of the two frictions) cannot be lowered by a slippery floor, and a film between the two decides for both.
/// Near the edge the friction runs from the pair's dry value to the zone's over a band `width` wide that begins `outer`
/// outside the rectangle, straight, or along a smoothstep (`smooth`). Where zones overlap the lowest friction holds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FloorZone {
    /// `[x0, y0, x1, y1]` in the world [m].
    pub bounds: [f64; 4],
    pub mu: f64,
    pub outer: f64,
    pub width: f64,
    pub smooth: bool,
}

impl FloorZone {
    /// The friction at floor point `(x, y)` of a pair whose dry friction is `dry`.
    #[must_use]
    pub fn mu_at(&self, x: f64, y: f64, dry: f64) -> f64 {
        let [x0, y0, x1, y1] = self.bounds;
        let dx = (x0 - x).max(x - x1);
        let dy = (y0 - y).max(y - y1);
        let distance = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0);
        let t = ((self.outer - distance) / self.width).clamp(0.0, 1.0);
        if self.smooth { dry + (self.mu - dry) * t * t * (3.0 - 2.0 * t) } else { dry + (self.mu - dry) * t }
    }

    fn check(self) -> R<Self> {
        let Self { bounds: b, mu, outer, width, .. } = self;
        if b.iter().any(|x| !x.is_finite()) || b[2] <= b[0] || b[3] <= b[1] || !mu.is_finite() || mu < 0.0
            || !outer.is_finite() || outer < 0.0 || !width.is_finite() || width <= 0.0
        {
            return Err(WorldError("invalid floor zone bounds, friction or edge".into()));
        }
        Ok(self)
    }
}

/// A foot counts as loaded, and its friction is read, above this share of its robot's weight (the controller's own
/// threshold for a planted foot).
const FOOT_LOADED: f64 = 0.05;

/// What one link's contacts with the floor plane did over the substeps since it was last read
/// ([`World::take_foot_floor`], while [`World::set_slip_readback`] is on), counting only the substeps in which the floor
/// carried at least 5 % of the robot's weight on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FootFloor {
    /// Simulated time loaded [s], and the normal impulse taken over it [N·s].
    pub loaded_s: f64,
    pub normal_ns: f64,
    /// The largest friction utilisation of a substep: |Σ f_t| / Σ μ·f_n over the link's floor contacts. A sliding foot
    /// is at 1. It reads over 1 in a substep whose normal force came out smaller than the friction was bounded by (the
    /// bound is `μ·f_n` of the substep's first, frictionless solve): up to 2, read under a G1 falling on a floor of 0.14.
    pub peak_use: f64,
    /// The lowest friction met under the link (infinite when it was never loaded).
    pub mu_min: f64,
    /// How far the link's contact points slid on the floor [m], and for how long [s]: the mean speed of its points
    /// across the floor, weighted by their normal forces, over the substeps it exceeded [`SLIP_ALIGN_MPS`] (slower is
    /// the creep of a compliant contact at rest).
    pub slide_m: f64,
    pub slide_s: f64,
}

impl FootFloor {
    /// A reading of no substeps.
    pub const EMPTY: Self =
        Self { loaded_s: 0.0, normal_ns: 0.0, peak_use: 0.0, mu_min: f64::INFINITY, slide_m: 0.0, slide_s: 0.0 };

    /// This reading and then `next`, as one.
    pub fn add(&mut self, next: &Self) {
        self.loaded_s += next.loaded_s;
        self.normal_ns += next.normal_ns;
        self.peak_use = self.peak_use.max(next.peak_use);
        self.mu_min = self.mu_min.min(next.mu_min);
        self.slide_m += next.slide_m;
        self.slide_s += next.slide_s;
    }
}

/// What a robot's joints delivered over the substeps since its readback was last taken ([`World::take_torques`], while
/// [`World::set_torque_readback`] is on): one entry per scalar joint, in [`World::owner_q_names`] order.
///
/// The torque a joint delivers is not what its controller commands. The world runs each joint's PD servo inside its
/// implicit integrator, so over a substep of length h a joint delivers τ = τ_ff + kp·(q_des − q − h·v′) − kd·v′: the
/// feedforward τ_ff, plus the servo force the discrete-metric step applies (`fs_mbd`'s `act_stiffness` and
/// `act_damping` rows, the spring evaluated at the end of the substep), with q the joint's angle at the substep's start
/// and v′ its velocity at the end. For joints with an explicit drivetrain the readback instead gives the
/// actuator force used by the solve, including the implicit rotor correction and excluding carried loads.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TorqueReadback {
    /// Each joint's local dof index (the owner's dof order, root free joint first) and rated effort [N·m] (its URDF
    /// limit, 0 when it has none).
    pub dof: Vec<usize>,
    pub effort: Vec<f64>,
    /// Each joint's torque in the last substep [N·m].
    pub tau: Vec<f64>,
    /// The largest |τ| [N·m], and the largest |τ| / effort (0 without an effort).
    pub peak_tau: Vec<f64>,
    pub peak_ratio: Vec<f64>,
    /// Time with |τ| above the effort [s].
    pub over_s: Vec<f64>,
    /// Mechanical energy Σ |τ·v′|·h [J], and the largest mechanical power |τ·v′| [W].
    pub energy_j: Vec<f64>,
    pub peak_power_w: Vec<f64>,
    /// Simulated time [s] and substeps covered.
    pub span_s: f64,
    pub substeps: usize,
}

impl TorqueReadback {
    fn fresh(dof: Vec<usize>, effort: Vec<f64>) -> Self {
        let n = dof.len();
        Self {
            dof, effort, tau: vec![0.0; n], peak_tau: vec![0.0; n], peak_ratio: vec![0.0; n], over_s: vec![0.0; n],
            energy_j: vec![0.0; n], peak_power_w: vec![0.0; n], span_s: 0.0, substeps: 0,
        }
    }
}

/// A load an owner's link carries that is not a body of the world (a pot the kitchen's task layer has in a robot's
/// hands): its weight acts at a point of the link, as generalized forces Jᵀ·m·g each substep.
#[derive(Clone, Debug)]
struct LinkLoad {
    owner: usize,
    /// The link's index within its owner.
    link: usize,
    /// Where the weight acts, in the link's frame [m].
    point: [f64; 3],
    mass: f64,
}

#[derive(Clone, Copy, Debug)]
struct Grasp {
    owner_link: usize,
    prop_link: usize,
    /// Prop pose in the holding link's frame at the moment of grasp.
    link_from_prop: Se3,
    #[cfg(not(target_arch = "wasm32"))]
    last: Option<GraspSample>,
}

/// Final solve of a weld over [start_s, end_s]. Poses and body twists are
/// sampled where the solver formed its Jacobians, at the start of the substep.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone, Copy, Debug)]
pub struct GraspSample {
    pub start_s: f64,
    pub end_s: f64,
    pub world_from_wrist: Se3,
    pub world_from_prop: Se3,
    pub wrist_twist: Twist,
    pub prop_twist: Twist,
    /// Action on the prop, in world axes about the prop origin [N m, N].
    pub on_prop: Wrench,
}

#[cfg(not(target_arch = "wasm32"))]
impl GraspSample {
    /// Same action, expressed about the wrist origin in wrist axes. The
    /// reaction on the hand has the opposite sign.
    pub fn in_wrist(&self) -> R<Wrench> {
        let from_point = Se3::from_parts(So3::identity(), self.world_from_prop.translation()).map_err(err("point"))?;
        let wrist_from_point = self
            .world_from_wrist
            .inverse()
            .and_then(|inv| inv.compose(from_point))
            .map_err(err("wrist frame"))?;
        Ok(self.on_prop.transform_by(&wrist_from_point))
    }
}

#[derive(Clone, Copy, Debug)]
enum RowKind {
    Normal { contact: usize, gap: f64 },
    Friction { contact: usize, axis: usize },
    Limit { dist: f64 },
    /// A drive's speed limit: `J·v_next ≥ -vmax`.
    Speed { vmax: f64 },
    Weld { err: f64 },
}

#[derive(Clone, Copy, Debug)]
struct RowMeta {
    start: usize,
    len: usize,
    kind: RowKind,
    vel: f64,
}

/// A moving geom as the broad phase's sweep reads it.
#[derive(Clone, Copy, Debug)]
struct SweepGeom {
    /// Its sweep key: the low end of its bounding sphere's reach along x.
    key: f64,
    pos: [f64; 3],
    radius: f64,
    /// Its link's speed bound times `1 + radius` (the third part of its `geom_pose`).
    speed: f64,
    geom: usize,
    owner: usize,
    /// Its link's index within its owner.
    local: usize,
    asleep: bool,
}

/// A substep's working lists, kept from one substep to the next so that a substep allocates nothing once they have
/// grown: each is emptied and refilled where the substep used to build a new one (the broad phase's candidate list
/// alone grew through a dozen reallocations every substep).
#[derive(Default)]
struct SubstepScratch {
    /// Each moving geom's posed collider, its position, and its link's speed bound times `1 + radius`.
    geom_pose: Vec<(ColliderPose, [f64; 3], f64)>,
    order: Vec<usize>,
    keys: Vec<f64>,
    sweep: Vec<SweepGeom>,
    candidates: Vec<(usize, usize)>,
    normal_force: Vec<f64>,
    disp_passive: Vec<f64>,
    disp_act: Vec<f64>,
    applied: Vec<f64>,
    /// Written by the carried loads' Jacobians and never read.
    load_touched: Vec<usize>,
    index_of_row: Vec<usize>,
    cull_order: Vec<usize>,
    cull_keep: Vec<bool>,
    /// The substep's contacts that count for [`Bumper`]: their pair key and index, sorted to group each pair.
    bump_items: Vec<((usize, usize), usize)>,
    /// Per owner, its strongest non-self pair force this substep.
    bump_sub: Vec<f64>,
    /// Per tree, whether the discrete-metric solver integrates it on this substep (used only when a robot sleeps).
    tree_awake: Vec<bool>,
    /// Per owner, whether any of its links had a contact on this substep (gates passive damped robot sleep).
    owner_has_contact: Vec<bool>,
}

/// The compiled forest and its state.
struct Compiled {
    model: ArticulatedModel,
    link_owner: Vec<usize>,
    owner_link0: Vec<usize>,
    /// Per owner: for a robot, its link count `n` and an `n × n` table of the self pairs that may collide (true unless
    /// adjacent, grandparent or touching at import, as `Owner::excludes` lists them); none for other owners, whose
    /// links never collide with each other. Built once per compile: the broad phase used to look each pair up in the
    /// `BTreeSet`, and that lookup was the largest single cost in the substep's own code.
    self_pairs: Vec<Option<(usize, Vec<bool>)>>,
    /// Per link: a foot link by its name (see [`Bumper`]).
    foot_link: Vec<bool>,
    /// Per dof: its joint's rated effort [N·m] (its limit's; 0 for a dof without one).
    effort: Vec<f64>,
    /// Separation proofs of moving pairs. Each geom's odometer `odo` sums, substep by substep, the most any of its
    /// points moved (`|Δp| + r·2·sin(θ/2)`, r its shape's radius about its pose origin, θ the rotation between poses
    /// `prev`). A pair proven apart by GJK's lower bound `lb` stores `budget = lb + odo[a] + odo[b]` (index `a·n + b`,
    /// lower geom first; −∞ unproven): while `budget − odo[a] − odo[b]`, a lower bound on its distance now, stays above
    /// the contact margin, the pair has no contacts and `collide_convex` (whose distance is an upper bound) would
    /// return none, so skipping it changes nothing.
    ///
    /// Two geoms of one robot also keep a second budget, beside the first in `sep_budget` (`[world, root]`), on the
    /// odometers `rodo`: the same sums over the geoms' poses in their robot's root frame (`rprev`). A distance is the
    /// same in any rigid frame, so motion the two share (the whole robot walking or turning) does not use up that
    /// budget, and a pair stays proven while either budget holds. Its rotation term is `r·‖ΔR‖_F/√2`, the same
    /// `r·2·sin(θ/2)` without the cancellation of `3 − tr`.
    sep_budget: Vec<[f64; 2]>,
    odo: Vec<f64>,
    prev: Vec<Option<ColliderPose>>,
    rodo: Vec<f64>,
    rprev: Vec<Option<([f64; 9], [f64; 3])>>,
    /// For each moving pair GJK last failed to prove apart (by its `sep_budget` index): the two witness points that
    /// query returned, one in each shape, each in its own geom's frame. They stay points of their shapes as the geoms
    /// move, so their distance bounds the pair's distance from above (see `World::substep_once`).
    witness: BTreeMap<usize, ([f64; 3], [f64; 3])>,
    /// Each geom's shape radius about its pose origin.
    shape_rad: Vec<f64>,
    /// Each geom's shape inside a box in its own frame, as the box's centre and half extents (see `World::shape_box`).
    shape_box: Vec<([f64; 3], [f64; 3])>,
    /// Each geom's pose in its link, as a row-major rotation matrix and an offset (constant).
    geom_local: Vec<([f64; 9], [f64; 3])>,
    geoms: Vec<(usize, GeomDef)>,
    q: Vec<f64>,
    v: Vec<f64>,
    qn: Vec<f64>,
    vn: Vec<f64>,
    q_des: Vec<f64>,
    q_ref: Vec<f64>,
    kp: Vec<f64>,
    kd: Vec<f64>,
    tau: Vec<f64>,
    pk: Vec<f64>,
    pd: Vec<f64>,
    art: ArticulatedWorkspace,
    dm: DiscreteMetricWorkspace,
    /// The forest's forward kinematics at the present state `(q, v)` (`poses`, `twists`; `speeds` follow from the
    /// twists each substep), its bias forces there (Newton–Euler at zero joint acceleration under gravity, no external
    /// wrench, from the zero `zero_acc` and `no_wrench`) and its mass matrix (in `dm`'s raw mass), with whether each
    /// holds the present state yet. Each is a function of the state alone, computed at most once per state: by the
    /// substep that needs it, or earlier, when the controllers read their robots' parts of it each control period
    /// (`World::owner_dynamics_into`), and then the substep uses it as it is. A substep moving the state clears the
    /// flags; anything else that sets the state rebuilds this whole struct.
    poses: Vec<Se3>,
    /// Each link's pose as `link_rot` (row-major rotation matrix) and `link_pos` (origin), lowered from `poses` with
    /// them: every contact Jacobian walks a chain of these, and lowering a pose (its translation is a motor product)
    /// once per state serves them all.
    link_rot: Vec<[f64; 9]>,
    link_pos: Vec<[f64; 3]>,
    twists: Vec<Twist>,
    speeds: Vec<f64>,
    bias: Vec<f64>,
    zero_acc: Vec<f64>,
    no_wrench: Vec<Wrench>,
    kinematics_ready: bool,
    bias_ready: bool,
    mass_ready: bool,
    mass_full: bool,
    /// Commands are latched per owner and survive rebuilds.
    servo: Vec<bool>,
}

impl Compiled {
    /// Restore contact rows and wake a sleeping owner (clearing a prop's counter-gravity hold and invalidating masked CRBA).
    fn wake_owner(&mut self, owners: &mut [Owner], oi: usize) {
        let owner = &mut owners[oi];
        if owner.asleep {
            owner.asleep = false;
            owner.still = 0;
            owner.still_s = 0.0;
            if owner.kind == OwnerKind::Prop {
                let vg = self.model.dof_adr(self.owner_link0[oi]).expect("free root");
                self.tau[vg..vg + 3].fill(0.0);
            }
            self.mass_ready = false;
            self.mass_full = false;
        }
    }

    /// The forward kinematics of the present state into `poses` (and `link_rot`, `link_pos`) and `twists`, unless they
    /// hold it already.
    fn ensure_kinematics(&mut self) -> R<()> {
        if !self.kinematics_ready {
            let kin = forward_kinematics_into(&self.model, BaseState::stationary(Se3::identity()), &self.q, &self.v,
                &mut self.art).map_err(err("FK"))?;
            self.poses.copy_from_slice(kin.world_from_link);
            self.twists.copy_from_slice(kin.body_twist);
            for ((rot, pos), p) in self.link_rot.iter_mut().zip(&mut self.link_pos).zip(&self.poses) {
                *rot = p.rotation().matrix().m;
                *pos = v3(p.translation());
            }
            self.kinematics_ready = true;
        }
        Ok(())
    }

    /// The bias forces of the present state under `gravity` into `bias`, unless it holds them already.
    fn ensure_bias(&mut self, gravity: Vec3) -> R<()> {
        if !self.bias_ready {
            let id = inverse_dynamics_into(&self.model, BaseState::stationary(Se3::identity()), &self.q, &self.v,
                &self.zero_acc, gravity, &self.no_wrench, &mut self.art).map_err(err("bias"))?;
            self.bias.copy_from_slice(id.generalized_force);
            self.bias_ready = true;
        }
        Ok(())
    }

    /// The mass matrix of the present state into the solver workspace's raw mass, unless it holds it already.
    /// When `full` is false and a passive robot sleeps, computes CRBA only for awake trees (`crba_into_masked`).
    fn ensure_mass(&mut self, owners: &[Owner], full: bool) -> R<()> {
        if full {
            if !self.mass_full {
                crba_into(&self.model, &self.q, &mut self.art, self.dm.raw_mass_mut()).map_err(err("CRBA"))?;
                self.mass_ready = true;
                self.mass_full = true;
            }
            return Ok(());
        }
        if !self.mass_ready {
            let any_robot_asleep = owners.iter().any(|o| o.kind == OwnerKind::Robot && o.asleep);
            if any_robot_asleep {
                let mut mask = vec![true; self.model.tree_count()];
                for (oi, owner) in owners.iter().enumerate() {
                    if owner.kind == OwnerKind::Robot && owner.asleep
                        && let Some(tid) = self.model.tree_id(self.owner_link0[oi])
                    {
                        mask[tid] = false;
                    }
                }
                crba_into_masked(&self.model, &self.q, Some(&mask), &mut self.art, self.dm.raw_mass_mut())
                    .map_err(err("CRBA"))?;
                self.mass_full = false;
            } else {
                crba_into(&self.model, &self.q, &mut self.art, self.dm.raw_mass_mut()).map_err(err("CRBA"))?;
                self.mass_full = true;
            }
            self.mass_ready = true;
        }
        Ok(())
    }

    /// [`World::point_jacobian`] at the present poses along three directions at once (a contact's normal and two
    /// tangents), into three accumulators, the thirds of `acc`. One walk up the chain serves all three: each joint's
    /// term (an axis crossed with the lever arm, or a unit vector) is computed once and dotted with each direction, so
    /// each accumulator receives exactly the sums `point_jacobian` would add along its direction, in the same order.
    /// `touched` gets each dof once, as one call of `point_jacobian` would push it.
    fn point_jacobian3(&self, link: usize, p: [f64; 3], u: [[f64; 3]; 3], scale: f64, acc: &mut [f64],
        touched: &mut Vec<usize>) {
        let n = acc.len() / 3;
        let (a0, rest) = acc.split_at_mut(n);
        let (a1, a2) = rest.split_at_mut(n);
        let mut add = |d: usize, w: [f64; 3]| {
            a0[d] += scale * dot(u[0], w);
            a1[d] += scale * dot(u[1], w);
            a2[d] += scale * dot(u[2], w);
        };
        let mut cursor = Some(link);
        while let Some(a) = cursor {
            let l = &self.model.links()[a];
            if let Some(d) = self.model.dof_adr(a) {
                let r = sub(p, self.link_pos[a]);
                let m = self.link_rot[a];
                let col = |c: usize| [m[c], m[3 + c], m[6 + c]];
                match l.joint().kind() {
                    JointKind::Free => {
                        for c in 0..3 {
                            let mut e = [0.0; 3];
                            e[c] = 1.0;
                            add(d + c, e);
                            add(d + 3 + c, cross(col(c), r));
                            touched.push(d + c);
                            touched.push(d + 3 + c);
                        }
                    }
                    JointKind::Ball => {
                        for c in 0..3 {
                            add(d + c, cross(col(c), r));
                            touched.push(d + c);
                        }
                    }
                    JointKind::Revolute => {
                        let s = l.joint().motion_subspace().angular;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        add(d, cross(ax, r));
                        touched.push(d);
                    }
                    JointKind::Prismatic => {
                        let s = l.joint().motion_subspace().linear;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        add(d, ax);
                        touched.push(d);
                    }
                    _ => {}
                }
            }
            cursor = l.parent();
        }
    }
}

/// The kitchen's FrankenSim world.
pub struct World {
    substep: f64,
    gravity: [f64; 3],
    time: f64,
    floor: Option<(f64, f64)>,
    /// Patches of the floor with their own friction, and the patrol's grease spill (one more of them, set by itself).
    floor_zones: Vec<FloorZone>,
    floor_spill: Option<FloorZone>,
    /// Each global link's floor contacts since they were last taken, while the slip readback is on.
    slip_readback: bool,
    foot_floor: Vec<FootFloor>,
    drives: drives::Bank,
    owners: Vec<Owner>,
    statics: Vec<StaticGeom>,
    moving: Vec<MovingFixture>,
    /// The next fixture group a static is given.
    static_groups: usize,
    /// `statics` binned (rebuilt after a static is added), and a reused candidate list.
    static_grid: Option<StaticGrid>,
    static_cand: Vec<u32>,
    hulls: Vec<ConvexHull>,
    hull_radius: Vec<f64>,
    grasps: Vec<Grasp>,
    loads: Vec<LinkLoad>,
    commands: BTreeMap<usize, Command>,
    compiled: Option<Compiled>,
    scratch: GjkEpaScratch,
    contact_buf: Vec<ContactPoint>,
    /// Narrowphase queries FrankenSim refused, with the last refusal: a refused pair has no contact that substep.
    narrowphase_errors: usize,
    /// Moving-pair narrow-phase tests: contact queries run, separations proven by GJK, pairs skipped on a standing
    /// proof, and pairs whose shapes' own bounding spheres are apart.
    narrow_counts: [usize; 4],
    /// Moving-against-static narrow-phase tests, as `narrow_counts` counts the moving pairs': contact queries against
    /// statics run, statics met within a geom's reach that miss its own box, floor contact queries run, and floor tests
    /// a geom's own box settled (see `World::substep_once`).
    static_counts: [usize; 4],
    last_narrowphase_error: Option<String>,
    contacts: Vec<ContactRecord>,
    contact_mu: Vec<f64>,
    contact_links: Vec<(Option<usize>, Option<usize>)>,
    /// What each contact is between: two moving links, or a moving link and the floor or one static solid.
    contact_key: Vec<(usize, usize)>,
    /// Contacts dropped by [`CONTACTS_PER_PAIR`] or the row budget, so far.
    contacts_culled: usize,
    row_dofs: Vec<usize>,
    row_vals: Vec<f64>,
    rows: Vec<RowMeta>,
    acc: Vec<f64>,
    touched: Vec<usize>,
    /// `true`: two solves per substep (friction bounded by the same substep's normal forces). `false`: one solve,
    /// friction bounded by the previous substep's normal force at the nearest contact of the same pair.
    pub same_step_friction: bool,
    prev_normals: Vec<(i64, i64, [f64; 3], f64)>,
    split_substeps: usize,
    bufs: SubstepScratch,
    /// Per owner, its [`Bumper`] since it was last taken (kept through recompiles: it is a reading, not state).
    bumpers: Vec<Bumper>,
    /// Whether each substep reads back the torque each robot joint delivers, and per owner what it has read since the
    /// readback was last taken (robots only; see [`TorqueReadback`]).
    torque_readback: bool,
    torques: Vec<Option<TorqueReadback>>,
}

/// Servo targets and feedforward for one owner, in its local coordinates.
#[derive(Clone, Debug, Default)]
struct Command {
    q_des: Vec<f64>,
    kp: Vec<f64>,
    kd: Vec<f64>,
    tau: Vec<f64>,
}

fn v3(a: Vec3) -> [f64; 3] {
    [a.x, a.y, a.z]
}
fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn norm(a: [f64; 3]) -> f64 {
    dot(a, a).sqrt()
}
fn rot_rows(r: So3) -> [[f64; 3]; 3] {
    let m = r.matrix().m;
    [[m[0], m[1], m[2]], [m[3], m[4], m[5]], [m[6], m[7], m[8]]]
}
fn collider_pose(p: Se3) -> ColliderPose {
    ColliderPose { position: v3(p.translation()), rotation: rot_rows(p.rotation()) }
}
/// A point of a posed collider's frame, in the world.
fn posed_point(p: &ColliderPose, x: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| p.position[i] + dot(p.rotation[i], x))
}
/// A world point, in a posed collider's frame.
fn local_point(p: &ColliderPose, x: [f64; 3]) -> [f64; 3] {
    let d = sub(x, p.position);
    [0, 1, 2].map(|k| p.rotation[0][k] * d[0] + p.rotation[1][k] * d[1] + p.rotation[2][k] * d[2])
}
/// Quaternion `[w, x, y, z]` of a rotation (Shepperd).
pub fn quat_of(r: So3) -> [f64; 4] {
    let m = r.matrix().m;
    let (m00, m01, m02, m10, m11, m12, m20, m21, m22) = (m[0], m[1], m[2], m[3], m[4], m[5], m[6], m[7], m[8]);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        [0.25 * s, (m21 - m12) / s, (m02 - m20) / s, (m10 - m01) / s]
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        [(m21 - m12) / s, 0.25 * s, (m01 + m10) / s, (m02 + m20) / s]
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        [(m02 - m20) / s, (m01 + m10) / s, 0.25 * s, (m12 + m21) / s]
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        [(m10 - m01) / s, (m02 + m20) / s, (m12 + m21) / s, 0.25 * s]
    };
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    [q[0] / n, q[1] / n, q[2] / n, q[3] / n]
}
/// A pose from a position and a quaternion `[w, x, y, z]`.
pub fn pose(p: [f64; 3], q: [f64; 4]) -> R<Se3> {
    let n = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2] + q[3] * q[3]).sqrt();
    if !(n.is_finite() && n > 0.0) {
        return Err(WorldError(format!("quaternion {q:?} has no direction")));
    }
    let r = So3::try_from_quat(Quat { w: q[0] / n, x: q[1] / n, y: q[2] / n, z: q[3] / n }).map_err(err("quaternion"))?;
    Se3::from_parts(r, Vec3::new(p[0], p[1], p[2])).map_err(err("pose"))
}
/// Rotation vector of a rotation matrix (row-major).
fn rotvec(m: &[f64; 9]) -> [f64; 3] {
    let c = ((m[0] + m[4] + m[8] - 1.0) * 0.5).clamp(-1.0, 1.0);
    let angle = c.acos();
    let w = [m[7] - m[5], m[2] - m[6], m[3] - m[1]];
    if angle < 1e-9 {
        return [0.5 * w[0], 0.5 * w[1], 0.5 * w[2]];
    }
    let s = angle / (2.0 * angle.sin());
    [s * w[0], s * w[1], s * w[2]]
}

fn shape_radius(shape: ColliderShape) -> f64 {
    match shape {
        ColliderShape::Plane => f64::INFINITY,
        ColliderShape::Sphere { radius } => radius,
        ColliderShape::Capsule { radius, half_length } => radius + half_length,
        ColliderShape::Ellipsoid { radii } => radii[0].max(radii[1]).max(radii[2]),
        ColliderShape::Cylinder { radius, half_length } => (radius * radius + half_length * half_length).sqrt(),
        ColliderShape::Box { half_extents: h } => norm(h),
    }
}

/// A joint whose limits are stops: the world's own limit rows hold it, and a compliant stop overshot by a fraction of a
/// degree under load is a state, not an error (FrankenSim's default policy refuses such a configuration outright).
fn stops_not_refusals(j: JointModel) -> R<JointModel> {
    if j.limits().is_none() {
        return Ok(j);
    }
    let policy = JointLimitPolicy::unilateral(0.0, 0.0, 0.0).map_err(err("limit policy"))?;
    j.with_limit_policy(policy).map_err(err("limit policy"))
}

/// Relative KKT force residual the contact solve must reach. FrankenSim's unified step entry fixes it at 1e-12, which
/// roundoff alone exceeds on a 40-dof robot with a dozen foot contacts (seen at 1.1–17× that bound with the active set
/// converged); 1e-9 is MuJoCo's feasibility tolerance and a nano-newton on a robot's weight.
const CONSTRAINT_TOL: f64 = 1e-9;

/// Reflected rotor inertia [kg·m²] of a joint of rated torque `effort` [N·m]. A Unitree G1 joint (its link names)
/// gets the value of its motor in Unitree's G1 MuJoCo model: 7520-22 (hip roll, knee; 139 N·m) 0.025101925; 7520-14
/// (hip pitch and yaw, waist yaw; 88 N·m) 0.01017752; two 5020s (ankle, waist roll, and the waist pitch whose child is
/// `torso_link`; 35 N·m) 0.00721945; 5020 (shoulder, elbow, wrist roll; 25 N·m) 0.003609725; 4010 (wrist pitch and
/// yaw; 5 N·m) 0.00425. Any other joint is estimated at 1.5e-4 kg·m² per N·m, the middle of that table's 1.2–1.8e-4
/// range for its leg and arm motors.
#[must_use]
pub fn armature(link: &str, effort: f64) -> f64 {
    let unitree = link == "torso_link"
        || (["_hip_", "_knee_", "_ankle_", "_shoulder_", "_elbow_", "_wrist_", "waist_"].iter().any(|k| link.contains(k))
            && link.ends_with("_link"));
    if unitree {
        let table = [(139.0, 0.025_101_925), (88.0, 0.010_177_52), (35.0, 0.007_219_45), (25.0, 0.003_609_725), (5.0, 0.004_25)];
        if let Some(&(_, a)) = table.iter().find(|(e, _)| (effort - e).abs() < 0.5) {
            return a;
        }
    }
    1.5e-4 * effort.max(0.0)
}

impl World {
    /// An empty world stepped in substeps of `substep` seconds under `gravity` (world frame, z up).
    #[must_use]
    pub fn new(substep: f64, gravity: [f64; 3]) -> Self {
        Self {
            substep,
            gravity,
            time: 0.0,
            floor: None,
            floor_zones: Vec::new(),
            floor_spill: None,
            slip_readback: false,
            foot_floor: Vec::new(),
            drives: drives::Bank::default(),
            owners: Vec::new(),
            statics: Vec::new(),
            moving: Vec::new(),
            static_groups: 0,
            static_grid: None,
            static_cand: Vec::new(),
            hulls: Vec::new(),
            hull_radius: Vec::new(),
            grasps: Vec::new(),
            loads: Vec::new(),
            commands: BTreeMap::new(),
            compiled: None,
            // Sized for the narrowphase's iteration budget: a smaller scratch makes FrankenSim refuse every
            // general-convex pair (cylinder or hull against a box or hull) with `ScratchTooSmall`.
            scratch: GjkEpaScratch::new(GeneralContactConfig::default().max_iterations),
            contact_buf: vec![ContactPoint::ZERO; 8],
            narrowphase_errors: 0,
            narrow_counts: [0; 4],
            static_counts: [0; 4],
            last_narrowphase_error: None,
            contacts: Vec::new(),
            contact_mu: Vec::new(),
            contact_links: Vec::new(),
            contact_key: Vec::new(),
            contacts_culled: 0,
            row_dofs: Vec::new(),
            row_vals: Vec::new(),
            rows: Vec::new(),
            acc: Vec::new(),
            touched: Vec::new(),
            same_step_friction: true,
            prev_normals: Vec::new(),
            split_substeps: 0,
            bufs: SubstepScratch::default(),
            bumpers: Vec::new(),
            torque_readback: false,
            torques: Vec::new(),
        }
    }

    /// Simulated time [s].
    #[must_use]
    pub fn time(&self) -> f64 {
        self.time
    }

    /// A convex-hull collider shape of `points` (in the body frame), for [`World::add_prop`].
    pub fn hull_shape(&mut self, points: &[[f64; 3]]) -> R<Shape> {
        Ok(Shape::Hull(self.add_hull(points)?))
    }

    fn add_hull(&mut self, points: &[[f64; 3]]) -> R<usize> {
        let hull = ConvexHull::from_points(points).map_err(err("hull"))?;
        self.hull_radius.push(points.iter().map(|p| norm(*p)).fold(0.0, f64::max));
        self.hulls.push(hull);
        Ok(self.hulls.len() - 1)
    }

    fn radius(&self, shape: Shape) -> f64 {
        match shape {
            Shape::Prim(s) => shape_radius(s),
            Shape::Hull(i) => self.hull_radius[i],
        }
    }

    /// A box holding the shape in its own frame, as its centre and half extents: a primitive's own extent (FrankenSim's
    /// capsule and cylinder stand along z), a hull's vertices' bounds (FrankenSim's support of a hull is one of its
    /// vertices). The plane's is as large as a float allows (not infinite: turned by a pose, `0 · ∞` would be NaN).
    fn shape_box(&self, shape: Shape) -> ([f64; 3], [f64; 3]) {
        match shape {
            Shape::Prim(ColliderShape::Plane) => ([0.0; 3], [f64::MAX; 3]),
            Shape::Prim(ColliderShape::Sphere { radius }) => ([0.0; 3], [radius; 3]),
            Shape::Prim(ColliderShape::Capsule { radius, half_length }) => ([0.0; 3], [radius, radius, half_length + radius]),
            Shape::Prim(ColliderShape::Ellipsoid { radii }) => ([0.0; 3], radii),
            Shape::Prim(ColliderShape::Cylinder { radius, half_length }) => ([0.0; 3], [radius, radius, half_length]),
            Shape::Prim(ColliderShape::Box { half_extents }) => ([0.0; 3], half_extents),
            Shape::Hull(i) => {
                let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
                for v in self.hulls[i].vertices() {
                    for k in 0..3 {
                        lo[k] = lo[k].min(v[k]);
                        hi[k] = hi[k].max(v[k]);
                    }
                }
                ([0, 1, 2].map(|k| 0.5 * (lo[k] + hi[k])), [0, 1, 2].map(|k| 0.5 * (hi[k] - lo[k])))
            }
        }
    }

    /// The floor: the plane `z = height`, friction coefficient `mu`.
    pub fn add_floor(&mut self, height: f64, mu: f64) {
        self.floor = Some((height, mu));
    }

    /// Set the central grease spill at its world bounds. It affects contacts with the floor plane only. It is a
    /// [`FloorZone`] with the planar drive's edge for the same spill: a smoothstep from 0.45 m outside to 0.25 m inside.
    pub fn set_floor_spill(&mut self, bounds: [f64; 4], mu: f64) -> R<()> {
        self.floor_spill = Some(FloorZone { bounds, mu, outer: 0.45, width: 0.70, smooth: true }.check()?);
        Ok(())
    }

    /// Replace the floor's friction zones (none: the floor is one friction everywhere but at the spill). They affect
    /// contacts with the floor plane only, from the next substep on, and can be set while the world runs.
    pub fn set_floor_zones(&mut self, zones: &[FloorZone]) -> R<()> {
        self.floor_zones = zones.iter().map(|z| z.check()).collect::<R<_>>()?;
        Ok(())
    }

    /// The friction of a contact between the floor plane and something whose dry friction with it is `dry`, at `(x, y)`.
    fn floor_mu(zones: &[FloorZone], spill: &Option<FloorZone>, x: f64, y: f64, dry: f64) -> f64 {
        zones.iter().chain(spill).fold(dry, |mu, z| mu.min(z.mu_at(x, y, dry)))
    }

    /// Read back, from the next substep on, what every foot's contacts with the floor do ([`FootFloor`]); `false` stops
    /// it. It only reads.
    pub fn set_slip_readback(&mut self, on: bool) {
        self.slip_readback = on;
        self.foot_floor.clear();
    }

    #[must_use]
    pub fn slip_readback(&self) -> bool {
        self.slip_readback
    }

    /// A global link's floor contacts since they were last taken, and a fresh reading started.
    pub fn take_foot_floor(&mut self, link: usize) -> FootFloor {
        self.foot_floor.get_mut(link).map_or(FootFloor::EMPTY, |f| std::mem::replace(f, FootFloor::EMPTY))
    }

    /// Replace only the prescribed fixtures for the next `duration` seconds, then hold their endpoints.
    /// Rows are `[group, half_xyz, local_centre_xyz, from_pivot_xyz, from_yaw, to_pivot_xyz, to_yaw]`
    /// in metres and unwrapped radians about +z. Groups 0, 1 and 2 are the rack, walk-in and combi.
    /// All pieces of a group use the same rigid motion. Empty input removes all three without rebuilding.
    pub fn set_moving_boxes(&mut self, rows: &[f64], duration: f64, mu: f64) -> R<()> {
        if rows.is_empty() {
            self.moving.clear();
            return Ok(());
        }
        if !rows.len().is_multiple_of(15) || !duration.is_finite() || duration <= 0.0 || !mu.is_finite() || mu < 0.0 {
            return Err(WorldError("invalid moving box rows, duration or friction".into()));
        }
        let mut moving: Vec<MovingFixture> = Vec::new();
        for (i, row) in rows.chunks_exact(15).enumerate() {
            let half = [row[1], row[2], row[3]];
            let centre = [row[4], row[5], row[6]];
            let from = [row[7], row[8], row[9], row[10]];
            let to = [row[11], row[12], row[13], row[14]];
            if !row.iter().all(|v| v.is_finite()) || ![0.0, 1.0, 2.0].contains(&row[0])
                || half.iter().any(|&v| v <= 0.0)
            {
                return Err(WorldError(format!("invalid moving box row {i}")));
            }
            let id = row[0] as usize;
            let index = moving.iter().position(|m| m.id == id).unwrap_or_else(|| {
                moving.push(MovingFixture {
                    id, from, to, start: self.time, duration, mu, boxes: Vec::new(),
                    lo: [f64::INFINITY; 3], hi: [f64::NEG_INFINITY; 3], radius: 0.0,
                    pivot: ColliderPose::from_translation([0.0; 3]), velocity: [0.0; 3], yaw_rate: 0.0, speed_bound: 0.0,
                });
                moving.len() - 1
            });
            let m = &mut moving[index];
            if m.from != from || m.to != to {
                return Err(WorldError(format!("inconsistent pivots for moving fixture {id}")));
            }
            for k in 0..3 {
                m.lo[k] = m.lo[k].min(centre[k] - half[k]);
                m.hi[k] = m.hi[k].max(centre[k] + half[k]);
            }
            m.radius = m.radius.max((centre[0].abs() + half[0]).hypot(centre[1].abs() + half[1]));
            m.boxes.push((centre, half));
        }
        self.moving = moving;
        Ok(())
    }

    fn push_static(&mut self, pose: ColliderPose, shape: Shape, mu: f64, group: usize) -> usize {
        let r = self.radius(shape);
        let p = pose.position;
        let aabb = match shape {
            // A box's own extent, not its bounding sphere's (a wall's sphere spans the room).
            Shape::Prim(ColliderShape::Box { half_extents: e }) => {
                let ext: [f64; 3] = core::array::from_fn(|k| (0..3).map(|j| pose.rotation[k][j].abs() * e[j]).sum());
                [p[0] - ext[0], p[1] - ext[1], p[2] - ext[2], p[0] + ext[0], p[1] + ext[1], p[2] + ext[2]]
            }
            Shape::Hull(i) => {
                let mut b = [f64::INFINITY, f64::INFINITY, f64::INFINITY, -f64::INFINITY, -f64::INFINITY, -f64::INFINITY];
                for v in self.hulls[i].vertices() {
                    let w = [
                        p[0] + dot(pose.rotation[0], *v),
                        p[1] + dot(pose.rotation[1], *v),
                        p[2] + dot(pose.rotation[2], *v),
                    ];
                    for k in 0..3 {
                        b[k] = b[k].min(w[k]);
                        b[k + 3] = b[k + 3].max(w[k]);
                    }
                }
                b
            }
            Shape::Prim(_) => [p[0] - r, p[1] - r, p[2] - r, p[0] + r, p[1] + r, p[2] + r],
        };
        self.statics.push(StaticGeom { pose, shape, aabb, mu, group });
        self.static_grid = None;
        self.statics.len() - 1
    }

    fn next_group(&mut self) -> usize {
        self.static_groups += 1;
        self.static_groups - 1
    }

    /// Fixed axis-aligned boxes `[min x, y, z, max x, y, z]`, the boxes of one fixture sharing a group number (numbers
    /// are this call's own: they do not meet any other call's). Returns how many were added.
    pub fn add_static_boxes(&mut self, boxes: &[[f64; 6]], groups: &[u32], mu: f64) -> R<usize> {
        if groups.len() != boxes.len() {
            return Err(WorldError(format!("{} boxes, {} groups", boxes.len(), groups.len())));
        }
        let base = self.static_groups;
        let mut top = 0usize;
        for (b, &g) in boxes.iter().zip(groups) {
            if !b.iter().all(|v| v.is_finite()) || (0..3).any(|k| b[k + 3] < b[k]) {
                return Err(WorldError(format!("box {b:?}")));
            }
            let half = [(b[3] - b[0]) / 2.0, (b[4] - b[1]) / 2.0, (b[5] - b[2]) / 2.0];
            let c = [(b[3] + b[0]) / 2.0, (b[4] + b[1]) / 2.0, (b[5] + b[2]) / 2.0];
            let pose = ColliderPose { position: c, rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]] };
            self.push_static(pose, Shape::Prim(ColliderShape::Box { half_extents: half }), mu, base + g as usize);
            top = top.max(g as usize + 1);
        }
        self.static_groups = base + top;
        Ok(boxes.len())
    }

    fn build_static_grid(&mut self) {
        let mut g = StaticGrid::default();
        if !self.statics.is_empty() {
            let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
            for s in &self.statics {
                for k in 0..3 {
                    lo[k] = lo[k].min(s.aabb[k]);
                    hi[k] = hi[k].max(s.aabb[k + 3]);
                }
            }
            g.origin = lo;
            let cap = [STATIC_CELLS_XY, STATIC_CELLS_XY, STATIC_CELLS_Z];
            g.n = [0, 1, 2].map(|k| (((hi[k] - lo[k]) / STATIC_CELL).floor() as usize).saturating_add(1).min(cap[k]));
            g.aabb = self.statics.iter().map(|s| s.aabb).collect();
            // Each static's cells along each axis, then the cells' entries counted, laid out and filled in static order.
            let span: Vec<[usize; 6]> = g.aabb.iter().map(|b| core::array::from_fn(|k| g.cell(k % 3, b[k]))).collect();
            let [nx, ny, nz] = g.n;
            let mut start = vec![0u32; nx * ny * nz + 1];
            for s in &span {
                for k in s[2]..=s[5] {
                    for j in s[1]..=s[4] {
                        for i in s[0]..=s[3] {
                            start[(k * ny + j) * nx + i + 1] += 1;
                        }
                    }
                }
            }
            let mut sum = 0;
            for s in &mut start {
                sum += *s;
                *s = sum;
            }
            let mut fill = start.clone();
            g.entries = vec![(0, [0; 3]); start[start.len() - 1] as usize];
            for (si, s) in span.iter().enumerate() {
                let first = [s[0], s[1], s[2]].map(|c| c as u16);
                for k in s[2]..=s[5] {
                    for j in s[1]..=s[4] {
                        for i in s[0]..=s[3] {
                            let cell = (k * ny + j) * nx + i;
                            g.entries[fill[cell] as usize] = (si as u32, first);
                            fill[cell] += 1;
                        }
                    }
                }
            }
            g.start = start;
        }
        self.static_grid = Some(g);
    }

    /// A fixed convex hull of world points.
    pub fn add_static_hull(&mut self, points: &[[f64; 3]], mu: f64) -> R<usize> {
        let h = self.add_hull(points)?;
        let group = self.next_group();
        Ok(self.push_static(ColliderPose::IDENTITY, Shape::Hull(h), mu, group))
    }

    /// A fixed box of half extents `half` at a pose (position, quaternion `[w, x, y, z]`).
    pub fn add_static_box(&mut self, half: [f64; 3], p: [f64; 3], q: [f64; 4], mu: f64) -> R<usize> {
        let pose = collider_pose(pose(p, q)?);
        let group = self.next_group();
        Ok(self.push_static(pose, Shape::Prim(ColliderShape::Box { half_extents: half }), mu, group))
    }

    fn invalidate(&mut self) {
        // A rebuild starts every owner awake: sleeping holds live in the compiled force arrays and masks.
        for owner in &mut self.owners {
            owner.asleep = false;
            owner.still = 0;
            owner.still_s = 0.0;
        }
        if let Some(c) = self.compiled.take() {
            // Carry every owner's state across the rebuild.
            for (oi, owner) in self.owners.iter_mut().enumerate() {
                if oi >= c.owner_link0.len() {
                    continue;
                }
                let base = c.owner_link0[oi];
                let (mut qa, mut va) = (0, 0);
                for (li, link) in owner.links.iter().enumerate() {
                    let g = base + li;
                    let (nq, nv) = (link.joint().qpos_count(), link.joint().dof_count());
                    if let (Some(qg), Some(vg)) = (c.model.qpos_adr(g), c.model.dof_adr(g)) {
                        owner.q[qa..qa + nq].copy_from_slice(&c.q[qg..qg + nq]);
                        owner.v[va..va + nv].copy_from_slice(&c.v[vg..vg + nv]);
                    }
                    qa += nq;
                    va += nv;
                }
            }
        }
    }

    fn owner_index(&self, id: &str) -> R<usize> {
        self.owners.iter().position(|o| o.id == id).ok_or_else(|| WorldError(format!("no body {id}")))
    }

    /// A robot from a URDF string, its root floating, posed at (position, quaternion `[w, x, y, z]`). `hulls` gives
    /// the points of each `<mesh filename=…>` collision by filename, in its link's frame. `mu` is the friction of its
    /// collision surfaces.
    pub fn add_robot_urdf(
        &mut self,
        id: &str,
        xml: &str,
        hulls: &BTreeMap<String, Vec<[f64; 3]>>,
        p: [f64; 3],
        q: [f64; 4],
        mu: f64,
    ) -> R<usize> {
        if self.owners.iter().any(|o| o.id == id) {
            return Err(WorldError(format!("{id} already exists")));
        }
        let options = RobotImportOptions { floating_root: true, ..RobotImportOptions::default() };
        let imported = import_urdf_str(xml, &UrdfParseOptions::default(), &options).map_err(err("URDF import"))?;
        let model = imported.model;
        let mut geoms = Vec::new();
        for g in &imported.geoms {
            let (Some(link), false) = (g.link_index, g.is_visual) else { continue };
            let shape = match &g.shape {
                LoweredShape::Box { half_extents_m } => Shape::Prim(ColliderShape::Box { half_extents: *half_extents_m }),
                LoweredShape::Sphere { radius_m } => Shape::Prim(ColliderShape::Sphere { radius: *radius_m }),
                LoweredShape::Cylinder { radius_m, half_length_m } => {
                    Shape::Prim(ColliderShape::Cylinder { radius: *radius_m, half_length: *half_length_m })
                }
                LoweredShape::Capsule { radius_m, half_length_m } => {
                    Shape::Prim(ColliderShape::Capsule { radius: *radius_m, half_length: *half_length_m })
                }
                LoweredShape::Ellipsoid { semiaxes_m } => Shape::Prim(ColliderShape::Ellipsoid { radii: *semiaxes_m }),
                LoweredShape::Mesh { name, scale, .. } => {
                    let Some(points) = hulls.get(name) else {
                        return Err(WorldError(format!("{id}: no points for collision mesh {name}")));
                    };
                    let scaled: Vec<[f64; 3]> =
                        points.iter().map(|p| [p[0] * scale[0], p[1] * scale[1], p[2] * scale[2]]).collect();
                    Shape::Hull(self.add_hull(&scaled)?)
                }
                LoweredShape::Plane | LoweredShape::Hfield { .. } => continue,
                // FrankenSim lowers an MJCF `<geom type="sdf"/>` to this; a URDF has none. The world collides convex
                // shapes only, so a robot with one is refused rather than left with a part that touches nothing.
                LoweredShape::Sdf { name, .. } => {
                    return Err(WorldError(format!("{id}: signed-distance collision geom {name:?} is not supported")));
                }
            };
            let radius = self.radius(shape) + norm(v3(g.pose_in_link.translation()));
            geoms.push(GeomDef { link, local: g.pose_in_link, shape, radius, mu });
        }
        // Reflected rotor inertia (armature) of each actuated joint: the motor's rotor seen through its gearbox, which
        // a URDF does not carry. Unitree's G1 model publishes it per motor; other robots get the G1 table's ratio to
        // rated torque. Besides being real, it keeps light distal links (wrists, fingers) from leaving the contact
        // solve ill-conditioned when joints are torque-driven with low servo gains.
        let links: Vec<Link> = model
            .links()
            .iter()
            .map(|l| {
                let j = l.joint();
                let effort = j.limits().map(|lim| lim.effort());
                let joint = match (j.is_scalar(), effort) {
                    (true, Some(e)) => stops_not_refusals(j.with_armature(armature(l.name(), e)).map_err(err("armature"))?)?,
                    _ => j,
                };
                Ok(Link::new(l.name(), l.parent(), l.parent_from_child_zero(), joint, l.inertia()))
            })
            .collect::<R<_>>()?;
        let mut q0 = model.neutral_qpos();
        q0[..3].copy_from_slice(&p);
        q0[3..7].copy_from_slice(&q);
        let v0 = vec![0.0; model.dof_count()];
        let mut owner = Owner {
            id: id.to_owned(),
            kind: OwnerKind::Robot,
            joint_names: imported.joint_names_by_link.clone(),
            links,
            geoms,
            q: q0,
            v: v0,
            excludes: BTreeSet::new(),
            springs: Vec::new(),
            still: 0,
            still_s: 0.0,
            asleep: false,
        };
        self.self_excludes(&mut owner, &model)?;
        self.invalidate();
        self.owners.push(owner);
        Ok(self.owners.len() - 1)
    }

    /// Adjacent links, and links whose colliders already touch at the imported neutral pose, never collide.
    fn self_excludes(&mut self, owner: &mut Owner, model: &ArticulatedModel) -> R<()> {
        for (i, l) in owner.links.iter().enumerate() {
            if let Some(p) = l.parent() {
                owner.excludes.insert((p.min(i), p.max(i)));
                // Grandparent too: a two-joint wrist or ankle puts a tiny link between two big ones.
                if let Some(gp) = owner.links[p].parent() {
                    owner.excludes.insert((gp.min(i), gp.max(i)));
                }
            }
        }
        let mut ws = ArticulatedWorkspace::new(model);
        let q = model.neutral_qpos();
        let v = vec![0.0; model.dof_count()];
        let kin = forward_kinematics_into(model, BaseState::stationary(Se3::identity()), &q, &v, &mut ws)
            .map_err(err("FK"))?;
        let poses: Vec<Se3> = kin.world_from_link.to_vec();
        let config = GeneralContactConfig::default();
        for a in 0..owner.geoms.len() {
            for b in a + 1..owner.geoms.len() {
                let (ga, gb) = (&owner.geoms[a], &owner.geoms[b]);
                let key = (ga.link.min(gb.link), ga.link.max(gb.link));
                if ga.link == gb.link || owner.excludes.contains(&key) {
                    continue;
                }
                let pa = collider_pose(poses[ga.link].compose(ga.local).map_err(err("pose"))?);
                let pb = collider_pose(poses[gb.link].compose(gb.local).map_err(err("pose"))?);
                let hulls = &self.hulls;
                let posed = |shape: Shape, pose: ColliderPose| match shape {
                    Shape::Prim(s) => PosedConvexCollider::from_shape(s, pose),
                    Shape::Hull(i) => PosedConvexCollider::from_hull(&hulls[i], pose),
                };
                let ca = posed(ga.shape, pa);
                let cb = posed(gb.shape, pb);
                // A refused query cannot show the pair apart, so the pair is excluded (and the refusal counted).
                let n = match collide_convex(&ca, &cb, &ContactQuery::new(0.004), &config, &mut self.scratch, None,
                    &mut self.contact_buf) {
                    Ok(r) => r.count,
                    Err(e) => {
                        self.narrowphase_errors += 1;
                        self.last_narrowphase_error = Some(format!("self-exclusion {:?} vs {:?}: {e:?}", ga.shape, gb.shape));
                        1
                    }
                };
                if n > 0 {
                    owner.excludes.insert(key);
                }
            }
        }
        Ok(())
    }

    /// A free rigid prop: mass, centre of mass and inertia about it (body frame, `[ixx, ixy, ixz, iyy, iyz, izz]`),
    /// one collider at the body origin, a pose and a friction coefficient.
    #[allow(clippy::too_many_arguments)]
    pub fn add_prop(
        &mut self,
        id: &str,
        mass: f64,
        com: [f64; 3],
        inertia: [f64; 6],
        shape: Shape,
        p: [f64; 3],
        q: [f64; 4],
        mu: f64,
    ) -> R<usize> {
        let i = inertia;
        let si = SpatialInertia::new(
            mass,
            Vec3::new(com[0], com[1], com[2]),
            Mat3 { m: [i[0], i[1], i[2], i[1], i[3], i[4], i[2], i[4], i[5]] },
        )
        .map_err(err("prop inertia"))?;
        let link = Link::new(format!("{id}"), None, Se3::identity(), JointModel::free(), si);
        let radius = self.radius(shape);
        let mut q0 = vec![0.0; 7];
        q0[..3].copy_from_slice(&p);
        q0[3..7].copy_from_slice(&q);
        self.invalidate();
        self.owners.push(Owner {
            id: id.to_owned(),
            kind: OwnerKind::Prop,
            links: vec![link],
            joint_names: vec![None],
            geoms: vec![GeomDef { link: 0, local: Se3::identity(), shape, radius, mu }],
            q: q0,
            v: vec![0.0; 6],
            excludes: BTreeSet::new(),
            springs: Vec::new(),
            still: 0,
            still_s: 0.0,
            asleep: false,
        });
        Ok(self.owners.len() - 1)
    }

    /// A hinged door leaf: hinge at (position, quaternion) turning about the hinge frame's z, a leaf box of half
    /// extents `half` centred at `leaf_offset` in the hinge frame, its mass, travel limits [rad] and a closer
    /// (stiffness [N·m/rad] toward `closed` [rad], damping [N·m·s/rad]).
    #[allow(clippy::too_many_arguments)]
    pub fn add_door(
        &mut self,
        id: &str,
        hinge_p: [f64; 3],
        hinge_q: [f64; 4],
        half: [f64; 3],
        leaf_offset: [f64; 3],
        mass: f64,
        limits: [f64; 2],
        closer: [f64; 3],
        mu: f64,
    ) -> R<usize> {
        let hinge = pose(hinge_p, hinge_q)?;
        let tiny = SpatialInertia::new(1.0, Vec3::new(0.0, 0.0, 0.0), Mat3 { m: [0.01, 0.0, 0.0, 0.0, 0.01, 0.0, 0.0, 0.0, 0.01] })
            .map_err(err("frame inertia"))?;
        let s = [2.0 * half[0], 2.0 * half[1], 2.0 * half[2]];
        let leaf_i = SpatialInertia::new(
            mass,
            Vec3::new(leaf_offset[0], leaf_offset[1], leaf_offset[2]),
            Mat3 {
                m: [
                    mass / 12.0 * (s[1] * s[1] + s[2] * s[2]), 0.0, 0.0,
                    0.0, mass / 12.0 * (s[0] * s[0] + s[2] * s[2]), 0.0,
                    0.0, 0.0, mass / 12.0 * (s[0] * s[0] + s[1] * s[1]),
                ],
            },
        )
        .map_err(err("leaf inertia"))?;
        let joint = JointModel::revolute(
            Vec3::new(0.0, 0.0, 1.0),
            Some(JointLimits::new(limits[0], limits[1], 20.0, 1.0e4).map_err(err("door limits"))?),
        )
        .map_err(err("door joint"))?;
        let joint = stops_not_refusals(joint)?;
        let frame = Link::new(format!("{id}.frame"), None, hinge, JointModel::FIXED, tiny);
        let leaf = Link::new(format!("{id}.leaf"), Some(0), Se3::identity(), joint, leaf_i);
        let local = Se3::from_parts(So3::identity(), Vec3::new(leaf_offset[0], leaf_offset[1], leaf_offset[2]))
            .map_err(err("leaf pose"))?;
        let shape = Shape::Prim(ColliderShape::Box { half_extents: half });
        let radius = shape_radius(ColliderShape::Box { half_extents: half }) + norm(leaf_offset);
        self.invalidate();
        let closed = closer[2].clamp(limits[0], limits[1]);
        self.owners.push(Owner {
            id: id.to_owned(),
            kind: OwnerKind::Door,
            links: vec![frame, leaf],
            joint_names: vec![None, Some(format!("{id}.hinge"))],
            geoms: vec![GeomDef { link: 1, local, shape, radius, mu }],
            q: vec![closed],
            v: vec![0.0],
            excludes: BTreeSet::new(),
            springs: vec![(0, closer[0], closed, closer[1])],
            still: 0,
            still_s: 0.0,
            asleep: false,
        });
        Ok(self.owners.len() - 1)
    }

    fn compile(&mut self) -> R<()> {
        if self.compiled.is_some() {
            return Ok(());
        }
        let mut links = Vec::new();
        let mut link_owner = Vec::new();
        let mut owner_link0 = Vec::new();
        let mut geoms = Vec::new();
        for (oi, owner) in self.owners.iter().enumerate() {
            let base = links.len();
            owner_link0.push(base);
            for l in &owner.links {
                links.push(Link::new(
                    format!("{}/{}", owner.id, l.name()),
                    l.parent().map(|p| p + base),
                    l.parent_from_child_zero(),
                    l.joint(),
                    l.inertia(),
                ));
                link_owner.push(oi);
            }
            for g in &owner.geoms {
                geoms.push((oi, GeomDef { link: g.link + base, ..g.clone() }));
            }
        }
        if links.is_empty() {
            return Err(WorldError("the world has no bodies".into()));
        }
        let model = ArticulatedModel::new(links).map_err(err("model"))?;
        let (nq, nv) = (model.qpos_count(), model.dof_count());
        let mut q = model.neutral_qpos();
        let mut v = vec![0.0; nv];
        let mut pk = vec![0.0; nv];
        let mut pd = vec![0.0; nv];
        let mut q_ref = model.neutral_qpos();
        for (oi, owner) in self.owners.iter().enumerate() {
            let base = owner_link0[oi];
            let (mut qa, mut va) = (0, 0);
            for (li, link) in owner.links.iter().enumerate() {
                let g = base + li;
                let (lq, lv) = (link.joint().qpos_count(), link.joint().dof_count());
                if let (Some(qg), Some(vg)) = (model.qpos_adr(g), model.dof_adr(g)) {
                    q[qg..qg + lq].copy_from_slice(&owner.q[qa..qa + lq]);
                    v[vg..vg + lv].copy_from_slice(&owner.v[va..va + lv]);
                    for &(dof, k, reference, d) in &owner.springs {
                        if dof >= va && dof < va + lv {
                            pk[vg + dof - va] = k;
                            pd[vg + dof - va] = d;
                            q_ref[qg + dof - va] = reference;
                        }
                    }
                }
                qa += lq;
                va += lv;
            }
        }
        let dm = DiscreteMetricWorkspace::new(&model, ROW_START).map_err(err("workspace"))?;
        let art = ArticulatedWorkspace::new(&model);
        let nl = model.link_count();
        // Three row accumulators (a contact's three rows are built at once); a single row uses the first.
        self.acc = vec![0.0; 3 * nv];
        let shape_rad: Vec<f64> = geoms.iter().map(|(_, g)| self.radius(g.shape)).collect();
        let shape_box = geoms.iter().map(|(_, g)| self.shape_box(g.shape)).collect();
        let geom_local = geoms.iter().map(|(_, g)| (g.local.rotation().matrix().m, v3(g.local.translation()))).collect();
        let self_pairs = self
            .owners
            .iter()
            .map(|o| {
                (o.kind == OwnerKind::Robot).then(|| {
                    let n = o.links.len();
                    let ok = (0..n * n).map(|k| (k / n != k % n) && !o.excludes.contains(&((k / n).min(k % n), (k / n).max(k % n))));
                    (n, ok.collect())
                })
            })
            .collect();
        let mut effort = vec![0.0; nv];
        for (li, l) in model.links().iter().enumerate() {
            if let (Some(d), true, Some(lim)) = (model.dof_adr(li), l.joint().is_scalar(), l.joint().limits()) {
                effort[d] = lim.effort();
            }
        }
        let foot_link = self
            .owners
            .iter()
            .flat_map(|o| o.links.iter())
            .map(|l| ["ankle", "toe", "foot", "shank", "sole"].iter().any(|s| l.name().contains(s)))
            .collect();
        self.compiled = Some(Compiled {
            q_des: q.clone(),
            qn: vec![0.0; nq],
            vn: vec![0.0; nv],
            kp: vec![0.0; nv],
            kd: vec![0.0; nv],
            tau: vec![0.0; nv],
            q,
            v,
            q_ref,
            pk,
            pd,
            art,
            dm,
            poses: vec![Se3::identity(); nl],
            link_rot: vec![[0.0; 9]; nl],
            link_pos: vec![[0.0; 3]; nl],
            twists: vec![Twist::zero(); nl],
            speeds: vec![0.0; nl],
            bias: vec![0.0; nv],
            zero_acc: vec![0.0; nv],
            no_wrench: vec![Wrench::default(); nl],
            kinematics_ready: false,
            bias_ready: false,
            mass_ready: false,
            mass_full: false,
            servo: vec![false; self.owners.len()],
            model,
            link_owner,
            owner_link0,
            sep_budget: vec![[f64::NEG_INFINITY; 2]; geoms.len() * geoms.len()],
            odo: vec![0.0; geoms.len()],
            prev: vec![None; geoms.len()],
            rodo: vec![0.0; geoms.len()],
            rprev: vec![None; geoms.len()],
            witness: BTreeMap::new(),
            shape_rad,
            shape_box,
            geom_local,
            geoms,
            self_pairs,
            foot_link,
            effort,
        });
        // Re-apply latched commands in the new numbering.
        let cmds: Vec<(usize, Command)> = self.commands.iter().map(|(k, v)| (*k, v.clone())).collect();
        for (oi, cmd) in cmds {
            self.apply_command(oi, &cmd)?;
        }
        Ok(())
    }

    fn apply_command(&mut self, oi: usize, cmd: &Command) -> R<()> {
        let c = self.compiled.as_mut().ok_or_else(|| WorldError("not compiled".into()))?;
        // A sleeping prop holds its counter-gravity force in `tau`, so ignore an all-zero prop command; a sleeping
        // passive robot keeps zero `kp`/`tau` (no counter-gravity hold in `tau`), so zero-kp/tau updates refresh `kd`
        // without waking it, while any non-zero `tau` or `kp` wakes it immediately.
        if self.owners[oi].asleep {
            if self.owners[oi].kind == OwnerKind::Prop {
                if cmd.tau.iter().take(6).all(|&force| force == 0.0) {
                    return Ok(());
                }
                c.wake_owner(&mut self.owners, oi);
            } else if cmd.tau.iter().any(|&force| force != 0.0) || cmd.kp.iter().any(|&k| k != 0.0) {
                c.wake_owner(&mut self.owners, oi);
            }
        }
        let owner = &self.owners[oi];
        let base = c.owner_link0[oi];
        let (mut qa, mut va) = (0, 0);
        for (li, link) in owner.links.iter().enumerate() {
            let g = base + li;
            let (lq, lv) = (link.joint().qpos_count(), link.joint().dof_count());
            if let (Some(qg), Some(vg)) = (c.model.qpos_adr(g), c.model.dof_adr(g)) {
                if link.joint().is_scalar() {
                    if let Some(&qd) = cmd.q_des.get(qa) {
                        c.q_des[qg] = qd;
                    }
                    c.kp[vg] = cmd.kp.get(va).copied().unwrap_or(0.0);
                    c.kd[vg] = cmd.kd.get(va).copied().unwrap_or(0.0);
                }
                for k in 0..lv {
                    c.tau[vg + k] = cmd.tau.get(va + k).copied().unwrap_or(0.0);
                }
            }
            qa += lq;
            va += lv;
        }
        c.servo[oi] = true;
        Ok(())
    }

    /// PD servo targets and gains for an owner's joints, in its local qpos and dof order (root free joint included;
    /// its entries are ignored).
    pub fn set_joint_targets(&mut self, id: &str, q_des: &[f64], kp: &[f64], kd: &[f64]) -> R<()> {
        let oi = self.owner_index(id)?;
        let cmd = self.commands.entry(oi).or_default();
        cmd.q_des = q_des.to_vec();
        cmd.kp = kp.to_vec();
        cmd.kd = kd.to_vec();
        let cmd = cmd.clone();
        if self.compiled.is_some() {
            self.apply_command(oi, &cmd)?;
        }
        Ok(())
    }

    /// A load of `mass` [kg] carried at `point` (link frame) of an owner's link, which is not itself a body of the world:
    /// its weight acts there from the next substep. A mass of zero removes it.
    pub fn set_link_load(&mut self, id: &str, link_name: &str, point: [f64; 3], mass: f64) -> R<()> {
        let oi = self.owner_index(id)?;
        let link = self.owners[oi].links.iter().position(|l| l.name() == link_name)
            .ok_or_else(|| WorldError(format!("{id} has no link {link_name}")))?;
        let had_load = self.loads.iter().any(|l| l.owner == oi && l.link == link);
        self.loads.retain(|l| !(l.owner == oi && l.link == link));
        let adding = mass.is_finite() && mass > 0.0 && point.iter().all(|x| x.is_finite());
        if adding || had_load {
            if let Some(c) = &mut self.compiled {
                c.wake_owner(&mut self.owners, oi);
            }
            if adding {
                self.loads.push(LinkLoad { owner: oi, link, point, mass });
            }
        }
        Ok(())
    }

    /// Feedforward generalized forces for an owner, in its local dof order.
    pub fn set_feedforward(&mut self, id: &str, tau: &[f64]) -> R<()> {
        let oi = self.owner_index(id)?;
        let cmd = self.commands.entry(oi).or_default();
        cmd.tau = tau.to_vec();
        let cmd = cmd.clone();
        if self.compiled.is_some() {
            self.apply_command(oi, &cmd)?;
        }
        Ok(())
    }

    /// [`Self::set_feedforward`] and then [`Self::set_joint_targets`]: the same two commands latched and applied in that
    /// order, written into the owner's latched command in place rather than into new copies of it (a controller sets
    /// both every control period).
    pub fn set_controls(&mut self, id: &str, tau: &[f64], q_des: &[f64], kp: &[f64], kd: &[f64]) -> R<()> {
        let oi = self.owner_index(id)?;
        // Taken out of the map while it is applied (`apply_command` borrows the world), and put back after.
        let mut cmd = std::mem::take(self.commands.entry(oi).or_default());
        cmd.tau.clear();
        cmd.tau.extend_from_slice(tau);
        let mut applied = if self.compiled.is_some() { self.apply_command(oi, &cmd) } else { Ok(()) };
        if applied.is_ok() {
            for (to, from) in [(&mut cmd.q_des, q_des), (&mut cmd.kp, kp), (&mut cmd.kd, kd)] {
                to.clear();
                to.extend_from_slice(from);
            }
            if self.compiled.is_some() {
                applied = self.apply_command(oi, &cmd);
            }
        }
        *self.commands.get_mut(&oi).expect("latched above") = cmd;
        applied
    }

    /// Weld (`on`) or release a prop to a robot link, at their poses now.
    pub fn grasp(&mut self, robot: &str, link_name: &str, prop: &str, on: bool) -> R<()> {
        self.compile()?;
        let (ro, po) = (self.owner_index(robot)?, self.owner_index(prop)?);
        let c = self.compiled.as_mut().expect("compiled");
        let li = self.owners[ro]
            .links
            .iter()
            .position(|l| l.name() == link_name)
            .ok_or_else(|| WorldError(format!("{robot} has no link {link_name}")))?;
        let owner_link = c.owner_link0[ro] + li;
        let prop_link = c.owner_link0[po];
        self.grasps.retain(|g| g.prop_link != prop_link);
        c.wake_owner(&mut self.owners, ro);
        c.wake_owner(&mut self.owners, po);
        if on {
            let kin = forward_kinematics_into(&c.model, BaseState::stationary(Se3::identity()), &c.q, &c.v, &mut c.art)
                .map_err(err("FK"))?;
            let link_from_prop = kin.world_from_link[owner_link]
                .inverse()
                .map_err(err("inverse"))?
                .compose(kin.world_from_link[prop_link])
                .map_err(err("compose"))?;
            self.grasps.push(Grasp {
                owner_link,
                prop_link,
                link_from_prop,
                #[cfg(not(target_arch = "wasm32"))]
                last: None,
            });
        }
        Ok(())
    }

    /// Match both global link indices and the exact simulation clock from
    /// `time()`. Releasing or replacing a grasp invalidates its sample.
    #[cfg(not(target_arch = "wasm32"))]
    #[must_use]
    pub fn last_grasp(&self, wrist: usize, prop: usize, end_s: f64) -> Option<GraspSample> {
        self.grasps
            .iter()
            .find(|g| g.owner_link == wrist && g.prop_link == prop)?
            .last
            .filter(|s| s.end_s == end_s && end_s == self.time && s.start_s < end_s)
    }

    /// Gravity (world frame) [m/s²].
    #[must_use]
    pub fn gravity(&self) -> [f64; 3] {
        self.gravity
    }

    /// An owner's links as imported (its own numbering, root first), for a controller's own copy of its dynamics.
    pub fn owner_link_defs(&self, id: &str) -> R<Vec<Link>> {
        Ok(self.owners[self.owner_index(id)?].links.clone())
    }

    /// Points on the surface of each of an owner's colliders, in its link's frame: `(local link, point)`. Box corners,
    /// rings on cylinder ends, poles of spheres, ellipsoids and capsules, and hull vertices.
    pub fn owner_geom_samples(&self, id: &str) -> R<Vec<(usize, [f64; 3])>> {
        let owner = &self.owners[self.owner_index(id)?];
        let mut out = Vec::new();
        for g in &owner.geoms {
            let mut local: Vec<[f64; 3]> = Vec::new();
            match g.shape {
                Shape::Prim(ColliderShape::Box { half_extents: h }) => {
                    for sx in [-1.0, 1.0] {
                        for sy in [-1.0, 1.0] {
                            for sz in [-1.0, 1.0] {
                                local.push([sx * h[0], sy * h[1], sz * h[2]]);
                            }
                        }
                    }
                }
                Shape::Prim(ColliderShape::Cylinder { radius, half_length }) => {
                    for k in 0..12 {
                        let a = std::f64::consts::TAU * f64::from(k) / 12.0;
                        for z in [-half_length, half_length] {
                            local.push([radius * a.cos(), radius * a.sin(), z]);
                        }
                    }
                }
                Shape::Prim(ColliderShape::Capsule { radius, half_length }) => {
                    local.push([0.0, 0.0, half_length + radius]);
                    local.push([0.0, 0.0, -half_length - radius]);
                    for k in 0..8 {
                        let a = std::f64::consts::TAU * f64::from(k) / 8.0;
                        for z in [-half_length, half_length] {
                            local.push([radius * a.cos(), radius * a.sin(), z]);
                        }
                    }
                }
                Shape::Prim(ColliderShape::Sphere { radius }) => {
                    for k in 0..3 {
                        for s in [-1.0, 1.0] {
                            let mut p = [0.0; 3];
                            p[k] = s * radius;
                            local.push(p);
                        }
                    }
                }
                Shape::Prim(ColliderShape::Ellipsoid { radii }) => {
                    for k in 0..3 {
                        for s in [-1.0, 1.0] {
                            let mut p = [0.0; 3];
                            p[k] = s * radii[k];
                            local.push(p);
                        }
                    }
                }
                Shape::Prim(ColliderShape::Plane) => {}
                Shape::Hull(i) => local.extend_from_slice(self.hulls[i].vertices()),
            }
            let m = g.local.rotation().matrix().m;
            let t = v3(g.local.translation());
            for p in local {
                out.push((g.link, [
                    t[0] + m[0] * p[0] + m[1] * p[1] + m[2] * p[2],
                    t[1] + m[3] * p[0] + m[4] * p[1] + m[5] * p[2],
                    t[2] + m[6] * p[0] + m[7] * p[1] + m[8] * p[2],
                ]));
            }
        }
        Ok(out)
    }

    /// Spherical colliders on an owner's links, in each link's frame: `(local link, centre, radius)`.
    pub fn owner_link_spheres(&self, id: &str) -> R<Vec<(usize, [f64; 3], f64)>> {
        let owner = &self.owners[self.owner_index(id)?];
        let mut out = Vec::new();
        for g in &owner.geoms {
            if let Shape::Prim(ColliderShape::Sphere { radius }) = g.shape {
                out.push((g.link, v3(g.local.translation()), radius));
            }
        }
        Ok(out)
    }

    /// Accumulate `scale · u · J(link, p)` (the velocity of material point `p` of `link` along `u`) into `acc`.
    pub(crate) fn point_jacobian(model: &ArticulatedModel, poses: &[Se3], link: usize, p: [f64; 3], u: [f64; 3], scale: f64,
        acc: &mut [f64], touched: &mut Vec<usize>) {
        let mut cursor = Some(link);
        while let Some(a) = cursor {
            let l = &model.links()[a];
            if let Some(d) = model.dof_adr(a) {
                let o = v3(poses[a].translation());
                let r = sub(p, o);
                let m = poses[a].rotation().matrix().m;
                let col = |c: usize| [m[c], m[3 + c], m[6 + c]];
                match l.joint().kind() {
                    JointKind::Free => {
                        for c in 0..3 {
                            let mut e = [0.0; 3];
                            e[c] = 1.0;
                            acc[d + c] += scale * dot(u, e);
                            acc[d + 3 + c] += scale * dot(u, cross(col(c), r));
                            touched.push(d + c);
                            touched.push(d + 3 + c);
                        }
                    }
                    JointKind::Ball => {
                        for c in 0..3 {
                            acc[d + c] += scale * dot(u, cross(col(c), r));
                            touched.push(d + c);
                        }
                    }
                    JointKind::Revolute => {
                        let s = l.joint().motion_subspace().angular;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        acc[d] += scale * dot(u, cross(ax, r));
                        touched.push(d);
                    }
                    JointKind::Prismatic => {
                        let s = l.joint().motion_subspace().linear;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        acc[d] += scale * dot(u, ax);
                        touched.push(d);
                    }
                    _ => {}
                }
            }
            cursor = l.parent();
        }
    }

    /// Accumulate `scale · u · Jω(link)` (the link's angular velocity along `u`).
    pub(crate) fn angular_jacobian(model: &ArticulatedModel, poses: &[Se3], link: usize, u: [f64; 3], scale: f64,
        acc: &mut [f64], touched: &mut Vec<usize>) {
        let mut cursor = Some(link);
        while let Some(a) = cursor {
            let l = &model.links()[a];
            if let Some(d) = model.dof_adr(a) {
                let m = poses[a].rotation().matrix().m;
                let col = |c: usize| [m[c], m[3 + c], m[6 + c]];
                match l.joint().kind() {
                    JointKind::Free => {
                        for c in 0..3 {
                            acc[d + 3 + c] += scale * dot(u, col(c));
                            touched.push(d + 3 + c);
                        }
                    }
                    JointKind::Ball => {
                        for c in 0..3 {
                            acc[d + c] += scale * dot(u, col(c));
                            touched.push(d + c);
                        }
                    }
                    JointKind::Revolute => {
                        let s = l.joint().motion_subspace().angular;
                        let ax = [
                            m[0] * s.x + m[1] * s.y + m[2] * s.z,
                            m[3] * s.x + m[4] * s.y + m[5] * s.z,
                            m[6] * s.x + m[7] * s.y + m[8] * s.z,
                        ];
                        acc[d] += scale * dot(u, ax);
                        touched.push(d);
                    }
                    _ => {}
                }
            }
            cursor = l.parent();
        }
    }

    /// Move the accumulated row into the row store; returns (start, len, J·v).
    fn flush_row(acc: &mut [f64], touched: &mut Vec<usize>, dofs: &mut Vec<usize>, vals: &mut Vec<f64>, v: &[f64])
        -> (usize, usize, f64) {
        touched.sort_unstable();
        touched.dedup();
        let row = Self::flush_sorted(acc, touched, dofs, vals, v);
        touched.clear();
        row
    }

    /// [`Self::flush_row`] of a `touched` list already sorted and without repeats, left as it is (a contact's three
    /// rows touch the same dofs).
    fn flush_sorted(acc: &mut [f64], touched: &[usize], dofs: &mut Vec<usize>, vals: &mut Vec<f64>, v: &[f64])
        -> (usize, usize, f64) {
        let start = dofs.len();
        let mut jv = 0.0;
        for &d in touched {
            if acc[d] != 0.0 {
                dofs.push(d);
                vals.push(acc[d]);
                jv += acc[d] * v[d];
            }
            acc[d] = 0.0;
        }
        (start, dofs.len() - start, jv)
    }

    /// Advance by `dt` seconds in whole substeps (the last one shortened to land on `dt`).
    pub fn step(&mut self, dt: f64) -> R<()> {
        self.compile()?;
        let n = (dt / self.substep).ceil().max(1.0) as usize;
        let h = dt / n as f64;
        for _ in 0..n {
            self.substep_split(h, 0)?;
        }
        Ok(())
    }

    /// Substeps that FrankenSim's contact solve refused at its fixed relative KKT tolerance (1e-12), each redone as
    /// two half-length substeps: the solve's active set converges, and only roundoff in the final residual check
    /// misses (by about 8 % in the cases seen), which a shorter substep's better-conditioned system clears.
    pub fn split_substeps(&self) -> usize {
        self.split_substeps
    }

    fn substep_split(&mut self, h: f64, depth: u32) -> R<()> {
        match self.substep_once(h) {
            Err(e) if depth < 3 && e.0.contains("ConstraintSolverDidNotConverge") => {
                self.split_substeps += 1;
                self.substep_split(0.5 * h, depth + 1)?;
                self.substep_split(0.5 * h, depth + 1)
            }
            r => r,
        }
    }

    #[allow(clippy::too_many_lines)]
    fn substep_once(&mut self, h: f64) -> R<()> {
        if self.static_grid.is_none() {
            self.build_static_grid();
        }
        let c = self.compiled.as_mut().expect("compiled");
        c.ensure_kinematics()?;
        for (i, t) in c.twists.iter().enumerate() {
            c.speeds[i] = norm(v3(t.linear)) + norm(v3(t.angular));
        }
        // Free-joint and passive dofs hold their current configuration as the servo target.
        for (li, l) in c.model.links().iter().enumerate() {
            if let (Some(qa), true) = (c.model.qpos_adr(li), !l.joint().is_scalar()) {
                let nq = l.joint().qpos_count();
                c.q_des[qa..qa + nq].copy_from_slice(&c.q[qa..qa + nq]);
            }
        }

        let SubstepScratch {
            geom_pose, order, keys, sweep, candidates, normal_force, disp_passive, disp_act, applied, load_touched,
            index_of_row, cull_order, cull_keep, bump_items, bump_sub, tree_awake, owner_has_contact,
        } = &mut self.bufs;
        // Posed colliders of every moving geom: link pose times the geom's local pose, as matrices (a validated SE(3)
        // compose per geom per substep was the world step's largest single cost).
        geom_pose.clear();
        geom_pose.extend(c.geoms.iter().zip(&c.geom_local).map(|((_, g), (lr, lt))| {
            let (r, t) = (&c.link_rot[g.link], c.link_pos[g.link]);
            let mut rot = [[0.0; 3]; 3];
            for i in 0..3 {
                for j in 0..3 {
                    rot[i][j] = r[3 * i] * lr[j] + r[3 * i + 1] * lr[3 + j] + r[3 * i + 2] * lr[6 + j];
                }
            }
            let position = [0, 1, 2].map(|i| t[i] + r[3 * i] * lt[0] + r[3 * i + 1] * lt[1] + r[3 * i + 2] * lt[2]);
            let cp = ColliderPose { position, rotation: rot };
            (cp, position, c.speeds[g.link] * (1.0 + g.radius))
        }));
        let geom_pose: &[(ColliderPose, [f64; 3], f64)] = geom_pose;

        // Keys directly below the fixed fixtures keep all pieces of a moving body in one bumper pair.
        let moving_base = usize::MAX - 1 - self.static_groups;
        for m in &mut self.moving {
            m.sample(self.time, h);
            for (gi, pose) in geom_pose.iter().enumerate() {
                let owner = c.geoms[gi].0;
                if !self.owners[owner].asleep {
                    continue;
                }
                let reach = c.geoms[gi].1.radius + MARGIN_MIN + 1.5 * h * m.speed_bound;
                if m.near(local_point(&m.pivot, pose.1), reach) {
                    c.wake_owner(&mut self.owners, owner);
                }
            }
        }

        // Broad phase: moving geoms by their bounding spheres, swept along x; statics by their boxes.
        self.contacts.clear();
        self.contact_mu.clear();
        self.contact_links.clear();
        self.contact_key.clear();
        let config = GeneralContactConfig::default();
        keys.clear();
        keys.extend((0..c.geoms.len()).map(|i| geom_pose[i].1[0] - c.geoms[i].1.radius - MARGIN_MAX));
        // The sweep order: the geoms by key, ties by index (what a stable sort of `0..n` by key gives), by insertion
        // from the last substep's order. Geoms move little in a substep, so that order is all but this one, and the
        // sort does a few hundred comparisons where sorting `0..n` afresh did thousands. Keys by `total_cmp`, then
        // indices, are a total order: from any order of the indices, the sort ends in this one.
        if order.len() != c.geoms.len() {
            order.clear();
            order.extend(0..c.geoms.len());
        }
        let before = |a: usize, b: usize| keys[a].total_cmp(&keys[b]).then(a.cmp(&b)).is_lt();
        for i in 1..order.len() {
            let x = order[i];
            let mut j = i;
            while j > 0 && before(x, order[j - 1]) {
                order[j] = order[j - 1];
                j -= 1;
            }
            order[j] = x;
        }
        // A pair's margin is at most `half_margin(a) + half_margin(b)`, so once `b`'s sweep key passes `a`'s reach plus
        // the largest half margin, no later `b` can pass the sphere test: the sweep stops there instead of `MARGIN_MAX`
        // further on, and visits the same candidates in the same order.
        let half_margin = |i: usize| 0.5 * MARGIN_MIN + 1.5 * h * geom_pose[i].2;
        let hm_max = (0..c.geoms.len()).map(half_margin).fold(0.0, f64::max);
        // What the pair test reads of each geom, gathered once into sweep order: the sweep visits thousands of pairs a
        // substep, and reading each through the geom, pose and owner tables was most of the substep's own time.
        sweep.clear();
        sweep.extend(order.iter().map(|&i| {
            let (oi, g) = &c.geoms[i];
            SweepGeom {
                key: keys[i], pos: geom_pose[i].1, radius: g.radius, speed: geom_pose[i].2, geom: i, owner: *oi,
                local: g.link - c.owner_link0[*oi], asleep: self.owners[*oi].asleep,
            }
        }));
        candidates.clear();
        // Whether a candidate pairs a sleeper with a moving body: if none does, the wake rule below has nothing to do.
        let mut wake = false;
        for (k, a) in sweep.iter().enumerate() {
            let reach = a.pos[0] + a.radius + half_margin(a.geom) + hm_max - MARGIN_MAX + 1e-9;
            // The links of its own owner `a` may collide with: its row of the owner's self-pair table (none without one).
            let self_row = c.self_pairs[a.owner].as_ref().map(|(n, ok)| &ok[a.local * n..(a.local + 1) * n]);
            for b in &sweep[k + 1..] {
                if b.key > reach {
                    break;
                }
                if a.asleep && b.asleep {
                    continue;
                }
                // Two geoms of one owner, only as its table allows. That covers two geoms of one link too (one link has
                // one owner, and the table's diagonal is false; an owner without a table never collides with itself).
                if a.owner == b.owner && !self_row.is_some_and(|row| row[b.local]) {
                    continue;
                }
                let margin = (MARGIN_MIN + 1.5 * h * (a.speed + b.speed)).min(MARGIN_MAX);
                if norm(sub(a.pos, b.pos)) <= a.radius + b.radius + margin {
                    candidates.push((a.geom, b.geom));
                    wake |= a.asleep != b.asleep;
                }
            }
        }
        // A sleeping body within reach of a moving body wakes (its rows join from this substep on).
        if wake {
            let mut woke_any = false;
            for &(a, b) in candidates.iter() {
                let (oa, ob) = (c.geoms[a].0, c.geoms[b].0);
                if self.owners[oa].asleep != self.owners[ob].asleep {
                    let sleeper = if self.owners[oa].asleep { oa } else { ob };
                    c.wake_owner(&mut self.owners, sleeper);
                    woke_any = true;
                }
            }
            if woke_any {
                // Propagate wakes across touching sleepers (e.g., a sleeping prop resting on a sleeping fallen robot)
                // and re-emit all broad-phase pairs skipped while both sides were asleep in the sweep above.
                loop {
                    let mut chained = false;
                    for (k, a) in sweep.iter().enumerate() {
                        if !a.asleep {
                            continue;
                        }
                        let a_awake = !self.owners[a.owner].asleep;
                        let reach = a.pos[0] + a.radius + half_margin(a.geom) + hm_max - MARGIN_MAX + 1e-9;
                        for b in &sweep[k + 1..] {
                            if b.key > reach {
                                break;
                            }
                            if !b.asleep || a.owner == b.owner {
                                continue;
                            }
                            let b_awake = !self.owners[b.owner].asleep;
                            if a_awake == b_awake {
                                continue;
                            }
                            let margin = (MARGIN_MIN + 1.5 * h * (a.speed + b.speed)).min(MARGIN_MAX);
                            if norm(sub(a.pos, b.pos)) <= a.radius + b.radius + margin {
                                let sleeper = if a_awake { b.owner } else { a.owner };
                                c.wake_owner(&mut self.owners, sleeper);
                                chained = true;
                            }
                        }
                    }
                    if !chained {
                        break;
                    }
                }
                for (k, a) in sweep.iter().enumerate() {
                    if !a.asleep || self.owners[a.owner].asleep {
                        continue;
                    }
                    let reach = a.pos[0] + a.radius + half_margin(a.geom) + hm_max - MARGIN_MAX + 1e-9;
                    let self_row = c.self_pairs[a.owner].as_ref().map(|(n, ok)| &ok[a.local * n..(a.local + 1) * n]);
                    for b in &sweep[k + 1..] {
                        if b.key > reach {
                            break;
                        }
                        if !b.asleep || self.owners[b.owner].asleep {
                            continue;
                        }
                        if a.owner == b.owner && !self_row.is_some_and(|row| row[b.local]) {
                            continue;
                        }
                        let margin = (MARGIN_MIN + 1.5 * h * (a.speed + b.speed)).min(MARGIN_MAX);
                        if norm(sub(a.pos, b.pos)) <= a.radius + b.radius + margin {
                            candidates.push((a.geom, b.geom));
                        }
                    }
                }
            }
        }
        // Narrow phase: moving pairs.
        let hulls = &self.hulls;
        let posed = |shape: Shape, pose: ColliderPose| match shape {
            Shape::Prim(s) => PosedConvexCollider::from_shape(s, pose),
            Shape::Hull(i) => PosedConvexCollider::from_hull(&hulls[i], pose),
        };
        let geom_of = |s: Shape| match s {
            Shape::Prim(p) => ConvexGeom::from_shape(p),
            Shape::Hull(i) => ConvexGeom::Hull(&hulls[i]),
        };
        // Odometers: the most any point of each geom moved since the last substep.
        for (i, (now, _, _)) in geom_pose.iter().enumerate() {
            if let Some(then) = c.prev[i] {
                let mut tr = 0.0;
                for r in 0..3 {
                    for k in 0..3 {
                        tr += now.rotation[r][k] * then.rotation[r][k];
                    }
                }
                c.odo[i] += norm(sub(now.position, then.position)) + c.shape_rad[i] * (3.0 - tr).max(0.0).sqrt();
            }
            c.prev[i] = Some(*now);
            // And in its robot's root frame (only a robot's geoms pair with geoms of their own owner).
            let oi = c.geoms[i].0;
            if c.self_pairs[oi].is_some() {
                let root = c.owner_link0[oi];
                let (rr, d) = (&c.link_rot[root], sub(now.position, c.link_pos[root]));
                let rot: [f64; 9] = core::array::from_fn(|k| {
                    let (r, j) = (k / 3, k % 3);
                    rr[r] * now.rotation[0][j] + rr[3 + r] * now.rotation[1][j] + rr[6 + r] * now.rotation[2][j]
                });
                let pos = [0, 1, 2].map(|r| rr[r] * d[0] + rr[3 + r] * d[1] + rr[6 + r] * d[2]);
                if let Some((rot0, pos0)) = c.rprev[i] {
                    let mut f2 = 0.0;
                    for k in 0..9 {
                        f2 += (rot[k] - rot0[k]) * (rot[k] - rot0[k]);
                    }
                    c.rodo[i] += norm(sub(pos, pos0)) + c.shape_rad[i] * (0.5 * f2).sqrt();
                }
                c.rprev[i] = Some((rot, pos));
            }
        }
        let ng = c.geoms.len();
        for &(a, b) in candidates.iter() {
            let margin = (MARGIN_MIN + 1.5 * h * (geom_pose[a].2 + geom_pose[b].2)).min(MARGIN_MAX);
            // The broad phase's spheres bound each geom about its link's origin (as the wake rule above needs); about
            // the geom's own origin its shape's radius bounds it, and spheres that far apart have no contacts.
            if norm(sub(geom_pose[a].1, geom_pose[b].1)) > c.shape_rad[a] + c.shape_rad[b] + margin + SEP_SLACK {
                self.narrow_counts[3] += 1;
                continue;
            }
            let (ka, kb) = (a.min(b), a.max(b));
            let slot = ka * ng + kb;
            // The root budget is −∞ but for two geoms of one robot.
            let [world_budget, root_budget] = c.sep_budget[slot];
            if world_budget - c.odo[ka] - c.odo[kb] > margin + SEP_SLACK
                || root_budget - c.rodo[ka] - c.rodo[kb] > margin + SEP_SLACK
            {
                self.narrow_counts[2] += 1;
                continue;
            }
            // A pair GJK last left unproven keeps that query's two witness points, one in each shape (a convex
            // combination of the shape's support points). Both stay in their shapes as the geoms move, so their
            // distance now bounds the pair's distance from above, and GJK's lower bound from below. Witnesses at most
            // the margin apart leave no room for a lower bound past `margin + SEP_SLACK` (the slack covers the
            // rounding of the bound and of the two points): the proof below would fail, and the pair goes straight to
            // its contact query, as it would after the proof. A pair in contact is that pair nearly every substep.
            let unproven = c.witness.get(&slot).is_some_and(|&(wa, wb)| {
                norm(sub(posed_point(&geom_pose[ka].0, wa), posed_point(&geom_pose[kb].0, wb))) <= margin
            });
            if !unproven {
                let (sa, sb) = (c.geoms[ka].1.shape, c.geoms[kb].1.shape);
                // Prove the pair apart (a lower bound past the margin), or else query its contacts.
                let proof = ccd_query(
                    &PosedConvex { geom: geom_of(sa), pose: geom_pose[ka].0, margin: 0.0 },
                    &PosedConvex { geom: geom_of(sb), pose: geom_pose[kb].0, margin: 0.0 },
                    &CcdConfig {
                        max_iterations: config.max_iterations,
                        tolerance: config.tolerance,
                        dist_cutoff: margin + SEP_LOOKAHEAD,
                        run_epa: false,
                    },
                    &mut self.scratch,
                    None,
                );
                match proof {
                    Ok(r) if r.separated && r.lower_bound.is_finite() && r.lower_bound > margin + SEP_SLACK => {
                        let root_budget = if c.geoms[ka].0 == c.geoms[kb].0 {
                            r.lower_bound + c.rodo[ka] + c.rodo[kb]
                        } else {
                            f64::NEG_INFINITY
                        };
                        c.sep_budget[slot] = [r.lower_bound + c.odo[ka] + c.odo[kb], root_budget];
                        self.narrow_counts[1] += 1;
                        continue;
                    }
                    Ok(r) if r.x1.iter().chain(&r.x2).all(|x| x.is_finite()) => {
                        c.witness.insert(slot, (local_point(&geom_pose[ka].0, r.x1), local_point(&geom_pose[kb].0, r.x2)));
                    }
                    _ => {}
                }
            }
            c.sep_budget[slot] = [f64::NEG_INFINITY; 2];
            self.narrow_counts[0] += 1;
            let ca = posed(c.geoms[a].1.shape, geom_pose[a].0);
            let cb = posed(c.geoms[b].1.shape, geom_pose[b].0);
            let r = match collide_convex(&ca, &cb, &ContactQuery::new(margin), &config, &mut self.scratch, None,
                &mut self.contact_buf) {
                Ok(r) => r,
                Err(e) => {
                    self.narrowphase_errors += 1;
                    self.last_narrowphase_error = Some(format!("{:?} vs {:?}: {e:?}", c.geoms[a].1.shape, c.geoms[b].1.shape));
                    continue;
                }
            };
            for cp in &self.contact_buf[..r.count] {
                self.contacts.push(ContactRecord {
                    link_a: c.geoms[a].1.link as i64,
                    link_b: c.geoms[b].1.link as i64,
                    point: cp.position,
                    normal: cp.normal,
                    distance: cp.distance,
                    force: [0.0; 3],
                    tangent1: cp.tangent1,
                    tangent2: cp.tangent2,
                });
                self.contact_mu.push(c.geoms[a].1.mu.max(c.geoms[b].1.mu));
                self.contact_links.push((Some(c.geoms[a].1.link), Some(c.geoms[b].1.link)));
                let (la, lb) = (c.geoms[a].1.link, c.geoms[b].1.link);
                self.contact_key.push((la.min(lb), la.max(lb)));
            }
        }
        // Narrow phase: moving against static (the static is side a, its normal points into the moving body).
        for (gi, (go, g)) in c.geoms.iter().enumerate() {
            if self.owners[*go].asleep {
                continue;
            }
            let (gp, gc, speed) = geom_pose[gi];
            let margin = (MARGIN_MIN + 1.5 * h * speed).min(MARGIN_MAX);
            // The floor if the geom's bounding sphere reaches it, and the statics if there are any: without either,
            // nothing here is tested.
            let near_floor = self.floor.filter(|&(height, _)| gc[2] - g.radius <= height + margin);
            if near_floor.is_none() && self.moving.is_empty()
                && self.static_grid.as_ref().is_none_or(|grid| grid.start.is_empty())
            {
                continue;
            }
            let cg = posed(g.shape, gp);
            // The geom's own box: its shape's box (`shape_box`) turned by its pose onto the world axes and grown by the
            // margin and `SEP_SLACK` (far above the rounding of this bound). The floor or a static box that misses it is
            // apart from the shape by more than the margin along a world axis, which is the floor's normal or one of
            // the static's face normals, and `collide_convex` reports no contact there: the floor's distances are its
            // support points' heights, the distances of the general route bound the shapes' distance from above, and
            // the analytic box-box route refuses the pair on that axis of its separating-axis test (sphere and capsule
            // against a box measure the distance itself). A geom's bounding sphere about its link can be several times
            // its own box, and nearly every static it meets is one no contact comes of.
            let (lc, lh) = c.shape_box[gi];
            let grow = margin + SEP_SLACK;
            let (mut lo, mut hi) = ([0.0; 3], [0.0; 3]);
            for k in 0..3 {
                let rk = gp.rotation[k];
                let ck = gp.position[k] + rk[0] * lc[0] + rk[1] * lc[1] + rk[2] * lc[2];
                let ek = rk[0].abs() * lh[0] + rk[1].abs() * lh[1] + rk[2].abs() * lh[2] + grow;
                lo[k] = ck - ek;
                hi[k] = ck + ek;
            }
            if let Some((height, mu)) = near_floor {
                if lo[2] > height {
                    // Its own box clears the floor: no query.
                    self.static_counts[3] += 1;
                } else {
                    self.static_counts[2] += 1;
                    let floor = PosedConvexCollider::from_shape(ColliderShape::Plane, ColliderPose::from_translation([0.0, 0.0, height]));
                    let res = collide_convex(&floor, &cg, &ContactQuery::new(margin), &config, &mut self.scratch, None,
                        &mut self.contact_buf);
                    if let Err(e) = &res {
                        self.narrowphase_errors += 1;
                        self.last_narrowphase_error = Some(format!("floor vs {:?}: {e:?}", g.shape));
                    }
                    if let Ok(r) = res {
                        for cp in &self.contact_buf[..r.count] {
                            self.contacts.push(ContactRecord {
                                link_a: -1, link_b: g.link as i64, point: cp.position, normal: cp.normal,
                                distance: cp.distance, force: [0.0; 3], tangent1: cp.tangent1, tangent2: cp.tangent2,
                            });
                            let dry = mu.max(g.mu);
                            self.contact_mu.push(Self::floor_mu(&self.floor_zones, &self.floor_spill, cp.position[0],
                                cp.position[1], dry));
                            self.contact_links.push((None, Some(g.link)));
                            self.contact_key.push((usize::MAX, g.link));
                        }
                    }
                }
            }
            // The statics whose boxes meet both this geom's reach (its bounding sphere grown by the margin, as a cube) and
            // its own box `lo..hi` (see above), in index order (as a scan of all of them would meet them). Each such
            // static is in a cell the geom's own box shares (the cell of a coordinate never decreases with it), and of
            // those cells it is taken in the first along each axis, `max(its first cell, the box's first cell)`, which
            // is one of its cells: once each, whichever cells it spans, and only statics within reach are kept and
            // sorted (a cell of shelving holds every shelf of its column at its height).
            let mut cand = std::mem::take(&mut self.static_cand);
            cand.clear();
            if let Some(grid) = self.static_grid.as_ref().filter(|grid| !grid.start.is_empty()) {
                let r = g.radius + margin;
                let [nx, ny, _] = grid.n;
                let [i0, j0, k0] = [0, 1, 2].map(|k| grid.cell(k, lo[k]));
                let [i1, j1, k1] = [0, 1, 2].map(|k| grid.cell(k, hi[k]));
                for k in k0..=k1 {
                    for j in j0..=j1 {
                        for i in i0..=i1 {
                            let cell = (k * ny + j) * nx + i;
                            for &(si, first) in &grid.entries[grid.start[cell] as usize..grid.start[cell + 1] as usize] {
                                if usize::from(first[0]).max(i0) != i || usize::from(first[1]).max(j0) != j
                                    || usize::from(first[2]).max(k0) != k
                                {
                                    continue;
                                }
                                let b = grid.aabb[si as usize];
                                let apart = gc[0] + r < b[0] || gc[0] - r > b[3] || gc[1] + r < b[1] || gc[1] - r > b[4]
                                    || gc[2] + r < b[2] || gc[2] - r > b[5];
                                if !apart {
                                    let missed = hi[0] < b[0] || lo[0] > b[3] || hi[1] < b[1] || lo[1] > b[4] || hi[2] < b[2]
                                        || lo[2] > b[5];
                                    if missed {
                                        self.static_counts[1] += 1;
                                    } else {
                                        cand.push(si);
                                    }
                                }
                            }
                        }
                    }
                }
                cand.sort_unstable();
            }
            let fixed = cand.iter().map(|&si| {
                let s = &self.statics[si as usize];
                (s.shape, s.pose, s.mu, usize::MAX - 1 - s.group, margin)
            });
            let moving = self.moving.iter().enumerate().filter_map(|(index, m)| {
                let margin = (MARGIN_MIN + 1.5 * h * (speed + m.speed_bound)).min(MARGIN_MAX);
                let centre = local_point(&m.pivot, gc);
                let reach = g.radius + margin + SEP_SLACK;
                m.near(centre, reach).then_some((index, m, centre, reach, margin))
            }).flat_map(|(index, m, centre, reach, margin)| {
                m.boxes.iter().filter_map(move |&(local, half)| {
                    if (0..3).any(|k| (centre[k] - local[k]).abs() > reach + half[k]) {
                        return None;
                    }
                    let pose = ColliderPose { position: posed_point(&m.pivot, local), rotation: m.pivot.rotation };
                    let shape = Shape::Prim(ColliderShape::Box { half_extents: half });
                    Some((shape, pose, m.mu, moving_base - index, margin))
                })
            });
            for (shape, pose, mu, key, margin) in fixed.chain(moving) {
                self.static_counts[0] += 1;
                let cs = posed(shape, pose);
                let res = match collide_convex(&cs, &cg, &ContactQuery::new(margin), &config, &mut self.scratch, None,
                    &mut self.contact_buf) {
                    Ok(r) => r,
                    Err(e) => {
                        self.narrowphase_errors += 1;
                        self.last_narrowphase_error = Some(format!("fixture {shape:?} vs {:?}: {e:?}", g.shape));
                        continue;
                    }
                };
                for cp in &self.contact_buf[..res.count] {
                    self.contacts.push(ContactRecord {
                        link_a: -1, link_b: g.link as i64, point: cp.position, normal: cp.normal,
                        distance: cp.distance, force: [0.0; 3], tangent1: cp.tangent1, tangent2: cp.tangent2,
                    });
                    self.contact_mu.push(mu.max(g.mu));
                    self.contact_links.push((None, Some(g.link)));
                    self.contact_key.push((key, g.link));
                }
            }
            self.static_cand = cand;
        }

        self.contacts_culled += Self::cull_contacts(&mut self.contacts, &mut self.contact_mu, &mut self.contact_links,
            &mut self.contact_key, cull_order, cull_keep);

        // Rows.
        let mut metas = std::mem::take(&mut self.rows);
        metas.clear();
        self.row_dofs.clear();
        self.row_vals.clear();
        let (acc, touched, dofs, vals) = (&mut self.acc, &mut self.touched, &mut self.row_dofs, &mut self.row_vals);
        // A contact's normal and friction rows, all three from one walk up each side's chain (`point_jacobian3`, into
        // the three thirds of `acc`), then stored in that order from the dofs they share.
        let nv = c.model.dof_count();
        for (ci, rec) in self.contacts.iter_mut().enumerate() {
            let (la, lb) = self.contact_links[ci];
            let mut dirs = [rec.normal, rec.tangent1, rec.tangent2];
            // J·v contains only the dynamic links. Subtract the prescribed velocity of side a at this
            // particular contact, including the hinge's angular contribution to normal and slip speeds.
            let prescribed = moving_base.checked_sub(self.contact_key[ci].0)
                .and_then(|index| self.moving.get(index))
                .map(|m| m.point_velocity(rec.point));
            if let Some(lb) = lb {
                c.point_jacobian3(lb, rec.point, dirs, 1.0, acc, touched);
            }
            if let Some(la) = la {
                c.point_jacobian3(la, rec.point, dirs, -1.0, acc, touched);
            }
            touched.sort_unstable();
            touched.dedup();
            // Sliding: turn the two friction rows (and the contact's tangents) in the tangent plane, the first onto the
            // slip, from the rows' own velocities less the surface's (a rotation of the rows is the same rotation of
            // their directions, and of the prescribed velocity's components along them).
            let (mut s1, mut s2) = touched.iter().fold((0.0, 0.0), |(a, b), &d| (a + acc[nv + d] * c.v[d], b + acc[2 * nv + d] * c.v[d]));
            if let Some(v) = prescribed {
                s1 -= dot(v, dirs[1]);
                s2 -= dot(v, dirs[2]);
            }
            let slip = s1.hypot(s2);
            if slip > SLIP_ALIGN_MPS {
                let (cs, sn) = (s1 / slip, s2 / slip);
                for &d in touched.iter() {
                    let (a1, a2) = (acc[nv + d], acc[2 * nv + d]);
                    acc[nv + d] = cs * a1 + sn * a2;
                    acc[2 * nv + d] = cs * a2 - sn * a1;
                }
                let (t1, t2) = (rec.tangent1, rec.tangent2);
                rec.tangent1 = [0, 1, 2].map(|k| cs * t1[k] + sn * t2[k]);
                rec.tangent2 = [0, 1, 2].map(|k| cs * t2[k] - sn * t1[k]);
                dirs = [rec.normal, rec.tangent1, rec.tangent2];
            }
            for axis in 0..3 {
                let acc = &mut acc[axis * nv..(axis + 1) * nv];
                let (start, len, vel) = Self::flush_sorted(acc, touched, dofs, vals, &c.v);
                if len > 0 {
                    let vel = prescribed.map_or(vel, |v| vel - dot(v, dirs[axis]));
                    let kind = if axis == 0 {
                        RowKind::Normal { contact: ci, gap: rec.distance }
                    } else {
                        RowKind::Friction { contact: ci, axis }
                    };
                    metas.push(RowMeta { start, len, kind, vel });
                }
            }
            touched.clear();
        }
        let mut add = |kind: RowKind, f: &mut dyn FnMut(&mut [f64], &mut Vec<usize>)| -> RowMeta {
            f(acc, touched);
            let (start, len, vel) = Self::flush_row(acc, touched, dofs, vals, &c.v);
            RowMeta { start, len, kind, vel }
        };
        // Joint limits.
        for (li, l) in c.model.links().iter().enumerate() {
            if self.owners[c.link_owner[li]].asleep {
                continue;
            }
            let (Some(lim), Some(qa), Some(d), true) = (l.joint().limits(), c.model.qpos_adr(li), c.model.dof_adr(li), l.joint().is_scalar()) else { continue };
            let q = c.q[qa];
            for (dist, sign) in [(q - lim.lower(), 1.0), (lim.upper() - q, -1.0)] {
                if dist < LIMIT_ENGAGE {
                    let meta = add(RowKind::Limit { dist }, &mut |acc, touched| {
                        acc[d] += sign;
                        touched.push(d);
                    });
                    metas.push(meta);
                }
            }
        }
        // Drive speed limits, inside the solve so every body coupled to the joint sees them.
        for (li, l) in c.model.links().iter().enumerate() {
            if self.owners[c.link_owner[li]].asleep {
                continue;
            }
            let (Some(lim), Some(d), true) = (l.joint().limits(), c.model.dof_adr(li), l.joint().is_scalar()) else { continue };
            let (vmax, v) = (lim.velocity(), c.v[d]);
            if v.abs() > 0.5 * vmax {
                let sign = if v > 0.0 { -1.0 } else { 1.0 };
                metas.push(add(RowKind::Speed { vmax }, &mut |acc, touched| {
                    acc[d] += sign;
                    touched.push(d);
                }));
            }
        }
        // Grasp welds. Keep the six rows of each weld together, in
        // (linear, angular) pairs for world x, y, z.
        #[cfg(not(target_arch = "wasm32"))]
        let weld_start = metas.len();
        for g in &self.grasps {
            let want = c.poses[g.owner_link].compose(g.link_from_prop).map_err(err("weld"))?;
            let have = c.poses[g.prop_link];
            let p = v3(have.translation());
            let e = sub(p, v3(want.translation()));
            let rel = have.rotation().compose(want.rotation().inverse()).map_err(err("weld rotation"))?.matrix().m;
            let phi = rotvec(&rel);
            for k in 0..3 {
                let mut u = [0.0; 3];
                u[k] = 1.0;
                metas.push(add(RowKind::Weld { err: e[k] }, &mut |acc, touched| {
                    Self::point_jacobian(&c.model, &c.poses, g.prop_link, p, u, 1.0, acc, touched);
                    Self::point_jacobian(&c.model, &c.poses, g.owner_link, p, u, -1.0, acc, touched);
                }));
                metas.push(add(RowKind::Weld { err: phi[k] }, &mut |acc, touched| {
                    Self::angular_jacobian(&c.model, &c.poses, g.prop_link, u, 1.0, acc, touched);
                    Self::angular_jacobian(&c.model, &c.poses, g.owner_link, u, -1.0, acc, touched);
                }));
            }
        }
        self.rows = metas;

        // Two solves: frictionless, then with friction bounded by the first solve's normal forces.
        let gravity = Vec3::new(self.gravity[0], self.gravity[1], self.gravity[2]);
        normal_force.clear();
        normal_force.resize(self.contacts.len(), 0.0);
        let first_pass = if self.same_step_friction {
            0
        } else {
            // Warm bounds: the previous substep's normal force at the nearest contact (within 1 cm) of the same pair.
            for (ci, rec) in self.contacts.iter().enumerate() {
                let mut best = (0.01f64, 0.0);
                for &(a, b, p, f) in &self.prev_normals {
                    if a == rec.link_a && b == rec.link_b {
                        let d = norm(sub(p, rec.point));
                        if d < best.0 {
                            best = (d, f);
                        }
                    }
                }
                normal_force[ci] = best.1;
            }
            1
        };
        // Bias forces and servo/spring displacements at this configuration (the same in both passes).
        c.ensure_bias(gravity)?;
        disp_passive.clear();
        disp_passive.resize(nv, 0.0);
        disp_act.clear();
        disp_act.resize(nv, 0.0);
        differentiate_pos_into(&c.model, &c.q_ref, &c.q, 1.0, disp_passive).map_err(err("spring displacement"))?;
        differentiate_pos_into(&c.model, &c.q_des, &c.q, 1.0, disp_act).map_err(err("servo displacement"))?;
        // Both contact passes use one motor prediction. Keep the commanded servo intact for the next
        // substep (including a shorter retry), and keep carried loads outside the motor envelope.
        let driven = !self.drives.is_empty();
        if driven {
            self.drives.predict(c, disp_act, h)?;
        }
        applied.clear();
        applied.extend_from_slice(if driven { &self.drives.tau } else { &c.tau });
        // Carried loads: each weight m·g at its point, as generalized forces Jᵀ·(m·g) added to the applied forces.
        if !self.loads.is_empty() {
            let gn = norm(self.gravity);
            let gu = if gn > 0.0 { self.gravity.map(|x| x / gn) } else { [0.0, 0.0, -1.0] };
            let touched = load_touched;
            touched.clear();
            for load in &self.loads {
                let g = c.owner_link0[load.owner] + load.link;
                let (m, o) = (c.link_rot[g], c.link_pos[g]);
                let pt = load.point;
                let p = [
                    o[0] + m[0] * pt[0] + m[1] * pt[1] + m[2] * pt[2],
                    o[1] + m[3] * pt[0] + m[4] * pt[1] + m[5] * pt[2],
                    o[2] + m[6] * pt[0] + m[7] * pt[1] + m[8] * pt[2],
                ];
                Self::point_jacobian(&c.model, &c.poses, g, p, gu, load.mass * gn, applied, touched);
            }
        }
        let any_robot_asleep = self.owners.iter().any(|o| o.kind == OwnerKind::Robot && o.asleep);
        let tree_awake_slice = if any_robot_asleep {
            tree_awake.clear();
            tree_awake.resize(c.model.tree_count(), true);
            for (oi, owner) in self.owners.iter().enumerate() {
                if owner.kind == OwnerKind::Robot && owner.asleep
                    && let Some(tid) = c.model.tree_id(c.owner_link0[oi])
                {
                    tree_awake[tid] = false;
                }
            }
            Some(tree_awake.as_slice())
        } else {
            None
        };
        // The mass matrix depends on the configuration only: one CRBA serves both passes, and the controllers before
        // them (again only if a pass has to grow the workspace, which starts empty).
        for pass in first_pass..2 {
            let mut constraint_rows: Vec<CompliantConstraintRow<'_>> = Vec::with_capacity(self.rows.len());
            index_of_row.clear();
            for (ri, m) in self.rows.iter().enumerate() {
                let (d, j) = (&self.row_dofs[m.start..m.start + m.len], &self.row_vals[m.start..m.start + m.len]);
                let row = match m.kind {
                    // Speculative (separated), or closing fast: it may not close faster than its gap allows within the
                    // substep, so an impact stops at the surface instead of sinking into a soft contact.
                    RowKind::Normal { gap, .. } if gap > 0.0 || m.vel < -0.05 => CompliantConstraintRow {
                        dof_indices: d, jacobian: j, reference_accel: (-gap.max(0.0) / h - m.vel) / h, resistance: R_NORMAL,
                        // Damping only scales the row's regularizer (as on friction rows); the target is `aref`.
                        stiffness: 0.0, damping: 1.0 / h, impedance: D_IMP, timeconst: 0.0, min_resistance: 1e-6,
                        is_unilateral: true, force_lower: 0.0, force_upper: f64::INFINITY,
                    },
                    RowKind::Normal { gap, .. } => CompliantConstraintRow {
                        dof_indices: d, jacobian: j, reference_accel: -B_C * m.vel - K_C * D_IMP * gap,
                        resistance: R_NORMAL, stiffness: K_C, damping: B_C, impedance: D_IMP, timeconst: TIMECONST,
                        min_resistance: 1e-6, is_unilateral: true, force_lower: 0.0, force_upper: f64::INFINITY,
                    },
                    RowKind::Friction { contact, .. } => {
                        if pass == 0 {
                            continue;
                        }
                        let bound = self.contact_mu[contact] * normal_force[contact];
                        if bound <= 1e-9 {
                            continue;
                        }
                        CompliantConstraintRow {
                            dof_indices: d, jacobian: j, reference_accel: -(0.5 / h) * m.vel, resistance: R_TANGENT,
                            stiffness: 0.0, damping: 0.5 / h, impedance: D_IMP, timeconst: 0.0, min_resistance: 1e-6,
                            is_unilateral: false, force_lower: -bound, force_upper: bound,
                        }
                    }
                    RowKind::Limit { dist } => CompliantConstraintRow {
                        dof_indices: d, jacobian: j, reference_accel: -B_C * m.vel - K_C * D_IMP * dist.min(0.0),
                        resistance: R_LIMIT, stiffness: K_C, damping: B_C, impedance: D_IMP, timeconst: TIMECONST,
                        min_resistance: 1e-6, is_unilateral: true, force_lower: 0.0, force_upper: f64::INFINITY,
                    },
                    RowKind::Speed { vmax } => CompliantConstraintRow {
                        dof_indices: d, jacobian: j, reference_accel: (-vmax - m.vel) / h, resistance: R_LIMIT,
                        stiffness: 0.0, damping: 1.0 / h, impedance: D_IMP, timeconst: 0.0, min_resistance: 1e-6,
                        is_unilateral: true, force_lower: 0.0, force_upper: f64::INFINITY,
                    },
                    RowKind::Weld { err } => CompliantConstraintRow {
                        dof_indices: d, jacobian: j, reference_accel: -B_C * m.vel - K_C * D_IMP * err,
                        resistance: R_WELD, stiffness: K_C, damping: B_C, impedance: D_IMP, timeconst: TIMECONST,
                        min_resistance: 1e-6, is_unilateral: false, force_lower: f64::NEG_INFINITY,
                        force_upper: f64::INFINITY,
                    },
                };
                constraint_rows.push(row);
                index_of_row.push(ri);
            }
            let inputs = DiscreteMetricInputs {
                timestep: h,
                integrator: ArticulatedIntegrator::DiscreteMetric,
                qfrc_applied: applied,
                qfrc_bias: &c.bias,
                // No other forces: `zero_acc` is nv zeros, never written.
                qfrc_passive_other: &c.zero_acc,
                qfrc_act_other: &c.zero_acc,
                passive_stiffness: &c.pk,
                passive_displacement: disp_passive,
                passive_damping: &c.pd,
                act_stiffness: if driven { &self.drives.kp } else { &c.kp },
                act_displacement: disp_act,
                act_damping: if driven { &self.drives.kd } else { &c.kd },
                cross_couplings: &[],
                constraints: &constraint_rows,
                tree_awake: tree_awake_slice,
                refsafe_enabled: true,
                constraint_tolerance: CONSTRAINT_TOL,
            };
            if constraint_rows.len() > c.dm.max_constraints() {
                let rows = constraint_rows.len();
                if rows > ROW_CAP {
                    return Err(WorldError(format!("{rows} constraint rows in one substep exceed the cap of {ROW_CAP}")));
                }
                c.dm = DiscreteMetricWorkspace::new(&c.model, rows.next_power_of_two().clamp(ROW_START, ROW_CAP))
                    .map_err(err("workspace"))?;
                c.mass_ready = false;
                c.mass_full = false;
            }
            // (`Compiled::ensure_mass`, written out: `inputs` borrows other fields of `c`.)
            if !c.mass_ready {
                if let Some(mask) = tree_awake_slice {
                    crba_into_masked(&c.model, &c.q, Some(mask), &mut c.art, c.dm.raw_mass_mut())
                        .map_err(err("CRBA"))?;
                    c.mass_full = false;
                } else {
                    crba_into(&c.model, &c.q, &mut c.art, c.dm.raw_mass_mut()).map_err(err("CRBA"))?;
                    c.mass_full = true;
                }
                c.mass_ready = true;
            }
            step_discrete_metric_from_mass_into(&c.model, &c.q, &c.v, &inputs, &mut c.dm, &mut c.qn, &mut c.vn)
                .map_err(err("step"))?;
            let forces = c.dm.constraint_forces(constraint_rows.len());
            for (k, &ri) in index_of_row.iter().enumerate() {
                match self.rows[ri].kind {
                    RowKind::Normal { contact, .. } => {
                        normal_force[contact] = forces[k];
                        self.contacts[contact].force[0] = forces[k];
                    }
                    RowKind::Friction { contact, axis } => self.contacts[contact].force[axis] = forces[k],
                    _ => {}
                }
            }
        }
        // Only the final pass includes friction. Some earlier friction
        // rows can be omitted, so use the solver's row map for the welds.
        #[cfg(not(target_arch = "wasm32"))]
        if !self.grasps.is_empty() {
            let forces = c.dm.constraint_forces(index_of_row.len());
            let first = index_of_row.partition_point(|&ri| ri < weld_start);
            for (i, g) in self.grasps.iter_mut().enumerate() {
                let k = first + 6 * i;
                let start = weld_start + 6 * i;
                if !index_of_row.iter().skip(k).take(6).copied().eq(start..start + 6) {
                    return Err(WorldError("missing grasp constraint rows".into()));
                }
                let axis = |j: usize| Vec3::new(forces[j], forces[j + 2], forces[j + 4]);
                g.last = Some(GraspSample {
                    start_s: self.time,
                    end_s: self.time + h,
                    world_from_wrist: c.poses[g.owner_link],
                    world_from_prop: c.poses[g.prop_link],
                    wrist_twist: c.twists[g.owner_link],
                    prop_twist: c.twists[g.prop_link],
                    on_prop: Wrench::new(axis(k + 1), axis(k)),
                });
            }
        }
        if driven {
            self.drives.reconcile(c, disp_act, h)?;
        }
        // The substep's forces are final: each owner's bumper reads them (and nothing reads the bumpers back).
        self.bumpers.resize(self.owners.len(), Bumper::EMPTY);
        Self::accumulate_bumpers(&self.contacts, &self.contact_key, &c.link_owner, &c.foot_link,
            self.floor.map_or(0.0, |(height, _)| height), h, bump_items, bump_sub, &mut self.bumpers);
        if self.slip_readback {
            let nl = c.link_owner.len();
            self.foot_floor.resize(nl, FootFloor::EMPTY);
            let mut slip = vec![0.0f64; self.contacts.len()];
            for m in &self.rows {
                if let RowKind::Friction { contact, .. } = m.kind {
                    slip[contact] = slip[contact].hypot(m.vel);
                }
            }
            // Per link, this substep's floor contacts: Σ f_n, Σ μ·f_n, Σ f_t, Σ f_n·(slip speed), and the lowest μ.
            let mut sums: BTreeMap<usize, (f64, f64, [f64; 3], f64, f64)> = BTreeMap::new();
            for (ci, rec) in self.contacts.iter().enumerate() {
                let key = self.contact_key[ci];
                if key.0 != usize::MAX || rec.force[0] <= 0.0 {
                    continue;
                }
                let s = sums.entry(key.1).or_insert((0.0, 0.0, [0.0; 3], 0.0, f64::INFINITY));
                s.0 += rec.force[0];
                s.1 += self.contact_mu[ci] * rec.force[0];
                for k in 0..3 {
                    s.2[k] += rec.force[1] * rec.tangent1[k] + rec.force[2] * rec.tangent2[k];
                }
                s.3 += rec.force[0] * slip[ci];
                s.4 = s.4.min(self.contact_mu[ci]);
            }
            let g = norm(self.gravity);
            for (link, (load, cap, ft, v, mu)) in sums {
                let weight: f64 = g * self.owners[c.link_owner[link]].links.iter().map(|l| l.inertia().mass()).sum::<f64>();
                if load < FOOT_LOADED * weight {
                    continue;
                }
                let speed = v / load;
                let sliding = speed > SLIP_ALIGN_MPS;
                self.foot_floor[link].add(&FootFloor {
                    loaded_s: h,
                    normal_ns: h * load,
                    peak_use: if cap > 0.0 { norm(ft) / cap } else { 0.0 },
                    mu_min: mu,
                    slide_m: if sliding { h * speed } else { 0.0 },
                    slide_s: if sliding { h } else { 0.0 },
                });
            }
        }
        if self.torque_readback {
            self.torques.resize(self.owners.len(), None);
            for (oi, owner) in self.owners.iter().enumerate() {
                if owner.kind != OwnerKind::Robot {
                    continue;
                }
                let base = c.owner_link0[oi];
                let first = (base..base + owner.links.len()).find_map(|g| c.model.dof_adr(g)).unwrap_or(0);
                let rb = self.torques[oi].get_or_insert_with(|| {
                    let dof: Vec<usize> = (base..base + owner.links.len())
                        .filter(|&g| c.model.links()[g].joint().is_scalar())
                        .filter_map(|g| c.model.dof_adr(g))
                        .collect();
                    let effort = dof.iter().map(|&d| c.effort[d]).collect();
                    TorqueReadback::fresh(dof.iter().map(|&d| d - first).collect(), effort)
                });
                rb.span_s += h;
                rb.substeps += 1;
                for k in 0..rb.dof.len() {
                    let d = first + rb.dof[k];
                    let v1 = c.vn[d];
                    // The servo force of the step: −kp·(u0 + h·v′) − kd·v′, with u0 = q ⊖ q_des (`disp_act`).
                    let tau = if driven {
                        self.drives.tau[d] - self.drives.kp[d] * (disp_act[d] + h * v1) - self.drives.kd[d] * v1
                    } else {
                        c.tau[d] - c.kp[d] * (disp_act[d] + h * v1) - c.kd[d] * v1
                    };
                    let (mag, power) = (tau.abs(), (tau * v1).abs());
                    rb.tau[k] = tau;
                    rb.peak_tau[k] = rb.peak_tau[k].max(mag);
                    if rb.effort[k] > 0.0 {
                        rb.peak_ratio[k] = rb.peak_ratio[k].max(mag / rb.effort[k]);
                        if mag > rb.effort[k] {
                            rb.over_s[k] += h;
                        }
                    }
                    rb.energy_j[k] += power * h;
                    rb.peak_power_w[k] = rb.peak_power_w[k].max(power);
                }
            }
        }
        owner_has_contact.clear();
        owner_has_contact.resize(self.owners.len(), false);
        for &(la, lb) in &self.contact_links {
            if let Some(a) = la {
                owner_has_contact[c.link_owner[a]] = true;
            }
            if let Some(b) = lb {
                owner_has_contact[c.link_owner[b]] = true;
            }
        }
        for (oi, owner) in self.owners.iter_mut().enumerate() {
            if owner.asleep {
                continue;
            }
            match owner.kind {
                OwnerKind::Prop => {
                    let vg = c.model.dof_adr(c.owner_link0[oi]).expect("free root");
                    let lin = norm([c.vn[vg], c.vn[vg + 1], c.vn[vg + 2]]);
                    let ang = norm([c.vn[vg + 3], c.vn[vg + 4], c.vn[vg + 5]]);
                    let held = self.grasps.iter().any(|g| g.prop_link == c.owner_link0[oi]);
                    // The hold replaces the free joint's applied force. Never let it
                    // mask a latched command or omit the support of an external load.
                    let driven = c.tau[vg..vg + 6].iter().any(|&force| force != 0.0)
                        || self.loads.iter().any(|load| load.owner == oi);
                    owner.still = if lin < 2e-3 && ang < 2e-2 && !held && !driven {
                        owner.still + 1
                    } else {
                        0
                    };
                    if owner.still >= 50 {
                        // Asleep: at rest, held in place by exactly its weight's opposite (free-joint linear dofs are world).
                        owner.asleep = true;
                        let m: f64 = owner.links.iter().map(|l| l.inertia().mass()).sum();
                        c.vn[vg..vg + 6].fill(0.0);
                        for k in 0..3 {
                            c.tau[vg + k] = -m * self.gravity[k];
                        }
                    }
                }
                OwnerKind::Robot => {
                    let base = c.owner_link0[oi];
                    let end = base + owner.links.len();
                    let Some(vg) = c.model.dof_adr(base) else { continue };
                    if c.model.links()[base].joint().dof_count() != 6 {
                        continue;
                    }
                    let owner_nv: usize = (base..end).map(|g| c.model.links()[g].joint().dof_count()).sum();
                    let dofs = vg..vg + owner_nv;
                    let passive = !self.drives.has_owner(oi)
                        && !self.grasps.iter().any(|g| (base..end).contains(&g.owner_link) || (base..end).contains(&g.prop_link))
                        && dofs.clone().all(|d| c.kp[d] == 0.0 && c.tau[d] == 0.0 && c.pk[d] == 0.0);
                    let still = passive
                        && owner_has_contact[oi]
                        && norm([c.vn[vg], c.vn[vg + 1], c.vn[vg + 2]]) < ROBOT_SLEEP_LIN_MPS
                        && norm([c.vn[vg + 3], c.vn[vg + 4], c.vn[vg + 5]]) < ROBOT_SLEEP_ANG_RPS
                        && (vg + 6..vg + owner_nv).all(|d| c.vn[d].abs() < ROBOT_SLEEP_JOINT_RPS);
                    owner.still_s = if still { owner.still_s + h } else { 0.0 };
                    if owner.still_s + 1e-12 >= ROBOT_SLEEP_TIME_S {
                        owner.asleep = true;
                        c.vn[dofs].fill(0.0);
                    }
                }
                OwnerKind::Door => {}
            }
        }
        self.prev_normals.clear();
        for rec in &self.contacts {
            self.prev_normals.push((rec.link_a, rec.link_b, rec.point, rec.force[0]));
        }
        std::mem::swap(&mut c.q, &mut c.qn);
        std::mem::swap(&mut c.v, &mut c.vn);
        // A new state: what was computed from the last one no longer holds.
        c.kinematics_ready = false;
        c.bias_ready = false;
        c.mass_ready = false;
        c.mass_full = false;
        // Last-resort guard: FrankenSim's kinematics refuse a joint beyond its velocity limit; the speed rows above keep
        // the solve inside it, so this only trims rounding.
        for (li, l) in c.model.links().iter().enumerate() {
            if let (Some(lim), Some(d), true) = (l.joint().limits(), c.model.dof_adr(li), l.joint().is_scalar()) {
                c.v[d] = c.v[d].clamp(-lim.velocity(), lim.velocity());
            }
        }
        self.time += h;
        Ok(())
    }

    /// Add one substep of length `h` to every owner's [`Bumper`] from its final contacts (`keys` are the contacts' pair
    /// keys, as `cull_contacts` groups them; `ground` is the floor's height). Reads the contacts only.
    #[allow(clippy::too_many_arguments)]
    fn accumulate_bumpers(contacts: &[ContactRecord], keys: &[(usize, usize)], link_owner: &[usize], foot_link: &[bool],
        ground: f64, h: f64, items: &mut Vec<((usize, usize), usize)>, sub: &mut Vec<f64>, bumpers: &mut [Bumper]) {
        let nl = link_owner.len();
        for b in bumpers.iter_mut() {
            b.substeps += 1;
            b.span_s += h;
            b.min_substep_s = if b.substeps == 1 { h } else { b.min_substep_s.min(h) };
        }
        sub.clear();
        sub.resize(bumpers.len(), 0.0);
        items.clear();
        for (ci, (rec, &key)) in contacts.iter().zip(keys).enumerate() {
            // The floor's key is `(usize::MAX, link)`, a fixture's `(usize::MAX - 1 - group, link)`: both above every link.
            let standing = key.0 == usize::MAX
                || (key.0 >= nl && rec.normal[2].abs() > 0.7 && (foot_link[key.1] || rec.point[2] < ground + BUMPER_GROUND_M));
            if !standing {
                items.push((key, ci));
            }
        }
        if items.is_empty() {
            bumpers.iter_mut().for_each(|b| b.last_n = 0.0);
            return;
        }
        items.sort_unstable();
        let credit = |b: &mut Bumper, best: &mut f64, f: f64, link: usize, other: i64, point: [f64; 3]| {
            b.impulse_ns += h * f;
            if f > b.peak_n {
                b.peak_n = f;
                b.link = link as i64;
                b.other = other;
                b.point = point;
                b.substep_s = h;
            }
            *best = best.max(f);
        };
        let mut start = 0;
        while start < items.len() {
            let key = items[start].0;
            let (mut f, mut p, mut w) = ([0.0; 3], [0.0; 3], 0.0);
            let mut end = start;
            while end < items.len() && items[end].0 == key {
                let rec = &contacts[items[end].1];
                // The force on the pair's second link (`force` acts on side b, the opposite on side a): two geoms of the
                // same two links can meet with their sides either way round.
                let s = if rec.link_b == key.1 as i64 { 1.0 } else { -1.0 };
                for k in 0..3 {
                    f[k] += s * (rec.force[0] * rec.normal[k] + rec.force[1] * rec.tangent1[k] + rec.force[2] * rec.tangent2[k]);
                    p[k] += rec.force[0].max(0.0) * rec.point[k];
                }
                w += rec.force[0].max(0.0);
                end += 1;
            }
            let point = if w > 0.0 { p.map(|x| x / w) } else { contacts[items[start].1].point };
            let mag = norm(f);
            if key.0 >= nl {
                let o = link_owner[key.1];
                credit(&mut bumpers[o], &mut sub[o], mag, key.1, -1, point);
            } else {
                let (la, lb) = key;
                let (oa, ob) = (link_owner[la], link_owner[lb]);
                if oa == ob {
                    let b = &mut bumpers[oa];
                    if mag > b.self_peak_n {
                        b.self_peak_n = mag;
                        b.self_link = la as i64;
                        b.self_other = lb as i64;
                    }
                } else {
                    credit(&mut bumpers[oa], &mut sub[oa], mag, la, lb as i64, point);
                    credit(&mut bumpers[ob], &mut sub[ob], mag, lb, la as i64, point);
                }
            }
            start = end;
        }
        for (b, &s) in bumpers.iter_mut().zip(sub.iter()) {
            b.last_n = s;
        }
    }

    /// An owner's [`Bumper`] over the substeps since it was last taken, and a fresh one started. Reading it changes
    /// nothing in the world's motion.
    pub fn take_bumper(&mut self, id: &str) -> R<Bumper> {
        let oi = self.owner_index(id)?;
        if self.bumpers.len() < self.owners.len() {
            self.bumpers.resize(self.owners.len(), Bumper::EMPTY);
        }
        Ok(std::mem::replace(&mut self.bumpers[oi], Bumper::EMPTY))
    }

    /// Read back, from the next substep on, the torque every robot joint delivers (see [`TorqueReadback`]); `false`
    /// stops it and drops what was read. It only reads: the motion is the same either way.
    pub fn set_torque_readback(&mut self, on: bool) {
        self.torque_readback = on;
        if !on {
            self.torques.clear();
        }
    }

    /// Whether [`Self::set_torque_readback`] is on.
    #[must_use]
    pub fn torque_readback(&self) -> bool {
        self.torque_readback
    }

    /// A robot's [`TorqueReadback`] since it was last taken, and a fresh one started (its last torques kept). `None`
    /// while the readback is off or before its first substep with it on.
    pub fn take_torques(&mut self, id: &str) -> R<Option<TorqueReadback>> {
        let oi = self.owner_index(id)?;
        let Some(rb) = self.torques.get_mut(oi).and_then(Option::as_mut) else { return Ok(None) };
        let mut fresh = TorqueReadback::fresh(rb.dof.clone(), rb.effort.clone());
        fresh.tau.clone_from(&rb.tau);
        Ok(Some(std::mem::replace(rb, fresh)))
    }

    /// The torques a robot's joints delivered in the last substep, as [`Self::take_torques`] has them, without taking
    /// the readback.
    #[must_use]
    pub fn last_torques(&self, id: &str) -> Option<&TorqueReadback> {
        let oi = self.owner_index(id).ok()?;
        self.torques.get(oi).and_then(Option::as_ref)
    }

    /// The generalized forces on an owner's dofs, in its own dof order (root free joint first): its bias forces at the
    /// present state (Newton–Euler at zero joint acceleration, under gravity), and what its contacts of the last substep
    /// apply (Σ Jᵀ·F over the contacts on its links, at the present link poses). For a body at rest, its joints' torques
    /// make up the difference: τ = bias − contact force (with a load it carries, `set_link_load`, adding its own).
    pub fn owner_generalized_forces(&mut self, id: &str) -> R<(Vec<f64>, Vec<f64>)> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let gravity = Vec3::new(self.gravity[0], self.gravity[1], self.gravity[2]);
        let c = self.compiled.as_mut().expect("compiled");
        c.ensure_kinematics()?;
        c.ensure_bias(gravity)?;
        let links = c.owner_link0[oi]..c.owner_link0[oi] + self.owners[oi].links.len();
        let first = links.clone().find_map(|g| c.model.dof_adr(g)).ok_or_else(|| WorldError(format!("{id} has no dofs")))?;
        let nv: usize = links.clone().map(|g| c.model.links()[g].joint().dof_count()).sum();
        let mut acc = vec![0.0; c.model.dof_count()];
        let mut touched = Vec::new();
        for rec in &self.contacts {
            let f: [f64; 3] = core::array::from_fn(|k| {
                rec.force[0] * rec.normal[k] + rec.force[1] * rec.tangent1[k] + rec.force[2] * rec.tangent2[k]
            });
            for (link, sign) in [(rec.link_b, 1.0), (rec.link_a, -1.0)] {
                if link >= 0 && links.contains(&(link as usize)) {
                    Self::point_jacobian(&c.model, &c.poses, link as usize, rec.point, f, sign, &mut acc, &mut touched);
                }
            }
        }
        Ok((c.bias[first..first + nv].to_vec(), acc[first..first + nv].to_vec()))
    }

    /// World pose `[x, y, z, qw, qx, qy, qz]` of every link, in the world's link order.
    pub fn link_poses(&mut self) -> R<Vec<f64>> {
        self.compile()?;
        let c = self.compiled.as_mut().expect("compiled");
        let kin = forward_kinematics_into(&c.model, BaseState::stationary(Se3::identity()), &c.q, &c.v, &mut c.art)
            .map_err(err("FK"))?;
        let mut out = Vec::with_capacity(kin.world_from_link.len() * 7);
        for p in kin.world_from_link {
            out.extend_from_slice(&v3(p.translation()));
            out.extend_from_slice(&quat_of(p.rotation()));
        }
        Ok(out)
    }

    /// Names of the world's links, `<owner>/<link>`, in order.
    pub fn link_names(&mut self) -> R<Vec<String>> {
        self.compile()?;
        Ok(self.compiled.as_ref().expect("compiled").model.links().iter().map(|l| l.name().to_owned()).collect())
    }

    /// Whether an owner (`Prop` or passive damped `Robot`) is currently asleep.
    pub fn is_asleep(&self, id: &str) -> R<bool> {
        Ok(self.owners[self.owner_index(id)?].asleep)
    }

    /// An owner's local configuration and velocity (root free joint first).
    pub fn owner_state(&mut self, id: &str) -> R<(Vec<f64>, Vec<f64>)> {
        let (mut q, mut v) = (Vec::new(), Vec::new());
        self.owner_state_into(id, &mut q, &mut v)?;
        Ok((q, v))
    }

    /// [`Self::owner_state`] written into `q` and `v` (emptied first), for a caller that reads it every control period
    /// and keeps its buffers rather than allocating two vectors each time.
    pub fn owner_state_into(&mut self, id: &str, q: &mut Vec<f64>, v: &mut Vec<f64>) -> R<()> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let c = self.compiled.as_ref().expect("compiled");
        q.clear();
        v.clear();
        let base = c.owner_link0[oi];
        for li in 0..self.owners[oi].links.len() {
            let g = base + li;
            let joint = c.model.links()[g].joint();
            if let (Some(qa), Some(va)) = (c.model.qpos_adr(g), c.model.dof_adr(g)) {
                q.extend_from_slice(&c.q[qa..qa + joint.qpos_count()]);
                v.extend_from_slice(&c.v[va..va + joint.dof_count()]);
            }
        }
        Ok(())
    }

    /// An owner's forward kinematics, bias forces (Newton–Euler at zero joint acceleration, under gravity, no external
    /// wrench) and dense mass matrix at the present state, in its own link and dof order: its part of what the next
    /// substep computes for the whole forest, computed now if it has not been and kept for that substep (see
    /// `Compiled::poses`). A controller asks for its robot's every control period instead of computing them on its own
    /// model of the robot, the same links in the same order: forward kinematics, Newton–Euler and the composite-rigid-
    /// body algorithm treat each tree of the forest on its own (a link's results depend on its own joint, its ancestors'
    /// and, for the mass and the bias, its descendants', summed in link order), so its part here is bit for bit what it
    /// would compute itself. `frames` gets its links' poses lowered to a rotation matrix and an origin
    /// (`Compiled::link_rot`, `Compiled::link_pos`), as the controller would lower them from `kin`.
    pub(crate) fn owner_dynamics_into(&mut self, id: &str, kin: &mut Kinematics, frames: &mut Vec<([f64; 9], [f64; 3])>,
        bias: &mut Vec<f64>, mass: &mut Vec<f64>) -> R<()> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let gravity = Vec3::new(self.gravity[0], self.gravity[1], self.gravity[2]);
        let c = self.compiled.as_mut().expect("compiled");
        c.ensure_kinematics()?;
        c.ensure_bias(gravity)?;
        c.ensure_mass(&self.owners, self.owners[oi].asleep)?;
        let links = c.owner_link0[oi]..c.owner_link0[oi] + self.owners[oi].links.len();
        // Its dofs follow one another in its links' order.
        let first = links.clone().find_map(|g| c.model.dof_adr(g)).ok_or_else(|| WorldError(format!("{id} has no dofs")))?;
        let nv: usize = links.clone().map(|g| c.model.links()[g].joint().dof_count()).sum();
        kin.world_from_link.clear();
        kin.world_from_link.extend_from_slice(&c.poses[links.clone()]);
        frames.clear();
        frames.extend(c.link_rot[links.clone()].iter().copied().zip(c.link_pos[links.clone()].iter().copied()));
        kin.body_twist.clear();
        kin.body_twist.extend_from_slice(&c.twists[links]);
        bias.clear();
        bias.extend_from_slice(&c.bias[first..first + nv]);
        mass.clear();
        mass.resize(nv * nv, 0.0);
        // Its rows of the forest's lower-triangle mass hold its own dofs' columns only (the trees are apart).
        let (pattern, vals) = (c.dm.pattern(), c.dm.raw_mass().values());
        for i in 0..nv {
            let start = pattern.row_adr()[first + i];
            let row = start..start + pattern.row_nnz()[first + i];
            for (&col, &x) in pattern.col_ind()[row.clone()].iter().zip(&vals[row]) {
                let j = col - first;
                mass[i * nv + j] = x;
                mass[j * nv + i] = x;
            }
        }
        Ok(())
    }

    /// The effective mass [kg] that a contact at material point `p` (world frame) of an owner's link meets along
    /// direction `u` (normalised here): m_eff = 1 / (j · M⁻¹ · jᵀ). Here j = u·J(link, p) is the [`World::point_jacobian`]
    /// row at the present poses, and M is the owner's mass matrix ([`Self::owner_dynamics_into`]). M includes a free
    /// root, so a robot that is not braced recoils as a whole, and the joint servos do not stiffen it. This is the
    /// robot-side mass of ISO/TS 15066's transient-contact model. It is read-only: it fills only the per-state caches
    /// that `owner_dynamics_into` fills and the next substep would compute anyway.
    pub fn point_effective_mass(&mut self, id: &str, link_name: &str, p: [f64; 3], u: [f64; 3]) -> R<f64> {
        let len = dot(u, u).sqrt();
        if !(len.is_finite() && len > 0.0) || !p.iter().all(|x| x.is_finite()) {
            return Err(WorldError("effective mass needs a finite point and a finite, nonzero direction".into()));
        }
        let u = [u[0] / len, u[1] / len, u[2] / len];
        let oi = self.owner_index(id)?;
        let link = self.owners[oi].links.iter().position(|l| l.name() == link_name)
            .ok_or_else(|| WorldError(format!("{id} has no link {link_name}")))?;
        let mut kin = Kinematics { world_from_link: Vec::new(), body_twist: Vec::new() };
        let (mut frames, mut bias, mut mass) = (Vec::new(), Vec::new(), Vec::new());
        self.owner_dynamics_into(id, &mut kin, &mut frames, &mut bias, &mut mass)?;
        let nv = bias.len();
        let c = self.compiled.as_ref().expect("compiled");
        let links = c.owner_link0[oi]..c.owner_link0[oi] + self.owners[oi].links.len();
        let first = links.clone().find_map(|g| c.model.dof_adr(g)).ok_or_else(|| WorldError(format!("{id} has no dofs")))?;
        let mut acc = vec![0.0; c.model.dof_count()];
        let mut touched = Vec::new();
        Self::point_jacobian(&c.model, &c.poses, links.start + link, p, u, 1.0, &mut acc, &mut touched);
        let j = &acc[first..first + nv];
        // M = L·Lᵀ in place (lower triangle), then j·M⁻¹·jᵀ = |L⁻¹·jᵀ|².
        for k in 0..nv {
            let mut d = mass[k * nv + k];
            for s in 0..k {
                d -= mass[k * nv + s] * mass[k * nv + s];
            }
            if !(d.is_finite() && d > 0.0) {
                return Err(WorldError(format!("{id}'s mass matrix is not positive definite at dof {k}")));
            }
            let d = d.sqrt();
            mass[k * nv + k] = d;
            for i in k + 1..nv {
                let mut x = mass[i * nv + k];
                for s in 0..k {
                    x -= mass[i * nv + s] * mass[k * nv + s];
                }
                mass[i * nv + k] = x / d;
            }
        }
        let mut y = j.to_vec();
        let mut inverse = 0.0;
        for i in 0..nv {
            for s in 0..i {
                y[i] -= mass[i * nv + s] * y[s];
            }
            y[i] /= mass[i * nv + i];
            inverse += y[i] * y[i];
        }
        if !(inverse.is_finite() && inverse > 0.0) {
            return Err(WorldError(format!("{id}'s link {link_name} cannot move along that direction at that point")));
        }
        Ok(1.0 / inverse)
    }

    /// Set an owner's local velocity (root free joint first: world linear, body angular).
    pub fn set_owner_velocity(&mut self, id: &str, v: &[f64]) -> R<()> {
        self.compile()?;
        self.invalidate();
        let oi = self.owner_index(id)?;
        if v.len() != self.owners[oi].v.len() {
            return Err(WorldError(format!("{id} has {} velocities, got {}", self.owners[oi].v.len(), v.len())));
        }
        self.owners[oi].v.copy_from_slice(v);
        self.compile()
    }

    /// Keep at most [`CONTACTS_PER_PAIR`] contacts between any two things (two links, or a link and the floor or one
    /// static solid), and fewer if the substep's rows would pass [`ROW_CAP`]. Contacts beyond that between the same
    /// two links add nothing a well-spread few do not: the deepest is kept, then each next one the farthest from those
    /// kept. A robot fallen in a heap, its links pressed into each other through many convex pieces, made thousands of
    /// contacts; every one became three rows of a dense solve, and the substep failed at the cap. Kept contacts stay in
    /// their order, so the result is deterministic. `order` and `keep` are working lists, refilled here.
    fn cull_contacts(contacts: &mut Vec<ContactRecord>, mu: &mut Vec<f64>, links: &mut Vec<(Option<usize>, Option<usize>)>,
        keys: &mut Vec<(usize, usize)>, order: &mut Vec<usize>, keep: &mut Vec<bool>) -> usize {
        let n = contacts.len();
        order.clear();
        order.extend(0..n);
        order.sort_by_key(|&i| keys[i]);
        keep.clear();
        keep.resize(n, false);
        let mut per = CONTACTS_PER_PAIR;
        loop {
            keep.iter_mut().for_each(|k| *k = false);
            let mut kept = 0usize;
            let mut start = 0;
            while start < n {
                let key = keys[order[start]];
                let mut end = start;
                while end < n && keys[order[end]] == key {
                    end += 1;
                }
                let group = &order[start..end];
                if group.len() <= per {
                    group.iter().for_each(|&i| keep[i] = true);
                    kept += group.len();
                } else {
                    let deepest = group
                        .iter()
                        .copied()
                        .min_by(|&a, &b| contacts[a].distance.total_cmp(&contacts[b].distance).then(a.cmp(&b)))
                        .expect("a group has members");
                    let mut chosen = vec![deepest];
                    keep[deepest] = true;
                    while chosen.len() < per {
                        let far = group
                            .iter()
                            .copied()
                            .filter(|&i| !keep[i])
                            .map(|i| {
                                let p = contacts[i].point;
                                let d = chosen.iter().map(|&k| norm(sub(p, contacts[k].point))).fold(f64::INFINITY, f64::min);
                                (d, i)
                            })
                            .max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
                        let Some((_, i)) = far else { break };
                        chosen.push(i);
                        keep[i] = true;
                    }
                    kept += chosen.len();
                }
                start = end;
            }
            // Three rows a contact, and room for the joint limits and welds.
            if 3 * kept + ROW_RESERVE <= ROW_CAP || per == 1 {
                break;
            }
            per /= 2;
        }
        let culled = keep.iter().filter(|&&k| !k).count();
        if culled == 0 {
            return 0;
        }
        let mut k = keep.iter();
        contacts.retain(|_| k.next().copied().unwrap_or(false));
        let mut k = keep.iter();
        mu.retain(|_| k.next().copied().unwrap_or(false));
        let mut k = keep.iter();
        links.retain(|_| k.next().copied().unwrap_or(false));
        let mut k = keep.iter();
        keys.retain(|_| k.next().copied().unwrap_or(false));
        culled
    }

    /// Contacts dropped so far as more than [`CONTACTS_PER_PAIR`] between two things, or past the row budget.
    #[must_use]
    pub fn contacts_culled(&self) -> usize {
        self.contacts_culled
    }

    /// Links of one body that never collide with one another, by name, besides adjacent links and those touching
    /// when imported: a hand's palm and fingers, whose convex hulls are coarser than the fingers and pressed into one
    /// another as the fingers curled (eight contacts a pair, 900 culled in one substep, 0.3 s to solve on a phone).
    /// Each named link still collides with everything else. Names the body does not have are skipped; returns the
    /// pairs added.
    pub fn exclude_self_contacts(&mut self, id: &str, names: &[&str]) -> R<usize> {
        let oi = self.owner_index(id)?;
        let idx: Vec<usize> =
            self.owners[oi].links.iter().enumerate().filter(|(_, l)| names.contains(&l.name())).map(|(i, _)| i).collect();
        let mut added = 0;
        for (k, &a) in idx.iter().enumerate() {
            for &b in &idx[k + 1..] {
                if self.owners[oi].excludes.insert((a.min(b), a.max(b))) {
                    added += 1;
                }
            }
        }
        self.invalidate();
        Ok(added)
    }

    /// Set an owner's local configuration (root free joint first: position, quaternion `[w, x, y, z]`).
    pub fn set_owner_configuration(&mut self, id: &str, q: &[f64]) -> R<()> {
        self.compile()?;
        self.invalidate();
        let oi = self.owner_index(id)?;
        if q.len() != self.owners[oi].q.len() {
            return Err(WorldError(format!("{id} has {} coordinates, got {}", self.owners[oi].q.len(), q.len())));
        }
        self.owners[oi].q.copy_from_slice(q);
        self.compile()
    }

    /// Joint names of an owner, one per link (`None` for its root; an imported fixed joint keeps its name).
    pub fn joint_names(&self, id: &str) -> R<Vec<Option<String>>> {
        Ok(self.owners[self.owner_index(id)?].joint_names.clone())
    }

    /// The joint behind each of an owner's configuration coordinates after its root, in [`Self::owner_state`] order:
    /// one name per scalar joint (fixed joints have no coordinate).
    pub fn owner_q_names(&mut self, id: &str) -> R<Vec<String>> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let c = self.compiled.as_ref().expect("compiled");
        let base = c.owner_link0[oi];
        let owner = &self.owners[oi];
        let mut out = Vec::new();
        for li in 0..owner.links.len() {
            let g = base + li;
            if c.model.qpos_adr(g).is_some() && c.model.links()[g].joint().is_scalar() {
                out.push(owner.joint_names.get(li).cloned().flatten().unwrap_or_default());
            }
        }
        Ok(out)
    }

    /// The last step's contacts.
    #[must_use]
    pub fn contacts(&self) -> &[ContactRecord] {
        &self.contacts
    }

    /// Moving-pair narrow-phase tests so far: contact queries run, separations proven, tests skipped on a proof, and
    /// pairs whose shapes' bounding spheres are apart.
    #[must_use]
    pub fn narrow_counts(&self) -> [usize; 4] {
        self.narrow_counts
    }

    /// Moving-against-static narrow-phase tests so far: contact queries against statics run, statics met within a geom's
    /// reach that miss its own box, floor contact queries run, and floor tests a geom's own box settled.
    #[must_use]
    pub fn static_counts(&self) -> [usize; 4] {
        self.static_counts
    }

    /// How many narrowphase queries FrankenSim has refused since the world was made, and the last refusal.
    #[must_use]
    pub fn narrowphase_errors(&self) -> (usize, Option<&str>) {
        (self.narrowphase_errors, self.last_narrowphase_error.as_deref())
    }

    /// Total contact force [N] on each link from the last step (world frame), in the world's link order.
    pub fn link_contact_forces(&mut self) -> R<Vec<[f64; 3]>> {
        let mut out = Vec::new();
        self.link_contact_forces_into(&mut out)?;
        Ok(out)
    }

    /// [`Self::link_contact_forces`] written into `out` (emptied first), for a caller that reads them every control
    /// period and keeps the buffer.
    pub fn link_contact_forces_into(&mut self, out: &mut Vec<[f64; 3]>) -> R<()> {
        self.compile()?;
        let n = self.compiled.as_ref().expect("compiled").model.link_count();
        out.clear();
        out.resize(n, [0.0; 3]);
        for c in &self.contacts {
            let f: [f64; 3] = core::array::from_fn(|k| {
                c.force[0] * c.normal[k] + c.force[1] * c.tangent1[k] + c.force[2] * c.tangent2[k]
            });
            if c.link_b >= 0 {
                for k in 0..3 {
                    out[c.link_b as usize][k] += f[k];
                }
            }
            if c.link_a >= 0 {
                for k in 0..3 {
                    out[c.link_a as usize][k] -= f[k];
                }
            }
        }
        Ok(())
    }

    /// Global link index range of an owner.
    pub fn owner_links(&mut self, id: &str) -> R<std::ops::Range<usize>> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let c = self.compiled.as_ref().expect("compiled");
        let start = c.owner_link0[oi];
        Ok(start..start + self.owners[oi].links.len())
    }

    /// Total mass of an owner [kg].
    pub fn owner_mass(&self, id: &str) -> R<f64> {
        Ok(self.owners[self.owner_index(id)?].links.iter().map(|l| l.inertia().mass()).sum())
    }

    /// Lowest point of an owner's colliders now, and the lowest bounding point (for placing on a floor).
    pub fn owner_min_z(&mut self, id: &str) -> R<f64> {
        self.compile()?;
        let oi = self.owner_index(id)?;
        let c = self.compiled.as_mut().expect("compiled");
        let kin = forward_kinematics_into(&c.model, BaseState::stationary(Se3::identity()), &c.q, &c.v, &mut c.art)
            .map_err(err("FK"))?;
        let mut lowest = f64::INFINITY;
        for (o, g) in &c.geoms {
            if *o != oi {
                continue;
            }
            let w = kin.world_from_link[g.link].compose(g.local).map_err(err("pose"))?;
            let cp = collider_pose(w);
            let geom = match g.shape {
                Shape::Prim(s) => PosedConvexCollider::from_shape(s, cp),
                Shape::Hull(i) => PosedConvexCollider::from_hull(&self.hulls[i], cp),
            };
            // The support point straight down, from the plane query against a far-below floor.
            let floor = PosedConvexCollider::from_shape(ColliderShape::Plane, ColliderPose::from_translation([0.0, 0.0, -100.0]));
            if let Ok(r) = collide_convex(&floor, &geom, &ContactQuery::new(1000.0), &GeneralContactConfig::default(),
                &mut self.scratch, None, &mut self.contact_buf) {
                for cp in &self.contact_buf[..r.count] {
                    lowest = lowest.min(-100.0 + cp.distance);
                }
            }
        }
        Ok(lowest)
    }

    /// Shift an owner's root vertically so its lowest collider rests `clearance` above `z`.
    pub fn place_on(&mut self, id: &str, z: f64, clearance: f64) -> R<()> {
        let lowest = self.owner_min_z(id)?;
        self.invalidate();
        let oi = self.owner_index(id)?;
        self.owners[oi].q[2] += z + clearance - lowest;
        self.compile()
    }
}
