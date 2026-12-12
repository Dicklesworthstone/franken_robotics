//! Contacts with the kitchen patrol's accepted moving surfaces, measured at the solver's substeps.

use frob_kitchen_world::{Shape, World};
use fs_contact::multiccd::ColliderShape;

const H: f64 = 0.001;
const R: f64 = 0.01;
const M: f64 = 2.0;

fn probe(x: f64, y: f64) -> World {
    let mut world = World::new(H, [0.0; 3]);
    let i = 0.4 * M * R * R;
    world
        .add_prop(
            "probe",
            M,
            [0.0; 3],
            [i, 0.0, 0.0, i, 0.0, i],
            Shape::Prim(ColliderShape::Sphere { radius: R }),
            [x, y, 1.0],
            [1.0, 0.0, 0.0, 0.0],
            0.0,
        )
        .unwrap();
    world
}

fn measure(world: &mut World, dt: f64, hit: f64, speed: f64) {
    let steps = (dt / H).ceil() as usize;
    let h = dt / steps as f64;
    let start = world.time();
    let mut first = None;
    for n in 0..steps {
        world.step(h).unwrap();
        if world.contacts().iter().any(|p| p.force[0] > 1e-4) {
            first.get_or_insert(n as f64 * h);
        }
    }
    let onset = first.expect("the approaching surface must hit the probe");
    let b = world.take_bumper("probe").unwrap();
    assert_eq!(world.narrowphase_errors().0, 0);
    assert!((world.time() - start - dt).abs() < 1e-12);
    assert!((onset - hit).abs() <= h + 1e-9, "impact {onset} vs {hit}");
    // A free sphere, a prescribed surface, zero friction and zero restitution: J = m v_normal.
    assert!(
        (b.impulse_ns / (M * speed) - 1.0).abs() < 0.03,
        "{b:?} vs {}",
        M * speed
    );
    let (_, v) = world.owner_state("probe").unwrap();
    assert!((v[0].hypot(v[1]) / speed - 1.0).abs() < 0.03);
}

#[test]
fn a_rolling_rack_reaches_a_sleeping_probe_only_after_the_accepted_motion_resumes() {
    for hz in [30.0, 32.0] {
        let dt = 1.0 / hz;
        let hit = 0.61 * dt;
        let mut w = probe(0.03 + R + hit, 0.0);
        w.step(0.1).unwrap(); // Long enough to sleep.
        // The first motion stops short. A fixed box at the future destination would overlap the probe.
        let mut row = [
            0.0, 0.03, 0.2, 0.4, 0.0, 0.0, 0.0, -dt, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ];
        w.set_moving_boxes(&row, dt, 0.0).unwrap();
        w.step(3.0 * dt).unwrap();
        assert!(w.contacts().is_empty());
        assert_eq!(w.take_bumper("probe").unwrap().impulse_ns, 0.0);
        row[7] = 0.0;
        row[11] = dt;
        w.set_moving_boxes(&row, dt, 0.0).unwrap();
        measure(&mut w, dt, hit, 1.0);
        assert!(w.owner_state("probe").unwrap().1[0] > 0.97);
    }
}

#[test]
fn walk_in_and_combi_hinges_use_the_contact_points_speed_about_the_pivot() {
    for hz in [30.0, 32.0] {
        // Opening and closing put the probe on opposite sides of each leaf. The walk-in rises
        // on its cam while opening and descends on the return stroke.
        for (group, length, sign, lift) in [
            (1.0, 1.0, -1.0, 0.024 / std::f64::consts::PI),
            (1.0, 1.0, 1.0, -0.024 / std::f64::consts::PI),
            (2.0, 0.7, 1.0, 0.0),
            (2.0, 0.7, -1.0, 0.0),
        ] {
            let dt = 1.0 / hz;
            let hit: f64 = 0.61 * dt;
            let omega = 2.4;
            let (s, c) = (omega * hit).sin_cos();
            let x = 0.8 * length;
            // At hit, the probe centre is half a leaf thickness plus one radius from its centre plane.
            let y = (0.02 + R + s * x) / c;
            let mut w = probe(4.0 + x, 2.0 + sign * y);
            let mut row = [
                group,
                length / 2.0,
                0.02,
                0.4,
                length / 2.0,
                0.0,
                0.0,
                4.0,
                2.0,
                1.0,
                0.0,
                4.0,
                2.0,
                1.0,
                0.0,
            ];
            row[10] = -sign * omega * dt;
            w.set_moving_boxes(&row, dt, 0.0).unwrap();
            w.step(2.0 * dt).unwrap();
            assert!(w.contacts().is_empty());
            assert_eq!(w.take_bumper("probe").unwrap().impulse_ns, 0.0);
            row[10] = 0.0;
            row[13] += lift * omega * dt;
            row[14] = sign * omega * dt;
            w.set_moving_boxes(&row, dt, 0.0).unwrap();
            measure(&mut w, dt, hit, omega * (x * c + y * s));
            assert!(sign * w.owner_state("probe").unwrap().1[1] > 0.0);
        }
    }
}

#[test]
fn a_late_probe_hits_the_stationary_endpoint_unless_the_fixture_was_cleared() {
    for hz in [30.0, 32.0] {
        let dt = 1.0 / hz;
        let row = [
            0.0, 0.03, 0.2, 0.4, 0.0, 0.0, 0.0, -dt, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0,
        ];
        for clear in [false, true] {
            let mut w = probe(0.03 + R + 2.61 * dt, 0.0);
            w.set_owner_velocity("probe", &[-1.0, 0.0, 0.0, 0.0, 0.0, 0.0])
                .unwrap();
            w.set_moving_boxes(&row, dt, 0.0).unwrap();
            // The rack has stopped by t=dt. Continued drift would cause an early impact.
            w.step(2.0 * dt).unwrap();
            assert_eq!(w.take_bumper("probe").unwrap().impulse_ns, 0.0);
            if clear {
                w.set_moving_boxes(&[], 0.0, 0.0).unwrap();
            }
            w.step(dt).unwrap();
            let (q, v) = w.owner_state("probe").unwrap();
            let impulse = w.take_bumper("probe").unwrap().impulse_ns;
            assert_eq!(w.narrowphase_errors().0, 0);
            if clear {
                assert_eq!(impulse, 0.0);
                assert!((v[0] + 1.0).abs() < 1e-12);
                assert!((q[0] - (0.03 + R - 0.39 * dt)).abs() < 1e-12);
            } else {
                assert!((impulse / M - 1.0).abs() < 0.03);
                assert!(v[0].abs() < 0.03);
                assert!((q[0] - (0.03 + R)).abs() < 0.001);
            }
        }
    }
}

#[test]
fn insertion_motion_and_withdrawal_clear_of_the_probe_leave_state_and_clock_unchanged() {
    let mut control = probe(0.0, 0.0);
    let mut w = probe(0.0, 0.0);
    for world in [&mut control, &mut w] {
        world
            .set_owner_velocity("probe", &[0.2, -0.3, 0.0, 0.0, 0.0, 0.0])
            .unwrap();
    }
    let row = [
        0.0, 0.1, 0.2, 0.4, 0.0, 0.0, 0.0, 2.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0,
    ];
    for n in 0..6 {
        if n == 1 {
            w.set_moving_boxes(&row, 0.1, 0.5).unwrap();
        }
        if n == 4 {
            w.set_moving_boxes(&[], 0.0, 0.5).unwrap();
        }
        for world in [&mut control, &mut w] {
            world.step(1.0 / 30.0).unwrap();
        }
        assert_eq!(w.time(), control.time());
        assert_eq!(
            w.owner_state("probe").unwrap(),
            control.owner_state("probe").unwrap()
        );
        assert_eq!(
            w.take_bumper("probe").unwrap(),
            control.take_bumper("probe").unwrap()
        );
    }
}

#[test]
fn invalid_rows_do_not_replace_the_last_accepted_motion() {
    let dt = 1.0 / 32.0;
    let hit = 0.61 * dt;
    let mut w = probe(0.03 + R + hit, 0.0);
    let row = [
        0.0, 0.03, 0.2, 0.4, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, dt, 0.0, 1.0, 0.0,
    ];
    w.set_moving_boxes(&row, dt, 0.0).unwrap();
    assert!(w.set_moving_boxes(&row[..14], dt, 0.5).is_err());
    assert!(w.set_moving_boxes(&row, 0.0, 0.5).is_err());
    assert!(w.set_moving_boxes(&row, dt, f64::NAN).is_err());
    for (i, x) in [(0, 1.5), (1, 0.0), (6, f64::INFINITY), (11, 0.3)] {
        let mut bad = row;
        bad[i] = x;
        assert!(w.set_moving_boxes(&[row, bad].concat(), dt, 0.5).is_err());
    }
    measure(&mut w, dt, hit, 1.0);
}
