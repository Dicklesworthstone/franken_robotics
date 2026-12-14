//! The prop and wrist can move relative to one another under a compliant
//! weld. Transport each motion separately, never equate their powers.
use super::{
    CONTROL_DT, ColliderShape, Controller, G, H, HandTarget, Shape, UP, World, add_robot, base, box_inertia,
    step_controlled,
};
use frob_kitchen_world::{pose, quat_of, world::GraspSample};
use fs_ga::{
    Twist, Vec3, Wrench,
    lie::{Se3, So3},
};

const MASS: f64 = 2.0;

fn rotate(t: Twist, r: So3) -> Twist {
    Twist::new(r.rotate(t.angular).unwrap(), r.rotate(t.linear).unwrap())
}

// Use the measured prop twist for all three representations of payload
// power. Independently shift wrist velocity to the point of application.
fn powers(s: &GraspSample) -> [f64; 4] {
    let wrist = s.world_from_wrist;
    let prop = s.world_from_prop;
    let in_wrist = s.in_wrist().unwrap();
    let wrist_from_prop = wrist.inverse().unwrap().compose(prop).unwrap();
    let world = rotate(s.prop_twist, prop.rotation());
    let arm = prop.translation() - wrist.translation();
    let wrist_motion = rotate(s.wrist_twist, wrist.rotation());
    let point_velocity = wrist_motion.linear + wrist_motion.angular.cross(arm);
    let point_power = s.on_prop.force.dot(point_velocity) + s.on_prop.torque.dot(wrist_motion.angular);
    let prop_from_point = Se3::from_parts(prop.rotation().inverse(), Vec3::new(0.0, 0.0, 0.0)).unwrap();
    let p = [
        s.on_prop.pairing(world),
        in_wrist.pairing(s.prop_twist.transform_by(&wrist_from_prop)),
        s.on_prop.transform_by(&prop_from_point).pairing(s.prop_twist),
        in_wrist.pairing(s.wrist_twist),
    ];
    // These compare identical solver samples. Only arithmetic roundoff enters.
    let scale = 1.0
        + s.on_prop.force.norm() * (world.linear.norm() + point_velocity.norm())
        + (s.on_prop.torque.norm() + arm.norm() * s.on_prop.force.norm())
            * (world.angular.norm() + wrist_motion.angular.norm());
    let tol = 1024.0 * f64::EPSILON * scale;
    for diff in [p[0] - p[1], p[0] - p[2], p[3] - point_power] {
        assert!(
            diff.abs() <= tol,
            "t={} powers={p:?} point={point_power} tol={tol}",
            s.start_s
        );
    }
    p
}

#[test]
fn translated_tilted_wrench_preserves_power_and_detects_reversed_arm() {
    let tilt = pose([0.0; 3], [0.9, 0.4, 0.0, 0.0]).unwrap();
    let yaw = pose([0.0; 3], [0.8, 0.0, 0.0, 0.6]).unwrap();
    let a = yaw.compose(tilt).unwrap();
    let b = tilt.compose(yaw).unwrap();
    assert_ne!(a.rotation().matrix().m, b.rotation().matrix().m);
    let velocity = Twist::new(Vec3::new(1.0, 2.0, -1.0), Vec3::new(-0.5, 0.2, 0.8));
    let f = Wrench::new(Vec3::new(0.5, -0.1, 0.9), Vec3::new(2.0, -3.0, 19.0));
    for arm in [Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.12, -0.07, 0.2)] {
        let mut s = GraspSample {
            start_s: 0.0,
            end_s: H,
            world_from_wrist: a,
            world_from_prop: Se3::from_parts(b.rotation(), arm).unwrap(),
            wrist_twist: velocity,
            prop_twist: velocity,
            on_prop: f,
        };
        let expected = powers(&s);
        let torque = a.rotation().rotate(s.in_wrist().unwrap().torque).unwrap();
        assert!((torque - (f.torque + arm.cross(f.force))).norm() < 1e-12);
        if arm.norm() > 0.0 {
            let wrong = Wrench::new(f.torque - arm.cross(f.force), f.force);
            assert!((wrong.pairing(rotate(velocity, a.rotation())) - expected[3]).abs() > 0.1);
        }
        let q = quat_of(a.rotation());
        s.world_from_wrist = pose([0.0; 3], q.map(|v| -v)).unwrap();
        let shift = pose([2.1, -1.2, 0.8], [0.8, 0.1, -0.3, 0.5]).unwrap();
        s.world_from_wrist = shift.compose(s.world_from_wrist).unwrap();
        s.world_from_prop = shift.compose(s.world_from_prop).unwrap();
        // The reference point moves with the prop, so rotate both vectors only.
        s.on_prop = Wrench::new(
            shift.transform_vector(f.torque).unwrap(),
            shift.transform_vector(f.force).unwrap(),
        );
        for (p, q) in powers(&s).into_iter().zip(expected) {
            assert!((p - q).abs() < 1e-11);
        }
    }
}

fn carry(side: usize, h: f64) -> f64 {
    let sign = if side == 0 { 1.0 } else { -1.0 };
    let mut w = World::new(h, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    add_robot(&mut w, "g1", "g1", 0.0, 0.0);
    w.add_static_box([0.30, 0.15, 0.375], [0.25, sign * 0.50, 0.375], UP, 0.5)
        .unwrap();
    let half = [0.12, 0.08, 0.02];
    w.add_prop(
        "pan",
        MASS,
        [0.0; 3],
        box_inertia(MASS, half),
        Shape::Prim(ColliderShape::Box { half_extents: half }),
        [0.25, sign * 0.43, 0.771],
        UP,
        0.4,
    )
    .unwrap();
    let mut c = Controller::new(&mut w, "g1").unwrap();
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.5).unwrap();
    let link = c.hand_link_name(side).unwrap();
    let wrist = w
        .link_names()
        .unwrap()
        .iter()
        .position(|l| l == &format!("g1/{link}"))
        .unwrap();
    let prop = w.owner_links("pan").unwrap().start;
    let grip = [0.25, sign * 0.40, 0.89];
    let r = So3::identity().matrix().m;
    c.set_hand_target(
        side,
        Some(HandTarget {
            p: grip,
            r,
            base_frame: false,
        }),
    )
    .unwrap();
    step_controlled(&mut w, std::slice::from_mut(&mut c), 3.0).unwrap();
    let hand = c.hand_position(&mut w, side).unwrap();
    let distance = (0..3).map(|i| (hand[i] - grip[i]).powi(2)).sum::<f64>().sqrt();
    assert!(distance < 0.02, "{link} missed grip by {distance} m");
    assert!(w.last_grasp(wrist, prop, w.time()).is_none());
    w.grasp("g1", &link, "pan", true).unwrap();
    assert!(w.last_grasp(wrist, prop, w.time()).is_none());
    c.set_payload(side, MASS);
    c.set_hand_target(
        side,
        Some(HandTarget {
            p: [0.30, sign * 0.18, 0.95],
            r,
            base_frame: true,
        }),
    )
    .unwrap();
    step_controlled(&mut w, std::slice::from_mut(&mut c), 1.5).unwrap();
    assert!(w.owner_state("pan").unwrap().0[2] > 0.8);
    let yaw0 = base(&mut w, "g1").1;
    // Turn away from the counter. Measure only the loaded carry, excluding
    // pickup and release. Compare against displacement from the free body.
    c.set_base_command(0.0, 0.0, -sign * 0.25);
    let mut sum_abs = 0.0;
    let mut duration = 0.0;
    let mut impulse_z = 0.0;
    let mut lever_peak = 0.0_f64;
    let mut contacts = Vec::new();
    for tick in 0..500 {
        c.update(&mut w, CONTROL_DT).unwrap();
        for substep in 0..(CONTROL_DT / h).round() as usize {
            let before = w.time();
            w.step(h).unwrap();
            let s = w.last_grasp(wrist, prop, w.time()).expect("missing wrist reaction");
            assert!(w.last_grasp(prop, wrist, w.time()).is_none());
            assert!(w.last_grasp(wrist, prop, before).is_none());
            let dt = s.end_s - s.start_s;
            assert!(s.start_s >= before && dt <= h + 1e-12);
            let p = powers(&s);
            let (q, v) = w.owner_state("pan").unwrap();
            assert!(q[2] > 0.8, "{link} lost the pan");
            let end = pose([q[0], q[1], q[2]], [q[3], q[4], q[5], q[6]]).unwrap();
            let origin = s.world_from_prop.translation();
            let delta = end.translation() - origin;
            let rot = s.world_from_prop.rotation();
            let angle = end.rotation().compose(rot.inverse()).unwrap().log().angular;
            let f = s.on_prop.force;
            let tau = s.on_prop.torque;
            let work = f.dot(delta) + tau.dot(angle);
            let v1 = Vec3::new(v[0], v[1], v[2]);
            let omega1 = rot.rotate(Vec3::new(v[3], v[4], v[5])).unwrap();
            let end_power = f.dot(v1) + tau.dot(omega1);
            // DiscreteMetric advances position with the *next* velocity.
            // Its finite work must agree up to pose roundoff. The previous
            // velocity incurs a first-order quadrature error, measured below.
            let scale = 1.0 + f.norm() * (1.0 + origin.norm()) + tau.norm();
            assert!((work - dt * end_power).abs() <= 2048.0 * f64::EPSILON * scale);
            let residual = work - dt * p[0];
            let arm = origin - s.world_from_wrist.translation();
            lever_peak = lever_peak.max(arm.cross(f).norm());
            // Check the action sign against the pan's independent momentum
            // balance. Include any additional real contacts with the prop.
            w.link_contact_forces_into(&mut contacts).unwrap();
            let [fx, fy, fz] = contacts[prop];
            let external = f + Vec3::new(fx, fy, fz - MASS * G);
            let dp = (v1 - rot.rotate(s.prop_twist.linear).unwrap()).scale(MASS);
            let impulse_error = (dp - external.scale(dt)).norm();
            // The world solves to relative 1e-9. Scale by an impulse norm
            // with headroom for the six rows and the contact sum.
            assert!(
                impulse_error <= 32.0e-9 * (1.0 + dt * external.norm()),
                "impulse error {impulse_error}"
            );
            sum_abs += residual.abs();
            duration += dt;
            impulse_z += dt * f.z;
            if tick % 100 == 0 && substep == 0 {
                println!(
                    "g1/{link}[{wrist}] -> pan[{prop}] t={} dt={dt} world_point_m={origin:?} wrist_m={:?} wrist_q={:?} pan_q={:?} world_nm_n={:?} wrist_motion={:?} prop_motion={:?} world_wrist_object_hand_w={p:?} work_j={work} residual_j={residual} impulse_error_ns={impulse_error}",
                    s.start_s,
                    s.world_from_wrist.translation(),
                    quat_of(s.world_from_wrist.rotation()),
                    quat_of(rot),
                    s.on_prop.to_array(),
                    s.wrist_twist.to_array(),
                    s.prop_twist.to_array()
                );
            }
        }
    }
    let turn = (base(&mut w, "g1").1 - yaw0) * -sign;
    assert!(turn > 0.1, "{link} turn={turn}");
    assert!(
        duration > 1.9 && impulse_z / duration > MASS * G * 0.5 && lever_peak > 0.1,
        "missing offset load on {link}"
    );
    w.grasp("g1", &link, "pan", false).unwrap();
    c.set_payload(side, 0.0);
    assert!(w.last_grasp(wrist, prop, w.time()).is_none());
    step_controlled(&mut w, std::slice::from_mut(&mut c), 0.1).unwrap();
    assert!(w.last_grasp(wrist, prop, w.time()).is_none());
    sum_abs / duration
}

#[test]
fn both_g1_hands_lift_turn_and_release_with_converging_work() {
    for side in 0..2 {
        let coarse = carry(side, H);
        let fine = carry(side, H / 2.0);
        println!("side={side} mean_abs_work_error_w 2ms={coarse} 1ms={fine}");
        assert!(
            fine < coarse,
            "side={side} work residual did not decrease from {coarse} to {fine}"
        );
    }
}
