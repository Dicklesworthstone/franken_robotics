//! Sliding friction in the world is isotropic: a pan launched across the floor or a counter stops at v²/(2μg) and
//! keeps its heading whatever the direction it slides in. Two friction rows bounded on a fixed basis stopped a 45°
//! slide at 0.70 of that and bent a 22.5° one toward the axes; each sliding contact's rows now lie along its slip.

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{Shape, World, box_inertia};

const G: f64 = 9.80665;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

/// A pan (a 0.32 × 0.26 × 0.06 m box of 2 kg) resting on the floor, or on a 0.9 m counter, at friction `mu` (the pan's
/// and the surface's), launched at `speed` in direction `angle` [deg] in substeps of `h`. Returns the distance it slid,
/// the direction of its displacement [deg], and the time it took to stop.
fn slide(h: f64, mu: f64, on_counter: bool, angle: f64, speed: f64) -> (f64, f64, f64) {
    let mut w = World::new(h, [0.0, 0.0, -G]);
    w.add_floor(0.0, mu);
    let z = if on_counter {
        w.add_static_box([1.5, 1.5, 0.45], [0.0, 0.0, 0.45], UP, mu).expect("counter");
        0.9
    } else {
        0.0
    };
    let half = [0.16, 0.13, 0.03];
    w.add_prop("pan", 2.0, [0.0; 3], box_inertia(2.0, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
        [0.0, 0.0, z + 0.031], UP, mu)
        .expect("pan");
    w.step(1.0).expect("settle");
    let (q0, _) = w.owner_state("pan").expect("state");
    let a = angle.to_radians();
    w.set_owner_velocity("pan", &[speed * a.cos(), speed * a.sin(), 0.0, 0.0, 0.0, 0.0]).expect("launch");
    let mut stop = f64::NAN;
    for k in 0..(3.0 / h).round() as usize {
        w.step(h).expect("step");
        let (_, v) = w.owner_state("pan").expect("state");
        if stop.is_nan() && v[0].hypot(v[1]) < 1e-3 {
            stop = (k + 1) as f64 * h;
        }
    }
    let (q1, _) = w.owner_state("pan").expect("state");
    let (dx, dy) = (q1[0] - q0[0], q1[1] - q0[1]);
    (dx.hypot(dy), dy.atan2(dx).to_degrees(), stop)
}

/// The known answer: launched at 1 m/s at 0°, 22.5° and 45° on the floor and on a counter, at μ 0.35 and in the
/// browser's 4 ms substeps and the suite's 2 ms, the pan stops within 10 % of v²/(2μg) and slides within 2° of its
/// launch direction.
#[test]
fn pan_slides_isotropically() {
    let mu = 0.35;
    let expect = 1.0 / (2.0 * mu * G);
    for h in [0.002, 0.004] {
        for on_counter in [false, true] {
            for angle in [0.0, 22.5, 45.0] {
                let (d, dir, stop) = slide(h, mu, on_counter, angle, 1.0);
                println!("pan slide h {:.0} ms on the {}: launched at {angle:4.1}°, slid {d:.4} m = {:.3} x v²/(2μg), \
                          heading {dir:6.2}° (off by {:.2}°), stopped after {stop:.3} s (v/(μg) = {:.3} s)",
                    h * 1e3, if on_counter { "counter" } else { "floor  " }, d / expect, (dir - angle).abs(), 1.0 / (mu * G));
                assert!((d / expect - 1.0).abs() < 0.10, "slid {:.3} x the known answer at {angle}°", d / expect);
                assert!((dir - angle).abs() < 2.0, "heading {dir:.2}° for a {angle}° launch");
            }
        }
    }
}

/// The same known answer on a wet floor (μ 0.14, the sink area) and the dry kitchen floor (μ 0.78), at 45°, where the
/// difference was largest.
#[test]
fn a_diagonal_slide_stops_at_the_known_answer_wet_and_dry() {
    for mu in [0.14, 0.78] {
        let expect = 1.0 / (2.0 * mu * G);
        let (d, dir, _) = slide(0.004, mu, false, 45.0, 1.0);
        println!("pan slide at 45° on μ {mu}: {:.3} x v²/(2μg), heading {dir:.2}°", d / expect);
        assert!((d / expect - 1.0).abs() < 0.10 && (dir - 45.0).abs() < 2.0);
    }
}

/// What stays anisotropic: the pan at rest on the floor, pushed by a steady horizontal load (gravity tilted so its
/// horizontal part is `k·g`) along an axis and at 45°. A contact at rest keeps its box of μ·f_n per world axis, so it
/// holds up to k = μ along an axis and up to √2·μ at 45°; once it slides, its friction is μ·f_n in every direction.
/// (The pan starts on the floor: dropped onto it under the sideways load, even by 1 mm, it lands sliding.)
#[test]
fn static_friction_breakaway_by_direction() {
    let mu = 0.35;
    let slides = |k: f64, angle: f64| {
        let a = angle.to_radians();
        let g_h = k * G;
        let mut w = World::new(0.004, [g_h * a.cos(), g_h * a.sin(), -G]);
        w.add_floor(0.0, mu);
        let half = [0.16, 0.13, 0.03];
        w.add_prop("pan", 2.0, [0.0; 3], box_inertia(2.0, half), Shape::Prim(ColliderShape::Box { half_extents: half }),
            [0.0, 0.0, 0.030], UP, mu)
            .expect("pan");
        w.step(1.0).expect("push");
        let (q, _) = w.owner_state("pan").expect("state");
        q[0].hypot(q[1]) > 0.01
    };
    let breakaway = |angle: f64| {
        let (mut lo, mut hi) = (0.5 * mu, 2.0 * mu);
        for _ in 0..12 {
            let mid = 0.5 * (lo + hi);
            if slides(mid, angle) { hi = mid } else { lo = mid }
        }
        0.5 * (lo + hi)
    };
    let (axis, diagonal) = (breakaway(0.0), breakaway(45.0));
    println!("pan at rest on μ {mu}: breaks away at a horizontal load of {:.3} μ·m·g along an axis, {:.3} μ·m·g at 45° \
              (static capacity stays the box on the world axes)", axis / mu, diagonal / mu);
    assert!((axis / mu - 1.0).abs() < 0.05, "breakaway along an axis at {:.3} μ", axis / mu);
    assert!((diagonal / mu - 2f64.sqrt()).abs() < 0.07, "breakaway at 45° at {:.3} μ", diagonal / mu);
}
