//! C-01.S3. Exact membership on rational points, and a separate f64 lane
//! for the two classes whose axial displacement depends on the angle itself.
use super::c01::{Class, I, ID, O, Pose, Q, X, Y, Z, ZERO, cross, dot, plus, q, scale};
use frob_lie::{LieGroup, Se3, Se3Ops, Vec3, twist};

fn image(class: Class, [a, b, c, x, y, z]: [Q; 6]) -> Pose {
    use Class::*;
    let rotation = Pose::turn(2, a);
    let sphere = rotation.compose(Pose::turn(1, b)).compose(Pose::turn(0, c));
    match class {
        Identity => ID,
        Line => Pose { p: [O, O, z], ..ID },
        Plane => Pose { p: [x, y, O], ..ID },
        Space => Pose { p: [x, y, z], ..ID },
        Rotation => rotation,
        Cylinder => Pose {
            p: [O, O, z],
            ..rotation
        },
        Planar => Pose {
            p: [x, y, O],
            ..rotation
        },
        Sphere => sphere,
        Schonflies => Pose {
            p: [x, y, z],
            ..rotation
        },
        Rigid => Pose {
            p: [x, y, z],
            ..sphere
        },
        Helix | TranslatingScrew => unreachable!("pitch uses the unwrapped f64 angle"),
    }
}

fn member(class: Class, g: Pose) -> bool {
    use Class::*;
    let [u, v, w] = g.cols;
    if dot(u, u) != I || dot(v, v) != I || dot(u, v) != O || cross(u, v) != w {
        return false;
    }
    let [x, y, z] = g.p;
    let translation = g.cols == ID.cols;
    // Recover the SO(2) block and the allowed translation coordinates.
    let circle = w == Z && v == [-u[1], u[0], O];
    match class {
        Identity => g == ID,
        Line => translation && x == O && y == O,
        Plane => translation && z == O,
        Space => translation,
        Rotation => circle && g.p == ZERO,
        Cylinder => circle && x == O && y == O,
        Planar => circle && z == O,
        Sphere => g.p == ZERO,
        Schonflies => circle,
        Rigid => true,
        Helix | TranslatingScrew => unreachable!("pitch uses the unwrapped f64 angle"),
    }
}

pub fn exact_pair(class: Class, a: [Q; 6], b: [Q; 6], drift: bool) -> bool {
    let left = image(class, a);
    let right = image(class, b);
    let mut product = left.compose(right);
    if drift {
        product.p[2] = product.p[2] + I;
    }
    // A translated spherical joint fixes its centre, not the origin.
    if class == Class::Sphere {
        let centre = plus(X, scale(q(3, 2), Y));
        let shifted = |g: Pose| Pose {
            p: plus(centre, scale(-I, g.rotate(centre))),
            ..g
        };
        let h = shifted(left).compose(shifted(right));
        if plus(h.p, h.rotate(centre)) != centre {
            return false;
        }
    }
    member(class, left) && member(class, right) && member(class, product)
}

const PITCH: f64 = 2. / 3.;
fn helix(angle: f64) -> Se3 {
    <Se3 as LieGroup>::exp(twist(
        Vec3::new(0., 0., angle),
        Vec3::new(0., 0., PITCH * angle),
    ))
    .expect("bounded screw increment")
}

fn near(a: f64, b: f64) {
    let error = (a - b).abs() / (f64::EPSILON * b.abs().max(1.));
    assert!(error <= 64., "f64 screw: {a} vs {b} ({error} scaled ulp)");
}

pub fn pitch_pair(a: f64, b: f64, sliding: bool) {
    let slide = |theta: f64| {
        if sliding {
            Vec3::new(theta / 2., -theta, 0.)
        } else {
            Vec3::new(0., 0., 0.)
        }
    };
    let h = |t| {
        let g = helix(t);
        Se3::from_parts_lie(g.rotation(), g.translation() + slide(t)).unwrap()
    };
    let g = h(a).compose(h(b)).unwrap();
    let full = helix(a + b);
    let t = g.translation();
    let (s, c) = a.sin_cos();
    let p = slide(a);
    let v = slide(b);
    near(t.x, p.x + c * v.x - s * v.y);
    near(t.y, p.y + s * v.x + c * v.y);
    near(t.z, PITCH * (a + b));
    near(t.z, full.translation().z);
    for (x, y) in g
        .rotation()
        .matrix()
        .m
        .into_iter()
        .zip(full.rotation().matrix().m)
    {
        near(x, y);
    }
    let e = g.transform_vector_lie(Vec3::new(1., 0., 0.)).unwrap();
    near(e.x, (a + b).cos());
    near(e.y, (a + b).sin());
    near(e.z, 0.);
}
