//! A plain rigid-body model shared with the design compiler (RC2-10).
//! All offsets are local SI vectors. The rest pose has aligned link frames.
//! Neither the data nor the MJCF writer depends on a particular engine build.
use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

pub type Point = [f64; 3];

/// The legged template uses ideal joint position drives with no torque cap.
/// Stiffness is N m/rad, damping is N m s/rad.
pub const LEG_SERVO_KP: u32 = 240;
pub const LEG_SERVO_KV: u32 = 6;
/// A driven wheel of the templates gets its whole torque once it is this much slower than told, in rad/s. A gain that does
/// not grow with the motor leaves a heavy cart too little force to drag its wheels sideways, and it does not turn. Of 50
/// random carts on four driven wheels 12 could turn with a gain of 0.4 N m s, 29 with 3 rad/s here and 44 with 2. With 1
/// some turned faster than friction allows.
pub const WHEEL_SERVO_FULL_TORQUE_RAD_S: f64 = 2.;
const STEP_S: f64 = 0.002;
/// Inertia of the rotor behind a driven wheel of the templates, in kg m^2 for each N m of its torque. A light wheel alone is
/// thrown by one step of full torque from too slow to so much too fast that the servo then gives its full torque the other
/// way, and so on: the wheel rattles and the cart stays where it is. With this much, one step changes the speed by at most
/// twice [`WHEEL_SERVO_FULL_TORQUE_RAD_S`].
pub const WHEEL_ROTOR_KG_M2_PER_N_M: f64 = STEP_S / (2. * WHEEL_SERVO_FULL_TORQUE_RAD_S);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box { half: Point, edge: f64 },
    Wheel { radius: f64, width: f64 },
    Capsule { half_axis: Point, radius: f64 },
    Ball { radius: f64 },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    pub shape: Shape,
    pub center: Point,
    pub mass_kg: f64,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Drive {
    Velocity { max_torque: f64 },
    Position,
}

impl Drive {
    /// Inertia of the rotor about the joint, in kg m^2.
    #[must_use]
    pub fn rotor(&self) -> f64 {
        match self {
            Self::Velocity { max_torque } => max_torque * WHEEL_ROTOR_KG_M2_PER_N_M,
            Self::Position => 0.,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Joint {
    Free,
    Rigid,
    Hinge {
        axis: Point,
        damping: f64,
        drive: Option<Drive>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub name: String,
    pub parent: Option<usize>,
    pub position: Point,
    pub joint: Joint,
    pub parts: Vec<Part>,
    /// About this link's centre of mass, in MJCF order xx yy zz xy xz yz.
    pub inertia: [f64; 6],
}

impl Body {
    pub fn mass(&self) -> f64 {
        self.parts.iter().map(|p| p.mass_kg).sum()
    }

    pub fn center(&self) -> Point {
        let m = self.mass();
        std::array::from_fn(|i| {
            self.parts
                .iter()
                .map(|p| p.mass_kg * p.center[i])
                .sum::<f64>()
                / m
        })
    }

    /// Positive mass, positive principal moments and the triangle inequalities.
    /// The matrix tr(I)/2 1 - I is the second moment about the mass centre.
    pub fn physical(&self) -> bool {
        let [a, b, c, d, e, f] = self.inertia;
        let h = (a + b + c) / 2.;
        let (x, y, z) = (h - a, h - b, h - c);
        self.mass().is_finite()
            && self.mass() > 0.
            && self
                .parts
                .iter()
                .all(|p| p.mass_kg > 0. && p.center.iter().all(|v| v.is_finite()))
            && self.inertia.iter().all(|v| v.is_finite())
            && a > 0.
            && a * b > d * d
            && a * b * c + 2. * d * e * f > a * f * f + b * e * e + c * d * d
            && x >= 0.
            && y >= 0.
            && z >= 0.
            && x * y >= d * d
            && x * z >= e * e
            && y * z >= f * f
            && x * y * z >= x * f * f + y * e * e + z * d * d + 2. * d * e * f
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Contact {
    Wheel,
    Foot,
    Belt,
    NotCovered,
}

impl Contact {
    pub const fn label(self) -> &'static str {
        match self {
            Self::Wheel => "wheel",
            Self::Foot => "foot",
            Self::Belt => "belt",
            Self::NotCovered => "not covered",
        }
    }
}

/// Authored component choices travel with the model. They are not
/// actuator gains or measurements inferred from a simulation.
#[derive(Clone, Debug, PartialEq)]
pub struct Components {
    pub control_period_s: f64,
    pub control_delay_s: f64,
    pub motor_card: String,
    pub gear: String,
    pub battery: String,
    pub sensors: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Robot {
    pub bodies: Vec<Body>,
    pub components: Components,
    pub payload: Point,
    pub contacts: BTreeMap<String, Contact>,
    /// For each emitted element, the design fields determining its attributes.
    pub fields: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Geometry {
    pub mass_kg: f64,
    /// The authored chassis tensor about its COM in xx yy zz xy xz yz order.
    /// Imported robots need not have a unique chassis.
    pub chassis_inertia: Option<[f64; 6]>,
    pub com: Point,
    /// World-space lower and upper bounds for each solid, for orthographic views.
    pub bounds: Vec<(String, Point, Point)>,
    pub footprint: Vec<[f64; 2]>,
}

pub fn add(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] + b[i])
}
pub fn sub(a: Point, b: Point) -> Point {
    std::array::from_fn(|i| a[i] - b[i])
}

impl Shape {
    pub fn extent(&self) -> Point {
        match *self {
            Self::Box { half, .. } => half,
            Self::Wheel { radius, width } => [radius, width / 2., radius],
            Self::Capsule { half_axis, radius } => half_axis.map(|v| v.abs() + radius),
            Self::Ball { radius } => [radius; 3],
        }
    }

    pub fn rounded(&self) -> bool {
        if !self.extent().iter().all(|x| x.is_finite() && *x > 0.) {
            return false;
        }
        match *self {
            Self::Box { half, edge } => edge > 0. && half.iter().all(|&h| h > edge),
            Self::Wheel { radius, width } => radius > 0. && width > 0.,
            Self::Capsule { half_axis, radius } => radius > 0. && half_axis != [0.; 3],
            Self::Ball { radius } => radius > 0.,
        }
    }
}

fn vector([x, y, z]: Point) -> String {
    format!("{x} {y} {z}")
}

impl Part {
    fn emit(&self, name: &str, out: &mut String) {
        let geom = |suffix: &str, body: String, out: &mut String| {
            // Inertia is explicit on the link. The overlapping collision
            // primitives of a rounded box carry no additional mass.
            let _ = write!(
                out,
                r#"<geom name="{name}{suffix}" {body} friction="0.1 0 0"/>"#
            );
        };
        let center = vector(self.center);
        let segment = |kind: &str, offset: Point, arm: Point, r: f64| {
            format!(
                r#"type="{kind}" fromto="{} {}" size="{r}""#,
                vector(sub(offset, arm)),
                vector(add(offset, arm))
            )
        };
        match self.shape {
            Shape::Wheel { radius, width } => geom(
                "",
                segment("cylinder", self.center, [0., width / 2., 0.], radius),
                out,
            ),
            Shape::Ball { radius } => geom(
                "",
                format!(r#"type="sphere" pos="{center}" size="{radius}""#),
                out,
            ),
            Shape::Capsule { half_axis, radius } => {
                geom("", segment("capsule", self.center, half_axis, radius), out)
            }
            Shape::Box { half, edge } => {
                // Union of the three face slabs and the twelve rounded edges,
                // including the spherical caps at all eight corners.
                let core = half.map(|h| h - edge);
                for i in 0..3 {
                    let mut slab = core;
                    slab[i] = half[i];
                    geom(
                        &format!("_face{i}"),
                        format!(r#"type="box" pos="{center}" size="{}""#, vector(slab)),
                        out,
                    );
                    let mut arm = [0.; 3];
                    arm[i] = core[i];
                    for (corner, (a, b)) in [(-1., -1.), (-1., 1.), (1., -1.), (1., 1.)]
                        .into_iter()
                        .enumerate()
                    {
                        let mut offset = self.center;
                        let (j, k) = ((i + 1) % 3, (i + 2) % 3);
                        offset[j] += a * core[j];
                        offset[k] += b * core[k];
                        geom(
                            &format!("_edge{i}_{corner}"),
                            segment("capsule", offset, arm, edge),
                            out,
                        );
                    }
                }
            }
        }
    }
}

impl Robot {
    pub fn geometry(&self) -> Geometry {
        let mut g = Geometry {
            chassis_inertia: self.bodies.first().map(|b| b.inertia),
            ..Geometry::default()
        };
        let mut origins = Vec::new();
        let mut lowest = f64::INFINITY;
        let mut bottom = Vec::new();
        for b in &self.bodies {
            let origin = add(b.parent.map_or([0.; 3], |p| origins[p]), b.position);
            origins.push(origin);
            for p in &b.parts {
                let pos = add(origin, p.center);
                g.mass_kg += p.mass_kg;
                g.com = add(g.com, pos.map(|x| x * p.mass_kg));
                let min = sub(pos, p.shape.extent());
                g.bounds
                    .push((b.name.clone(), min, add(pos, p.shape.extent())));
                lowest = lowest.min(min[2]);
                bottom.push((min[2], [pos[0], pos[1]]));
            }
        }
        g.footprint = bottom
            .into_iter()
            .filter_map(|(h, pt)| (h <= lowest + 0.005).then_some(pt))
            .collect();
        g.com = g.com.map(|x| x / g.mass_kg);
        g
    }

    /// Produce the exact same source for a direct load and an MJCF export.
    pub fn mjcf(&self) -> Result<String, String> {
        let mut names = BTreeSet::new();
        if self.bodies.is_empty()
            || self.bodies.len() > 128
            || !self.payload.iter().all(|x| x.is_finite())
        {
            return Err("expected a bounded robot and a finite mount".into());
        }
        for (i, b) in self.bodies.iter().enumerate() {
            if b.name.is_empty()
                || !b
                    .name
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || c == b'_')
                || !names.insert(&b.name)
                || !b.position.iter().all(|x| x.is_finite())
                || !b.physical()
                || !b.parts.iter().all(|p| p.shape.rounded())
                || !(matches!((i, b.parent), (0, None)) || b.parent.is_some_and(|p| p < i))
            {
                return Err(format!(
                    "{}: invalid topology, inertia or contact edge",
                    b.name
                ));
            }
        }
        let mut out = format!(
            r#"<mujoco model="frob"><compiler angle="radian"/><option timestep="{STEP_S}"/><worldbody>"#
        );
        let mut actuators = String::new();
        self.emit_link(0, &mut out, &mut actuators);
        out.push_str("</worldbody>");
        if !actuators.is_empty() {
            out.push_str("<actuator>");
            out.push_str(&actuators);
            out.push_str("</actuator>");
        }
        out.push_str("</mujoco>");
        Ok(out)
    }

    fn emit_link(&self, idx: usize, out: &mut String, actuators: &mut String) {
        let b = &self.bodies[idx];
        let name = &b.name;
        let _ = write!(out, r#"<body name="{name}" pos="{}">"#, vector(b.position));
        match &b.joint {
            Joint::Free => out.push_str("<freejoint/>"),
            Joint::Rigid => {}
            Joint::Hinge {
                axis,
                damping,
                drive,
            } => {
                let rotor = drive.as_ref().map_or(0., Drive::rotor);
                let _ = write!(
                    out,
                    r#"<joint name="{name}" type="hinge" axis="{}" damping="{damping}" armature="{rotor}"/>"#,
                    vector(*axis)
                );
                match drive {
                    None => {}
                    Some(Drive::Velocity { max_torque }) => {
                        let kv = max_torque / WHEEL_SERVO_FULL_TORQUE_RAD_S;
                        let _ = write!(
                            actuators,
                            r#"<velocity name="{name}" joint="{name}" kv="{kv}" forcelimited="true" forcerange="-{max_torque} {max_torque}"/>"#
                        );
                    }
                    Some(Drive::Position) => {
                        let _ = write!(
                            actuators,
                            r#"<position name="{name}" joint="{name}" kp="{LEG_SERVO_KP}" kv="{LEG_SERVO_KV}"/>"#
                        );
                    }
                }
            }
        }
        let [a, b1, c, d, e, f] = b.inertia;
        let _ = write!(
            out,
            r#"<inertial pos="{}" mass="{}" fullinertia="{a} {b1} {c} {d} {e} {f}"/>"#,
            vector(b.center()),
            b.mass()
        );
        for (i, p) in b.parts.iter().enumerate() {
            p.emit(&format!("{name}_{i}"), out);
        }
        if idx == 0 {
            let _ = write!(
                out,
                r#"<site name="payload" pos="{}"/>"#,
                vector(self.payload)
            );
        }
        for (i, child) in self.bodies.iter().enumerate() {
            if child.parent == Some(idx) {
                self.emit_link(i, out, actuators);
            }
        }
        out.push_str("</body>");
    }
}
