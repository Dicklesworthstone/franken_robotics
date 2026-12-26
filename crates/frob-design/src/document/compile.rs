//! Compile checked SI parameters into the shared model. Geometry, inertia,
//! views and simulation all consume these same links.
use super::{Atom, DesignError, Family, Result, Values};
use frob_core::model::{Body, Components, Contact, Drive, Joint, Part, Point, Robot, Shape, sub};

const ORIGIN: Point = [0.; 3];
const X: Point = [1., 0., 0.];
const Y: Point = [0., 1., 0.];
const Z: Point = [0., 0., 1.];
const UPPER: [(usize, usize); 6] = [(0, 0), (1, 1), (2, 2), (0, 1), (0, 2), (1, 2)];

// Uniform box, solid right circular cylinder, sphere, or cylinder with
// hemispherical caps. The hemisphere centres of mass are 3r/8 from the seam.
fn moments(part: &Part) -> [f64; 6] {
    let m = part.mass_kg;
    let (axis, parallel, normal) = match part.shape {
        Shape::Box {
            half: [x, y, z], ..
        } => {
            return [
                m * (y * y + z * z) / 3.,
                m * (x * x + z * z) / 3.,
                m * (x * x + y * y) / 3.,
                0.,
                0.,
                0.,
            ];
        }
        Shape::Ball { radius: r } => (Z, 0.4 * m * r * r, 0.4 * m * r * r),
        Shape::Wheel {
            radius: r,
            width: w,
        } => (Y, m * r * r / 2., m * (3. * r * r + w * w) / 12.),
        Shape::Capsule {
            half_axis,
            radius: r,
        } => {
            let h = half_axis.iter().map(|x| x * x).sum::<f64>().sqrt();
            let mc = m * (2. * h) / (2. * h + 4. * r / 3.);
            let ms = m - mc;
            (
                half_axis.map(|x| x / h),
                mc * r * r / 2. + 0.4 * ms * r * r,
                mc * (3. * r * r + 4. * h * h) / 12. + ms * (0.4 * r * r + h * h + 0.75 * h * r),
            )
        }
    };
    UPPER.map(|(i, j)| (if i == j { normal } else { 0. }) + (parallel - normal) * axis[i] * axis[j])
}

fn inertia(b: &Body) -> [f64; 6] {
    let mut total = [0.; 6];
    let com = b.center();
    for part in &b.parts {
        let r = sub(part.center, com);
        let rr = r.iter().map(|x| x * x).sum::<f64>();
        let own = moments(part);
        for (k, (i, j)) in UPPER.into_iter().enumerate() {
            total[k] += own[k] + part.mass_kg * ((if i == j { rr } else { 0. }) - r[i] * r[j]);
        }
    }
    if frob_core::planted!(crate::planted::CATALOG, "nc-2876") {
        total.swap(0, 1);
    }
    total
}

fn solid(shape: Shape, center: Point, mass_kg: f64) -> Part {
    Part {
        shape,
        center,
        mass_kg,
    }
}

fn block(half: Point, center: Point, mass: f64) -> Part {
    let edge = if frob_core::planted!(crate::planted::CATALOG, "nc-2877") {
        0.
    } else {
        half.iter().copied().fold(0.008, f64::min) * 0.5
    };
    solid(Shape::Box { half, edge }, center, mass)
}

fn rod(delta: Point, radius: f64, mass: f64) -> Part {
    let half_axis = delta.map(|x| x / 2.);
    solid(Shape::Capsule { half_axis, radius }, half_axis, mass)
}

fn conflict(left: &str, right: &str, why: &str) -> DesignError {
    DesignError::range(left, format!("{left} conflicts with {right}"), why)
}

struct Builder<'a> {
    params: &'a Values,
    rated: bool,
    model: Robot,
}

impl Builder<'_> {
    fn n(&self, name: &str) -> f64 {
        self.params[name].scalar()
    }
    fn count(&self, name: &str) -> usize {
        match self.params[name] {
            Atom::Count(n) => usize::from(n),
            _ => unreachable!("non-count descriptor"),
        }
    }
    fn body(
        &mut self,
        name: &str,
        parent: Option<usize>,
        position: Point,
        joint: Joint,
        parts: Vec<Part>,
        sources: &[&str],
    ) -> Result<usize> {
        let mut b = Body {
            name: name.into(),
            parent,
            position,
            joint,
            parts,
            inertia: [0.; 6],
        };
        b.inertia = inertia(&b);
        if !b.physical() {
            return Err(DesignError::range(
                name,
                "mass tensor",
                "positive inertia satisfying the triangle inequalities",
            ));
        }
        if !b.parts.iter().all(|p| p.shape.rounded()) {
            return Err(DesignError::range(
                name,
                "sharp edge",
                "positive contact edge radius",
            ));
        }
        let mut bind = |key: &str| {
            self.model.fields.insert(
                format!("{name}/{key}"),
                sources.iter().map(|s| s.to_string()).collect(),
            );
        };
        for key in ["position", "mass", "center", "inertia", "joint"] {
            bind(key);
        }
        for i in 0..b.parts.len() {
            bind(&format!("geom/{i}"));
        }
        if let Joint::Hinge {
            drive: Some(drive), ..
        } = &b.joint
        {
            // Leg count determines how many fixed-gain servos exist.
            // Link lengths and masses do not tune their gains.
            let field = match drive {
                Drive::Position => "legs",
                Drive::Velocity { .. } => "axle_torque",
            };
            self.model
                .fields
                .insert(format!("{name}/actuator"), vec![field.to_owned()]);
        }
        let index = self.model.bodies.len();
        self.model.bodies.push(b);
        Ok(index)
    }

    fn base(&mut self, z: f64, center: f64, half: Point, origins: &[&str]) -> Result<()> {
        let (px, py) = (self.n("payload_x"), self.n("payload_y"));
        if px.abs() > half[0] || py.abs() > half[1] {
            return Err(conflict(
                "payload_x",
                "payload_y",
                "a mount on the chassis top face",
            ));
        }
        let mut fields = origins.to_vec();
        fields.extend(["body_mass", "payload_x", "payload_y"]);
        let mut parts = vec![block(half, [0., 0., center], self.n("body_mass"))];
        let top = center + half[2];
        self.model.payload = [px, py, top];
        self.model.fields.insert(
            "chassis/site/payload".into(),
            fields.iter().map(|s| s.to_string()).collect(),
        );
        if self.rated && self.n("rated_payload") > 0. {
            parts.push(block(
                [0.09, 0.07, 0.04],
                [px, py, top + 0.04],
                self.n("rated_payload"),
            ));
            fields.push("rated_payload");
        }
        self.body("chassis", None, [0., 0., z], Joint::Free, parts, &fields)?;
        Ok(())
    }

    fn wheels(&mut self, cart: bool) -> Result<()> {
        let (r, w, t) = (
            self.n("wheel_radius"),
            self.n("wheel_width"),
            self.n("track"),
        );
        let (n, l) = if cart {
            (self.count("wheel_count"), self.n("wheelbase"))
        } else {
            (2, 0.)
        };
        if t <= w + 0.04 {
            return Err(conflict(
                "track",
                "wheel_width",
                "track must clear both wheels and chassis",
            ));
        }
        let half_y = (t - w) / 2. - 0.005;
        let mut wheels = Vec::new();
        if cart {
            wheels.extend([
                ("front_left", l / 2., t / 2.),
                ("front_right", l / 2., -t / 2.),
            ]);
            if n >= 5 {
                wheels.push(("middle_left", 0., if n == 5 { 0. } else { t / 2. }));
            }
            if n == 6 {
                wheels.push(("middle_right", 0., -t / 2.));
            }
            wheels.push(("rear_left", -l / 2., if n == 3 { 0. } else { t / 2. }));
            if n >= 4 {
                wheels.push(("rear_right", -l / 2., -t / 2.));
            }
        } else {
            wheels.extend([("left", 0., t / 2.), ("right", 0., -t / 2.)]);
        }
        if cart {
            let mut fields = vec![
                "wheel_radius",
                "wheelbase",
                "wheel_width",
                "track",
                "wheel_count",
            ];
            // Side wheels clear the chassis at rest, but a caster sweeps
            // under the deck as it turns. Leave five mm over the entire
            // wheel at every swivel angle, also for a central third wheel.
            let mut offset: f64 = 0.05;
            let mut casters = false;
            for &(name, _, y) in &wheels {
                fields.push(name);
                if self.params[name].text() == "caster" {
                    casters = true;
                    offset = offset.max(2. * self.n("caster_radius") + 0.045 - r);
                } else if y == 0. {
                    offset = offset.max(r + 0.045);
                }
            }
            if casters {
                fields.push("caster_radius");
            }
            self.base(r, offset, [l / 2. + 0.04, half_y, 0.04], &fields)?;
        } else {
            let h = self.n("com_height");
            if h <= r {
                return Err(conflict(
                    "com_height",
                    "wheel_radius",
                    "body centre above the axle",
                ));
            }
            self.base(
                r,
                h - r,
                [0.04, half_y, (h - r) * 0.85],
                &["com_height", "track", "wheel_width", "wheel_radius"],
            )?;
        }
        let mut used: Vec<(f64, f64, f64, f64)> = Vec::new();
        for (name, x, y) in wheels {
            let role = if cart {
                self.params[name].text()
            } else {
                "driven".into()
            };
            let driven = role == "driven";
            let caster = role == "caster";
            let radius = if caster { self.n("caster_radius") } else { r };
            let trail = if caster { self.n("caster_trail") } else { 0. };
            let mut fields = vec!["wheel_radius", "wheel_width", "wheel_mass", "track"];
            if cart {
                fields.extend(["wheel_count", "wheelbase", name]);
            }
            if driven {
                fields.push("axle_torque");
            }
            if caster {
                fields.extend(["caster_radius", "caster_trail", "swivel_friction"]);
            }
            let sweep = (trail + radius).hypot(w / 2.);
            let (long, wide) = if caster {
                (sweep, sweep)
            } else {
                (radius, w / 2.)
            };
            if used
                .iter()
                .any(|&(a, b, c, d)| (a - x).abs() <= c + long && (b - y).abs() <= d + wide)
            {
                return Err(conflict(
                    "wheelbase",
                    if caster {
                        "caster_radius"
                    } else {
                        "wheel_radius"
                    },
                    "non-overlapping axles and treads",
                ));
            }
            used.push((x, y, long, wide));
            let (parent, pos) = if caster {
                let swivel = self.body(
                    &format!("{name}_swivel"),
                    Some(0),
                    [x, y, radius - r],
                    Joint::Hinge {
                        axis: Z,
                        damping: self.n("swivel_friction"),
                        drive: None,
                    },
                    vec![rod([-trail, 0., 0.], 0.003, 0.05 * self.n("wheel_mass"))],
                    &fields,
                )?;
                (swivel, [-trail, 0., 0.])
            } else {
                (0, [x, y, 0.])
            };
            let drive = driven.then(|| Drive::Velocity {
                max_torque: self.n("axle_torque"),
            });
            self.body(
                name,
                Some(parent),
                pos,
                Joint::Hinge {
                    axis: Y,
                    damping: 0.002,
                    drive,
                },
                vec![solid(
                    Shape::Wheel { radius, width: w },
                    ORIGIN,
                    self.n("wheel_mass"),
                )],
                &fields,
            )?;
            if driven {
                self.model.contacts.insert(name.into(), Contact::Wheel);
            }
        }
        Ok(())
    }

    fn legs(&mut self) -> Result<()> {
        let n = self.count("legs");
        let (a, b, h, r) = (
            self.n("thigh"),
            self.n("shank"),
            self.n("standing_height"),
            self.n("foot_radius"),
        );
        let (dx, dy) = (self.n("hip_spacing"), self.n("hip_width"));
        let z = h - r;
        if z <= 0. || z > a + b || z <= (a * a - b * b).abs().sqrt() {
            return Err(conflict(
                "standing_height",
                "thigh",
                "a reachable downward thigh and shank above the foot_radius",
            ));
        }
        let upper = (z * z + a * a - b * b) / (2. * z);
        let knee = (a * a - upper * upper).max(0.).sqrt();
        if dx <= knee + 2. * r || dy <= 2. * r {
            return Err(conflict(
                "hip_spacing",
                "foot_radius",
                "separate swept volumes for adjacent legs",
            ));
        }
        let half_x = dx * ((n / 2 - 1) as f64) / 2.;
        self.base(
            h,
            0.,
            [half_x + 0.035, dy / 2. - 0.02, 0.04],
            &["legs", "hip_spacing", "hip_width", "standing_height"],
        )?;
        let hinge = |axis| Joint::Hinge {
            axis,
            damping: 0.25,
            drive: Some(Drive::Position),
        };
        let geometry = ["shank", "thigh", "standing_height", "foot_radius"];
        for pair in 0..n / 2 {
            for (side, y) in [("left", 1.), ("right", -1.)] {
                let name = format!("leg{pair}_{side}");
                let base = [half_x - dx * pair as f64, y * dy / 2., 0.];
                let hip = self.body(
                    &format!("{name}_abduction"),
                    Some(0),
                    base,
                    hinge(X),
                    vec![solid(
                        Shape::Ball { radius: 0.015 },
                        ORIGIN,
                        self.n("hip_mass"),
                    )],
                    &["legs", "hip_spacing", "hip_width", "hip_mass"],
                )?;
                let d = [knee, 0., -upper];
                let down = [-knee, 0., upper - z];
                let mut femur = geometry.to_vec();
                femur.push("thigh_mass");
                let thigh = self.body(
                    &format!("{name}_hip"),
                    Some(hip),
                    [0., 0.03 * y, 0.],
                    hinge(Y),
                    vec![rod(d, 0.014, self.n("thigh_mass"))],
                    &femur,
                )?;
                let mut tibia = geometry.to_vec();
                tibia.extend(["shank_mass", "foot_mass"]);
                let link = format!("{name}_knee");
                self.body(
                    &link,
                    Some(thigh),
                    d,
                    hinge(Y),
                    vec![
                        rod(down, r.min(0.012) * 0.8, self.n("shank_mass")),
                        solid(Shape::Ball { radius: r }, down, self.n("foot_mass")),
                    ],
                    &tibia,
                )?;
                self.model.contacts.insert(link, Contact::Foot);
            }
        }
        Ok(())
    }
}

pub(super) fn build(family: Family, params: &Values, rated: bool) -> Result<Robot> {
    let mut builder = Builder {
        params,
        rated,
        model: Robot {
            bodies: Vec::new(),
            components: Components {
                control_period_s: params["control_period"].scalar(),
                control_delay_s: params["control_delay"].scalar(),
                motor_card: params["motor_card"].text(),
                gear: params["gear"].text(),
                battery: params["battery"].text(),
                sensors: params["sensors"]
                    .text()
                    .split(',')
                    .map(str::to_owned)
                    .collect(),
            },
            payload: ORIGIN,
            contacts: Default::default(),
            fields: super::controls()
                .map(|p| (format!("components/{}", p.name), vec![p.name.to_owned()]))
                .collect(),
        },
    };
    match family {
        Family::Cart => builder.wheels(true)?,
        Family::Balancer => builder.wheels(false)?,
        Family::Legged => builder.legs()?,
    }
    Ok(builder.model)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_cylinder_and_capsule_match_hand_moments_and_triangle() {
        for (shape, mass, expected) in [
            (
                Shape::Box {
                    half: [1., 2., 3.],
                    edge: 0.1,
                },
                3.,
                [13., 10., 5.],
            ),
            (
                Shape::Wheel {
                    radius: 1.,
                    width: 2.,
                },
                12.,
                [7., 6., 7.],
            ),
            // r=h=1 gives six units in the straight section, four in both caps.
            (
                Shape::Capsule {
                    half_axis: X,
                    radius: 1.,
                },
                10.,
                [4.6, 12.1, 12.1],
            ),
        ] {
            let mut b = Body {
                name: "hand".into(),
                parent: None,
                position: ORIGIN,
                joint: Joint::Free,
                parts: vec![solid(shape, [2., -1., 4.], mass)],
                inertia: [0.; 6],
            };
            b.inertia = inertia(&b);
            assert!(b.physical());
            assert_eq!(b.mass(), mass);
            for (i, want) in expected.into_iter().enumerate() {
                assert!(
                    (b.inertia[i] - want).abs() < 1e-12,
                    "axis {i}: {:?} expected {want}",
                    b.inertia
                );
            }
            assert_eq!(b.inertia[3..], [0.; 3]);
            b.inertia[0] = b.inertia[1] + b.inertia[2] + 1.;
            assert!(!b.physical());
        }
    }
}
