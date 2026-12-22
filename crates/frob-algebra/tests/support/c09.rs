//! C-09 reference actions and a contact-free, discrete rigid-body referee.
//! The independent integer computation keeps the denominators of the step
//! explicit. The policy path uses the observation and live-context types.

use frob_algebra::FiniteGroup::D2;
use frob_algebra::group::context::{Breaker, Frame, LiveContext, ObsGroup, Support};
use frob_algebra::group::quad::{self, Cohort};
use std::array::from_fn;
use std::ops::{Add, Mul, Sub};

pub type Vector = [i64; 3];

pub trait Subject {
    fn image(g: usize, v: Vector, axial: bool) -> Vector;
    fn observed(design: Cohort) -> Vec<usize>;
    fn breaker(design: Cohort, g: usize) -> Option<Breaker>;
}

pub struct Reference;
pub struct Native;

impl Subject for Reference {
    fn image(g: usize, [x, y, z]: Vector, axial: bool) -> Vector {
        let a = if g & 2 != 0 { -1 } else { 1 };
        let b = if g & 1 != 0 { -1 } else { 1 };
        let d = if axial { a * b } else { 1 };
        [d * a * x, d * b * y, d * z]
    }
    fn observed(design: Cohort) -> Vec<usize> {
        (0..4)
            .filter(|&g| Self::breaker(design, g).is_none())
            .collect()
    }
    fn breaker(design: Cohort, g: usize) -> Option<Breaker> {
        let p = [quad::FRONT_UM, 0, 0];
        let m = [0, quad::PAYLOAD_Y_UM, 0];
        if design != Cohort::Symmetric && Self::image(g, p, false) != p {
            Some(Breaker::Calibration)
        } else if design == Cohort::PayloadLeft && Self::image(g, m, false) != m {
            Some(Breaker::Payload)
        } else {
            None
        }
    }
}

pub fn actual(design: Cohort) -> ObsGroup {
    if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-071")
        && design == Cohort::PayloadLeft
    {
        let subject = quad::observations(design).unwrap();
        let mut key = subject.key().clone();
        key.payload = Some(Vec::new());
        return subject.mechanical().clone().observe(key).unwrap();
    }
    quad::observations(design).unwrap()
}

impl Subject for Native {
    fn image(g: usize, v: Vector, axial: bool) -> Vector {
        let frame = Frame::new(D2, g).unwrap();
        if axial && frame.determinant() < 0 {
            if frob_core::planted!(frob_algebra::planted::CATALOG, "cx-032") {
                return frame.grid_vector(v, false).unwrap();
            }
            if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-066") {
                return v.map(|x| -x);
            }
            if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-068") {
                return v;
            }
        }
        frame.grid_vector(v, axial).unwrap()
    }
    fn observed(design: Cohort) -> Vec<usize> {
        let group = actual(design);
        let subgroup = if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-070") {
            group.mechanical().elements()
        } else {
            group.elements()
        };
        subgroup.elements().to_vec()
    }
    fn breaker(design: Cohort, g: usize) -> Option<Breaker> {
        actual(design).breaker(g)
    }
}

pub fn live(group: &ObsGroup) -> LiveContext {
    LiveContext {
        observation: group.key().clone(),
        gravity: Some([0, 0, -1]),
        terrain: Some(vec![]),
        contacts: Some(vec![
            Support {
                loaded: true,
                slipping: false,
                phase: 0
            };
            4
        ]),
    }
}

pub fn random() -> impl FnMut() -> Vector {
    let mut x = std::env::var("FROB_TEST_SEED").map_or(0, |s| s.parse::<u64>().unwrap());
    move || {
        from_fn(|_| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            i64::from((x >> 32) as u32 % 31) - 15
        })
    }
}

/// x, v, ω, lever arm, applied force, free couple, gravity, surface normal.
/// Surface clearance uses n·x+2048. Even after the largest permitted step
/// this is positive, so the contact-free branch is known independently.
pub type State = [Vector; 8];
pub fn transport<S: Subject>(g: usize, q: State) -> State {
    from_fn(|i| S::image(g, q[i], matches!(i, 2 | 5)))
}

pub fn cross<T: Copy + Mul<Output = T> + Sub<Output = T>>(r: [T; 3], v: [T; 3]) -> [T; 3] {
    from_fn(|i| {
        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
        r[j] * v[k] - r[k] * v[j]
    })
}

/// Point force and couple on a body with unit mass and spherical unit
/// rotational inertia. h = 1/32. Return numerators for denominators
/// (1024,32,32,1024). No production transforms enter this oracle.
pub fn exact([x, v, w, r, f, t, a, n]: State) -> [Vector; 4] {
    let dv: Vector = from_fn(|i| 32 * v[i] + f[i] + a[i]);
    let dx: Vector = from_fn(|i| 1024 * x[i] + dv[i]);
    let torque = cross(r, f);
    let dw = from_fn(|i| 32 * w[i] + torque[i] + t[i]);
    let clearance = 2048 * 1024 + (0..3).map(|i| n[i] * dx[i]).sum::<i64>();
    assert!(clearance > 0);
    [dx, dv, dw, [clearance; 3]]
}

pub trait Float:
    Copy + From<i16> + Into<f64> + Add<Output = Self> + Sub<Output = Self> + Mul<Output = Self>
{
}
impl Float for f32 {}
impl Float for f64 {}

pub fn step<T: Float>(q: State, h: T) -> [[T; 3]; 4] {
    let [x, v, w, r, f, t, a, n] = q.map(|b| b.map(|z| T::from(i16::try_from(z).unwrap())));
    let next_v: [T; 3] = from_fn(|i| v[i] + h * (f[i] + a[i]));
    let next_x: [T; 3] = from_fn(|i| x[i] + h * next_v[i]);
    let torque = cross(r, f);
    let next_w = from_fn(|i| w[i] + h * (t[i] + torque[i]));
    let clearance = (0..3).fold(T::from(2048), |z, i| z + n[i] * next_x[i]);
    [next_x, next_v, next_w, [clearance; 3]]
}

/// Gram matrix of the kinetic energy |ω|² + |v + ω × r|², in (ω,v) order.
pub fn mass(r: Vector) -> [[i64; 6]; 6] {
    let columns: [[i64; 6]; 6] = from_fn(|k| {
        let w = from_fn(|j| i64::from(k == j));
        let lever = cross(w, r);
        from_fn(|i| {
            if i < 3 {
                w[i]
            } else {
                lever[i - 3] + i64::from(k == i)
            }
        })
    });
    from_fn(|i| from_fn(|j| (0..6).map(|k| columns[i][k] * columns[j][k]).sum()))
}

pub fn latch_report(tied_feasible: bool) -> &'static str {
    if tied_feasible {
        "tied solution"
    } else if frob_core::planted!(frob_algebra::planted::CATALOG, "ka-069") {
        "task infeasible"
    } else {
        "excluded tied deterministic class only"
    }
}
