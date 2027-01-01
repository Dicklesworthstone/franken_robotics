//! Physical checks of the FrankenSim kitchen world. The robots are the URDFs `web/src/kitchen/robot_urdf.ts`
//! generates (`tests/fixtures`, kept equal to the generator by `web/src/kitchen_frankensim_world.test.ts`).

use std::collections::BTreeMap;
use std::time::Instant;

use fs_contact::multiccd::ColliderShape;
use frob_kitchen_world::{Shape, World, box_inertia, cylinder_inertia};

const G: f64 = 9.80665;
const H: f64 = 0.002;
const UP: [f64; 4] = [1.0, 0.0, 0.0, 0.0];

fn world() -> World {
    let mut w = World::new(H, [0.0, 0.0, -G]);
    w.add_floor(0.0, 0.8);
    w
}

/// `{"name":[[x,y,z],…],…}` as the generator writes it.
fn hulls(json: &str) -> BTreeMap<String, Vec<[f64; 3]>> {
    let mut out = BTreeMap::new();
    let mut rest = json.trim();
    while let Some(start) = rest.find('"') {
        let after = &rest[start + 1..];
        let end = after.find('"').expect("name end");
        let name = after[..end].to_owned();
        let body = &after[end..];
        let open = body.find("[[").expect("points");
        let close = body.find("]]").expect("points end");
        let pts = body[open + 2..close]
            .split("],[")
            .map(|t| {
                let v: Vec<f64> = t.split(',').map(|x| x.trim().parse().expect("number")).collect();
                [v[0], v[1], v[2]]
            })
            .collect();
        out.insert(name, pts);
        rest = &body[close + 2..];
    }
    out
}

fn robot(w: &mut World, id: &str, name: &str, x: f64, y: f64) {
    let xml = std::fs::read_to_string(format!("{}/tests/fixtures/{name}.urdf", env!("CARGO_MANIFEST_DIR"))).expect("urdf");
    let json = std::fs::read_to_string(format!("{}/tests/fixtures/{name}.hulls.json", env!("CARGO_MANIFEST_DIR"))).expect("hulls");
    w.add_robot_urdf(id, &xml, &hulls(&json), [x, y, 1.5], UP, 0.9).expect("import");
    w.place_on(id, 0.0, 0.001).expect("place");
}

/// Stiff PD at the current configuration: kp = effort / 0.08 rad (estimate), critically damped for 0.3 kg·m².
fn hold_pose(w: &mut World, id: &str) {
    let (q, v) = w.owner_state(id).expect("state");
    let names = w.joint_names(id).expect("names");
    let _ = names;
    let kp: Vec<f64> = (0..v.len()).map(|i| if i < 6 { 0.0 } else { 800.0 }).collect();
    let kd: Vec<f64> = kp.iter().map(|k| 2.0 * (k * 0.3).sqrt()).collect();
    w.set_joint_targets(id, &q, &kp, &kd).expect("targets");
}

fn z_of(w: &mut World, id: &str) -> f64 {
    w.owner_state(id).expect("state").0[2]
}

#[test]
fn a_dropped_box_comes_to_rest_on_the_floor() {
    let mut w = world();
    let h = [0.1, 0.1, 0.1];
    w.add_prop("box", 2.0, [0.0; 3], box_inertia(2.0, h), Shape::Prim(ColliderShape::Box { half_extents: h }),
        [0.0, 0.0, 0.5], UP, 0.6).expect("box");
    let mut max_late_vz: f64 = 0.0;
    for k in 0..1000 {
        w.step(H).expect("step");
        if k >= 750 {
            max_late_vz = max_late_vz.max(w.owner_state("box").unwrap().1[2].abs());
        }
    }
    let z = z_of(&mut w, "box");
    let penetration = 0.1 - z;
    println!("box rest: centre z {z:.6} m, penetration {:.3} mm, last-0.5 s max |vz| {max_late_vz:.2e} m/s", penetration * 1e3);
    assert!(penetration < 1e-3 && penetration > -1e-3, "penetration {penetration}");
    assert!(max_late_vz < 1e-3, "jitter {max_late_vz}");
}

#[test]
fn a_pan_rests_on_a_counter_and_slides_to_a_coulomb_stop() {
    let mut w = world();
    w.add_static_box([0.6, 0.4, 0.45], [0.0, 0.0, 0.45], UP, 0.35).expect("counter");
    let h = [0.16, 0.13, 0.03];
    w.add_prop("pan", 2.0, [0.0; 3], box_inertia(2.0, h), Shape::Prim(ColliderShape::Box { half_extents: h }),
        [-0.3, 0.0, 0.9 + 0.031], UP, 0.35).expect("pan");
    w.step(1.0).expect("settle");
    let (q0, _) = w.owner_state("pan").unwrap();
    w.step(1.0).expect("rest");
    let (q1, _) = w.owner_state("pan").unwrap();
    let drift = ((q1[0] - q0[0]).powi(2) + (q1[1] - q0[1]).powi(2) + (q1[2] - q0[2]).powi(2)).sqrt();
    println!("pan at rest: drift {:.4} mm over 1 s, height {:.5} m", drift * 1e3, q1[2]);
    assert!(drift < 1e-3, "drift {drift}");
    // A 1 m/s push along x: Coulomb friction stops it in v²/(2μg).
    w.set_owner_velocity("pan", &[1.0, 0.0, 0.0, 0.0, 0.0, 0.0]).unwrap();
    let x0 = q1[0];
    let mut stop_t = None;
    for k in 0..1000 {
        w.step(H).unwrap();
        if w.owner_state("pan").unwrap().1[0].abs() < 1e-3 && stop_t.is_none() {
            stop_t = Some((k + 1) as f64 * H);
        }
    }
    let d = w.owner_state("pan").unwrap().0[0] - x0;
    let expect = 1.0 / (2.0 * 0.35 * G);
    println!("pan slide: {:.4} m against v0²/(2μg) = {expect:.4} m; stopped after {:?} s (v0/(μg) = {:.3} s)",
        d, stop_t, 1.0 / (0.35 * G));
    assert!((d - expect).abs() < 0.1 * expect, "slide {d} vs {expect}");
}

/// Pairs without a closed-form kernel go through FrankenSim's GJK/EPA + MultiCCD route: a cylinder pan and a
/// convex-hull bowl on a box counter.
#[test]
fn a_cylinder_pan_and_a_hull_bowl_rest_on_a_counter() {
    let mut w = world();
    w.add_static_box([0.6, 0.4, 0.45], [0.0, 0.0, 0.45], UP, 0.5).expect("counter");
    w.add_prop("pan", 1.2, [0.0; 3], cylinder_inertia(1.2, 0.13, 0.03),
        Shape::Prim(ColliderShape::Cylinder { radius: 0.13, half_length: 0.03 }), [-0.25, 0.0, 0.9 + 0.08], UP, 0.3)
        .expect("pan");
    // An octagonal bowl: a 0.08 m ring at its foot (z -0.04), a 0.12 m ring at its rim (z +0.04).
    let mut pts = Vec::new();
    for k in 0..8 {
        let a = std::f64::consts::TAU * f64::from(k) / 8.0;
        pts.push([0.08 * a.cos(), 0.08 * a.sin(), -0.04]);
        pts.push([0.12 * a.cos(), 0.12 * a.sin(), 0.04]);
    }
    let bowl = w.hull_shape(&pts).expect("hull");
    w.add_prop("bowl", 0.6, [0.0; 3], box_inertia(0.6, [0.12, 0.12, 0.04]), bowl, [0.25, 0.0, 0.9 + 0.08], UP, 0.4)
        .expect("bowl");
    w.step(1.5).expect("settle");
    let (pan, bowl) = (z_of(&mut w, "pan"), z_of(&mut w, "bowl"));
    let (refused, last) = w.narrowphase_errors();
    println!("general convex: cylinder pan at {pan:.5} m (rest 0.93), hull bowl at {bowl:.5} m (rest 0.94); \
        {refused} refused queries {last:?}");
    assert_eq!(refused, 0, "{last:?}");
    assert!((pan - 0.93).abs() < 1e-3, "pan {pan}");
    assert!((bowl - 0.94).abs() < 1e-3, "bowl {bowl}");
}

#[test]
fn a_door_swings_shut_under_its_closer() {
    let mut w = world();
    // A 0.6 m leaf, 8 kg, closer 25 N·m/rad with 6 N·m·s/rad toward 0, released at 1.2 rad.
    w.add_door("door", [0.0, 0.0, 1.0], UP, [0.3, 0.02, 0.9], [0.3, 0.0, 0.0], 8.0, [0.0, 1.9], [25.0, 6.0, 0.0], 0.5)
        .expect("door");
    w.set_owner_configuration("door", &[1.2]).unwrap();
    let mut peak = 1.2f64;
    for _ in 0..1500 {
        w.step(H).unwrap();
        peak = peak.min(w.owner_state("door").unwrap().0[0]);
    }
    let (q, v) = w.owner_state("door").unwrap();
    println!("door: angle after 3 s {:.4} rad, rate {:.2e} rad/s, lowest {:.4} rad", q[0], v[0], peak);
    assert!(q[0].abs() < 0.03 && v[0].abs() < 0.01, "door {q:?} {v:?}");
}

#[test]
fn a_fast_ball_does_not_tunnel_through_a_thin_plate() {
    let mut w = world();
    w.add_static_box([0.3, 0.3, 0.0025], [0.0, 0.0, 0.2], UP, 0.5).expect("plate");
    w.add_prop("ball", 0.1, [0.0; 3], cylinder_inertia(0.1, 0.02, 0.02), Shape::Prim(ColliderShape::Sphere { radius: 0.02 }),
        [0.0, 0.0, 0.5], UP, 0.5).expect("ball");
    w.set_owner_velocity("ball", &[0.0, 0.0, -25.0, 0.0, 0.0, 0.0]).unwrap();
    for _ in 0..12 {
        w.step(H).unwrap();
        let (q, v) = w.owner_state("ball").unwrap();
        let c: Vec<String> = w.contacts().iter().map(|c| format!("d={:.4} n=[{:.2},{:.2},{:.2}] f={:.1}", c.distance, c.normal[0], c.normal[1], c.normal[2], c.force[0])).collect();
        println!("ball trace: z {:.4} vz {:.3} contacts {:?}", q[2], v[2], c);
    }
    w.step(0.2).unwrap();
    let z = z_of(&mut w, "ball");
    println!("ball at 25 m/s (5 cm per substep) onto a 5 mm plate: centre z {z:.4} m (plate top 0.2025 m)");
    assert!(z > 0.2025 + 0.02 - 2e-3, "tunnelled: z {z}");
}

const CRANE: &str = r#"<robot name="crane">
<link name="base"><inertial><origin xyz="0 0 0.05"/><mass value="400"/><inertia ixx="40" ixy="0" ixz="0" iyy="40" iyz="0" izz="60"/></inertial>
<collision><origin xyz="0 0 0.05"/><geometry><box size="1.2 1.2 0.1"/></geometry></collision></link>
<link name="gripper"><inertial><origin xyz="0 0 0"/><mass value="3"/><inertia ixx="0.02" ixy="0" ixz="0" iyy="0.02" iyz="0" izz="0.02"/></inertial>
<collision><origin xyz="0 0 0"/><geometry><box size="0.1 0.1 0.04"/></geometry></collision></link>
<joint name="lift" type="prismatic"><parent link="base"/><child link="gripper"/><origin xyz="0.4 0 0.2"/><axis xyz="0 0 1"/><limit lower="-0.2" upper="1.0" effort="2000" velocity="2"/></joint>
</robot>"#;

#[test]
fn a_weld_grasp_lifts_and_carries_a_pan_and_release_drops_it() {
    let mut w = world();
    w.add_robot_urdf("crane", CRANE, &BTreeMap::new(), [0.0, 0.0, 0.0], UP, 0.8).unwrap();
    w.place_on("crane", 0.0, 0.0).unwrap();
    let h = [0.12, 0.1, 0.03];
    // The pan sits on the base, just under the gripper.
    w.add_prop("pan", 1.5, [0.0; 3], box_inertia(1.5, h), Shape::Prim(ColliderShape::Box { half_extents: h }),
        [0.4, 0.0, 0.1 + 0.03 + 0.001], UP, 0.4).unwrap();
    let (q, _) = w.owner_state("crane").unwrap();
    let mut target = q.clone();
    let lift = 7;
    // Gripper bottom 4 mm above the pan.
    target[lift] = -0.015;
    // A 4.5 kg load on the lift: 5 kN/m, critically damped.
    let kp = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 5000.0];
    let kd = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 300.0];
    w.set_joint_targets("crane", &target, &kp, &kd).unwrap();
    w.step(1.0).unwrap();
    let pan0 = z_of(&mut w, "pan");
    w.grasp("crane", "gripper", "pan", true).unwrap();
    target[lift] = 0.4;
    w.set_joint_targets("crane", &target, &kp, &kd).unwrap();
    for _ in 0..8 {
        w.step(0.25).unwrap();
        let grip = w.owner_state("crane").unwrap().0[lift];
        let panz = z_of(&mut w, "pan");
        let n = w.contacts().len();
        println!("weld trace: gripper q {grip:.4} pan z {panz:.4} contacts {n}");
    }
    let pan1 = z_of(&mut w, "pan");
    let grip = w.owner_state("crane").unwrap().0[lift];
    println!("weld lift: pan {pan0:.4} -> {pan1:.4} m, gripper travel {grip:.4} m");
    assert!(pan1 - pan0 > 0.38, "lifted {}", pan1 - pan0);
    w.grasp("crane", "gripper", "pan", false).unwrap();
    w.step(1.5).unwrap();
    let pan2 = z_of(&mut w, "pan");
    println!("released: pan back at {pan2:.4} m");
    assert!((pan2 - pan0).abs() < 0.01, "dropped to {pan2}");
}

/// A robot on flat feet under stiff PD: the floor carries its weight, its base stays put.
fn stands(name: &str, seconds: f64) {
    let mut w = world();
    robot(&mut w, name, name, 0.0, 0.0);
    hold_pose(&mut w, name);
    let mass = w.owner_mass(name).unwrap();
    let (q0, _) = w.owner_state(name).unwrap();
    let steps = (seconds / H) as usize;
    let (mut fz_sum, mut n) = (0.0, 0usize);
    let mut zs = Vec::new();
    let start = Instant::now();
    for k in 0..steps {
        w.step(H).unwrap();
        if k as f64 * H > seconds - 2.0 {
            let range = w.owner_links(name).unwrap();
            let f = w.link_contact_forces().unwrap();
            fz_sum += f[range].iter().map(|f| f[2]).sum::<f64>();
            n += 1;
            zs.push(z_of(&mut w, name));
        }
    }
    let wall = start.elapsed().as_secs_f64();
    let (q1, _) = w.owner_state(name).unwrap();
    let ratio = fz_sum / n as f64 / (mass * G);
    let drift = ((q1[0] - q0[0]).powi(2) + (q1[1] - q0[1]).powi(2)).sqrt();
    let mean = zs.iter().sum::<f64>() / zs.len() as f64;
    let sd = (zs.iter().map(|z| (z - mean).powi(2)).sum::<f64>() / zs.len() as f64).sqrt();
    println!(
        "{name}: {mass:.2} kg; floor carries {:.2} % of weight over the last 2 s; base drift {:.2} mm, base height {mean:.4} m ± {:.3} mm; {:.2} s wall per simulated s",
        ratio * 100.0, drift * 1e3, sd * 1e3, wall / seconds
    );
    assert!((ratio - 1.0).abs() < 0.01, "{name} ground reaction {ratio}");
    assert!(drift < 0.01, "{name} drifted {drift}");
    assert!(sd < 1e-3, "{name} base height wobbles {sd}");
    assert_eq!(w.narrowphase_errors().0, 0, "{name}: {:?}", w.narrowphase_errors().1);
}

#[test]
fn the_g1_stands_on_flat_feet() {
    stands("g1", 10.0);
}

#[test]
fn optimus_stands_on_flat_feet() {
    stands("optimus", 6.0);
}

#[test]
fn the_quad_arm_stands_on_four_feet() {
    stands("quad-arm", 6.0);
}

#[test]
fn three_robots_and_ten_props_cost() {
    let mut w = world();
    w.add_static_box([1.2, 0.4, 0.45], [0.0, 2.0, 0.45], UP, 0.35).unwrap();
    for (i, (name, x)) in [("g1", -1.5), ("optimus", 0.0), ("quad-arm", 1.5)].into_iter().enumerate() {
        robot(&mut w, &format!("{name}-{i}"), name, x, 0.0);
        hold_pose(&mut w, &format!("{name}-{i}"));
    }
    for k in 0..10 {
        let h = [0.12, 0.1, 0.03];
        w.add_prop(&format!("pan{k}"), 1.5, [0.0; 3], box_inertia(1.5, h), Shape::Prim(ColliderShape::Box { half_extents: h }),
            [-1.0 + 0.22 * k as f64, 2.0, 0.9 + 0.031], UP, 0.35).unwrap();
    }
    w.step(H).unwrap();
    let start = Instant::now();
    w.step(1.0).unwrap();
    let wall = start.elapsed().as_secs_f64();
    println!("3 robots + 10 pans, same-step friction (2 solves): {wall:.3} s wall per simulated second at {H} s substeps ({} contacts)", w.contacts().len());
    w.same_step_friction = false;
    let start = Instant::now();
    w.step(1.0).unwrap();
    let wall = start.elapsed().as_secs_f64();
    println!("3 robots + 10 pans, warm friction bounds (1 solve): {wall:.3} s wall per simulated second ({} contacts)", w.contacts().len());
    assert_eq!(w.narrowphase_errors().0, 0, "{:?}", w.narrowphase_errors().1);
}

#[test]
fn a_passive_damped_fallen_robot_sleeps_holds_pose_and_wakes_on_collision_or_command() {
    let mut w = world();
    // Place an active standing robot away from the fallen one: active servos must never sleep.
    robot(&mut w, "active", "quad-arm", 3.0, 0.0);
    hold_pose(&mut w, "active");

    // Place a second robot tipped onto its side with passive viscous damping (kp = 0, tau = 0, kd > 0),
    // matching `world_fleet.ts::dampMember` after a sustained fall.
    let xml = std::fs::read_to_string(format!("{}/tests/fixtures/quad-arm.urdf", env!("CARGO_MANIFEST_DIR"))).expect("urdf");
    let json = std::fs::read_to_string(format!("{}/tests/fixtures/quad-arm.hulls.json", env!("CARGO_MANIFEST_DIR"))).expect("hulls");
    let side_q = [std::f64::consts::FRAC_1_SQRT_2, std::f64::consts::FRAC_1_SQRT_2, 0.0, 0.0];
    w.add_robot_urdf("fallen", &xml, &hulls(&json), [0.0, 0.0, 0.45], side_q, 0.9).expect("import fallen");
    let (q0, v0) = w.owner_state("fallen").expect("state");
    let zeros = vec![0.0; v0.len()];
    let kd: Vec<f64> = (0..v0.len()).map(|i| if i < 6 { 0.0 } else { 8.0 }).collect();
    w.set_feedforward("fallen", &zeros).expect("zero tau");
    w.set_joint_targets("fallen", &q0, &zeros, &kd).expect("passive damping");

    // Place a heavy ram box 1.5 m away from the start so we can launch it via feedforward without calling
    // `set_owner_velocity` (which rebuilds the world and wakes every owner).
    let box_h = [0.25, 0.25, 0.25];
    w.add_prop("ram", 25.0, [0.0; 3], box_inertia(25.0, box_h), Shape::Prim(ColliderShape::Box { half_extents: box_h }),
        [-1.8, 0.0, 0.26], UP, 0.1).expect("ram");

    // Let the fallen robot hit the floor and damp to rest.
    let mut slept_at = None;
    for k in 0..4000 {
        w.step(H).expect("step");
        if w.is_asleep("fallen").unwrap() {
            slept_at = Some((k + 1) as f64 * H);
            break;
        }
    }
    assert!(slept_at.is_some(), "passive damped fallen robot should sleep once settled on the floor");
    assert!(!w.is_asleep("active").unwrap(), "active controlled robot must never sleep");

    // While asleep, the fallen robot contributes zero contacts and holds exact qpos with zero velocity.
    let fallen_links = w.owner_links("fallen").unwrap();
    let (q_sleep, _) = w.owner_state("fallen").unwrap();
    w.step(0.5).expect("step while asleep");
    assert!(w.is_asleep("fallen").unwrap(), "fallen robot remains asleep undisturbed");
    assert!(!w.is_asleep("active").unwrap(), "active robot stays awake");
    let fallen_contacts = w
        .contacts()
        .iter()
        .filter(|c| {
            (c.link_a >= 0 && fallen_links.contains(&(c.link_a as usize)))
                || (c.link_b >= 0 && fallen_links.contains(&(c.link_b as usize)))
        })
        .count();
    assert_eq!(fallen_contacts, 0, "sleeping fallen robot must emit no contact rows");
    let (q_after, v_after) = w.owner_state("fallen").unwrap();
    assert_eq!(q_after, q_sleep, "sleeping robot configuration must stay exact");
    assert!(v_after.iter().all(|&x| x == 0.0), "sleeping robot velocities must stay zero");

    // Negative control: launching `ram` via feedforward wakes ONLY `ram`; `fallen` stays asleep until `ram` enters
    // broad-phase reach, then wakes from the collision and absorbs real momentum.
    w.set_feedforward("ram", &[350.0, 0.0, 0.0, 0.0, 0.0, 0.0]).expect("push ram");
    assert!(w.is_asleep("fallen").unwrap(), "commanding another owner must not wake fallen robot");
    let mut still_asleep_while_far = false;
    let mut woke_on_impact = false;
    let mut peak_speed = 0.0f64;
    for k in 0..450 {
        w.step(H).expect("impact step");
        if k == 5 {
            still_asleep_while_far = w.is_asleep("fallen").unwrap();
        }
        if !w.is_asleep("fallen").unwrap() {
            woke_on_impact = true;
            let (_, vf) = w.owner_state("fallen").unwrap();
            let spd = (vf[0] * vf[0] + vf[1] * vf[1] + vf[2] * vf[2]).sqrt();
            peak_speed = peak_speed.max(spd);
        }
        if k == 120 {
            w.set_feedforward("ram", &[0.0; 6]).expect("coast ram");
        }
    }
    assert!(still_asleep_while_far, "fallen robot must stay asleep while ram is still far away");
    assert!(woke_on_impact, "approaching/colliding body must wake sleeping fallen robot");
    assert!(peak_speed > 0.05, "impact must transfer real momentum to woken fallen robot, got peak_speed={peak_speed}");

    // Negative control: applying active stiffness (kp > 0) or link load wakes a sleeping robot immediately.
    for _ in 0..3000 {
        w.step(H).expect("post-impact settle");
        if w.is_asleep("fallen").unwrap() {
            break;
        }
    }
    assert!(w.is_asleep("fallen").unwrap(), "fallen robot returns to sleep after impact settles");
    let (q_now, _) = w.owner_state("fallen").unwrap();
    let kp_wake: Vec<f64> = (0..v0.len()).map(|i| if i < 6 { 0.0 } else { 10.0 }).collect();
    w.set_joint_targets("fallen", &q_now, &kp_wake, &kd).expect("wake via kp");
    assert!(!w.is_asleep("fallen").unwrap(), "non-zero kp command must wake sleeping robot");
    // Return to passive damping, let sleep again, and confirm set_link_load add + remove both wake it.
    w.set_joint_targets("fallen", &q_now, &zeros, &kd).expect("back to passive");
    for _ in 0..400 {
        w.step(H).expect("re-settle 2");
        if w.is_asleep("fallen").unwrap() {
            break;
        }
    }
    assert!(w.is_asleep("fallen").unwrap(), "fallen robot sleeps again once passive");
    let root_link = w.link_names().unwrap()[w.owner_links("fallen").unwrap().start]
        .split_once('/')
        .unwrap()
        .1
        .to_owned();
    w.set_link_load("fallen", &root_link, [0.0, 0.0, 0.0], 2.0).expect("add load");
    assert!(!w.is_asleep("fallen").unwrap(), "adding a link load must wake sleeping robot");
    for _ in 0..400 {
        w.step(H).expect("settle with load");
        if w.is_asleep("fallen").unwrap() {
            break;
        }
    }
    assert!(w.is_asleep("fallen").unwrap(), "fallen robot with constant static load sleeps once motionless");
    w.set_link_load("fallen", &root_link, [0.0, 0.0, 0.0], 0.0).expect("remove load");
    assert!(!w.is_asleep("fallen").unwrap(), "removing a link load must wake sleeping robot");
    assert_eq!(w.narrowphase_errors().0, 0, "{:?}", w.narrowphase_errors().1);
}
