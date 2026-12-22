//! Centred volume moments in kg and kg m^2. Round solids carry one
//! common factor of pi. No decimal approximation enters a shell subtraction.
use super::exact::*;
use frob_core::exact::Budget;
use std::array::from_fn;

pub enum Shape {
    Box(Vec3),
    Cylinder(Q, Q),
    Sphere(Q),
    Capsule(Q, Q),
}
pub enum Fill {
    Solid { intended: bool },
    Shell(Q),
}

#[derive(Debug, PartialEq)]
pub struct Moments {
    pub times_pi: bool,
    pub mass: Q,
    pub second: Vec3,
}

impl Moments {
    fn subtract(&self, inner: &Self) -> Self {
        assert_eq!(self.times_pi, inner.times_pi);
        let mass = if frob_core::planted!(frob_algebra::planted::CATALOG, "f32-shell") {
            let outer = approx(&self.mass) as f32;
            let inside = approx(&inner.mass) as f32;
            Q::from_f32(outer - inside, &mut Budget::default()).unwrap()
        } else {
            sub(&self.mass, &inner.mass)
        };
        Self {
            times_pi: self.times_pi,
            mass,
            second: from_fn(|i| sub(&self.second[i], &inner.second[i])),
        }
    }
}
impl Shape {
    fn offset(&self, wall: &Q) -> Result<Self, &'static str> {
        let diameter_loss = mul(wall, &2.into());
        let inner = match self {
            Self::Box(d) => Self::Box(d.each_ref().map(|x| sub(x, &diameter_loss))),
            Self::Sphere(a) => Self::Sphere(sub(a, wall)),
            Self::Cylinder(a, h) => Self::Cylinder(sub(a, wall), sub(h, &diameter_loss)),
            Self::Capsule(a, h) => Self::Capsule(sub(a, wall), h.clone()),
        };
        let valid = match &inner {
            Self::Box(d) => d.iter().all(|x| x.sign().is_gt()),
            Self::Sphere(a) => a.sign().is_gt(),
            Self::Cylinder(a, h) => a.sign().is_gt() && h.sign().is_gt(),
            Self::Capsule(a, h) => a.sign().is_gt() && !h.sign().is_lt(),
        };
        if wall.sign().is_gt() && valid {
            Ok(inner)
        } else {
            Err("FROB-REF-105")
        }
    }
    fn solid(&self, rho: &Q) -> Moments {
        let (mass, second) = match self {
            Self::Box(d) => {
                let m = d.iter().fold(rho.clone(), |a, b| mul(&a, b));
                let v = d.each_ref().map(|x| div(&mul(&m, &sq(x)), &12.into()));
                (m, v)
            }
            Self::Sphere(a) => {
                let m = mul(&mul(&mul(&sq(a), a), rho), &r(4, 3));
                let v = div(&mul(&m, &sq(a)), &5.into());
                (m, from_fn(|_| v.clone()))
            }
            Self::Cylinder(a, h) => {
                let m = mul(&mul(&sq(a), h), rho);
                let x = div(&mul(&m, &sq(a)), &4.into());
                let z = div(&mul(&m, &sq(h)), &12.into());
                (m, [x.clone(), x, z])
            }
            Self::Capsule(a, h) => {
                let tube = Self::Cylinder(a.clone(), h.clone()).solid(rho);
                let caps = Self::Sphere(a.clone()).solid(rho);
                let x = add(&tube.second[0], &caps.second[0]);
                let offset = add(&div(&sq(h), &4.into()), &mul(&r(3, 8), &mul(a, h)));
                let z = add(
                    &add(&tube.second[2], &caps.second[2]),
                    &mul(&caps.mass, &offset),
                );
                (add(&tube.mass, &caps.mass), [x.clone(), x, z])
            }
        };
        Moments {
            times_pi: !matches!(self, Self::Box(_)),
            mass,
            second,
        }
    }
}
pub trait Shell {
    fn shell(shape: &Shape, density: &Q, wall: &Q) -> Result<Moments, &'static str>;
    fn enclosure(
        size: Vec3,
        density: &Q,
        fill: Option<Fill>,
        mass_max: &Q,
    ) -> Result<Moments, &'static str>;
}
pub struct ShellReference;
impl Shell for ShellReference {
    fn shell(shape: &Shape, density: &Q, wall: &Q) -> Result<Moments, &'static str> {
        let inner = shape.offset(wall)?;
        Ok(shape.solid(density).subtract(&inner.solid(density)))
    }
    fn enclosure(
        size: Vec3,
        density: &Q,
        fill: Option<Fill>,
        mass_max: &Q,
    ) -> Result<Moments, &'static str> {
        let shape = Shape::Box(size);
        let fill = if frob_core::planted!(frob_algebra::planted::CATALOG, "cx-022") {
            Some(Fill::Solid { intended: true })
        } else {
            fill
        };
        match fill.ok_or("FROB-REF-105")? {
            Fill::Shell(t) => Self::shell(&shape, density, &t),
            Fill::Solid { intended } => {
                let solid = shape.solid(density);
                if !frob_core::planted!(frob_algebra::planted::CATALOG, "ka-046")
                    && !intended
                    && sub(&mul(&4.into(), &solid.mass), mass_max).sign().is_gt()
                {
                    Err("FROB-REF-168")
                } else {
                    Ok(solid)
                }
            }
        }
    }
}

// Independent sliced-volume oracle. Integrate circular disks above
// z=0 and reflect. Use u = distance from the end of the central tube.
// A disk with radius squared f contributes area pi*f and radial second
// moment pi*f^2/4 per transverse coordinate.
pub fn axial_solid(radius: &Q, length: &Q, caps: bool) -> [Q; 4] {
    let half = div(length, &2.into());
    let r2 = sq(radius);
    let primitive = |bound: &Q, power: u32| {
        let val = (0..=power).fold(Q::from(1), |a, _| mul(&a, bound));
        div(&val, &Q::from(i64::from(power) + 1))
    };
    let integrate = |h: &Q, origin: &Q, curve: bool| {
        let f = |n| {
            let y = mul(&r2, &primitive(h, n));
            if curve {
                sub(&y, &primitive(h, n + 2))
            } else {
                y
            }
        };
        let xx = div(
            &if curve {
                sub(&mul(&r2, &f(0)), &f(2))
            } else {
                mul(&r2, &f(0))
            },
            &4.into(),
        );
        let zz = add(
            &add(
                &mul(&sq(origin), &f(0)),
                &mul(&mul(&2.into(), origin), &f(1)),
            ),
            &f(2),
        );
        [f(0), xx.clone(), xx, zz]
    };
    let cylinder = integrate(&half, &0.into(), false);
    let ends = if caps {
        integrate(radius, &half, true)
    } else {
        from_fn(|_| Q::from(0))
    };
    from_fn(|i| mul(&2.into(), &add(&cylinder[i], &ends[i])))
}

// Disjoint slabs avoid obtaining the expected answer by subtracting the
// same two solids again. Earlier axes have already lost their two faces.
pub fn box_slabs(edges: &Vec3, wall: &Q, rho: &Q) -> Moments {
    let mut mass = Q::from(0);
    let mut second = zero();
    let mut sides = edges.clone();
    for axis in 0..3 {
        let center = div(&sub(&sides[axis], wall), &2.into());
        let mut width = sides.clone();
        width[axis] = wall.clone();
        let pair = width.iter().fold(mul(&2.into(), rho), |a, b| mul(&a, b));
        mass = add(&mass, &pair);
        for (i, x) in width.iter().enumerate() {
            let mut var = div(&sq(x), &12.into());
            if i == axis {
                var = add(&var, &sq(&center))
            }
            second[i] = add(&second[i], &mul(&pair, &var));
        }
        sides[axis] = sub(&sides[axis], &mul(&2.into(), wall));
    }
    Moments {
        times_pi: false,
        mass,
        second,
    }
}
