//! Paired, fully stepped controllers. Commands, not solved forces or
//! readbacks, are shared. Every candidate torque goes into its own world.
//! Run with --features stance-kernel --test foot_shear kernel:: -- --nocapture.

use super::{CONTROL_DT, Controller, G, LOADED, World, robot};
use frob_core::id::hash_blob;
use frob_kitchen_world::control::stance_kernel::{Fallback, Request};
use std::collections::BTreeMap;
use std::f64::consts::FRAC_PI_4;
use std::time::Instant;

fn period(world: &mut World, c: &mut Controller, request: Option<&Request>) -> u128 {
    let start = Instant::now();
    if let Some(request) = request {
        c.request_stance_kernel(request);
    }
    c.update(world, CONTROL_DT).expect("control");
    let elapsed = start.elapsed().as_nanos();
    world.step(CONTROL_DT).expect("physics");
    elapsed
}

fn max_error(x: &[f64], y: &[f64]) -> f64 {
    assert!(!x.is_empty() && x.len() == y.len());
    x.iter()
        .zip(y)
        .map(|(a, b)| {
            assert!(a.is_finite() && b.is_finite());
            (a - b).abs()
        })
        .fold(0., f64::max)
}

/// On the *live* horizontal friction faces, [50,50,100] N has 5 N to
/// spare. Its rotated copy violates a fixed face by 15.71 N.
fn verify_counterexample(c: &Controller) {
    let qp = c.last_stance_qp().expect("live QP");
    let n = qp.problem.linear.len();
    assert!(qp.friction_rows.len() >= 4);
    let slack = |f: [f64; 3]| {
        qp.friction_rows
            .clone()
            .take(4)
            .map(|r| {
                let offset = r * n + qp.force_start;
                let row = &qp.problem.rows[offset..offset + 3];
                let value: f64 = row.iter().zip(f).map(|(a, b)| a * b).sum();
                qp.problem.row_upper.unwrap()[r] * qp.force_unit_n - value
            })
            .fold(f64::INFINITY, f64::min)
    };
    assert!((slack([50., 50., 100.]) - 5.).abs() < 1e-10);
    assert!((slack([0., 50.0_f64.hypot(50.), 100.]) - (55. - 50.0_f64.hypot(50.))).abs() < 1e-10);
}

fn paired(name: &str, yaw: f64) -> BTreeMap<usize, &'static str> {
    let fixture = |ext: &str| {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
        hash_blob(&std::fs::read(format!("{dir}/{name}.{ext}")).unwrap()).to_hex()
    };
    let urdf = fixture("urdf");
    let hulls = fixture("hulls.json");
    let controller = hash_blob(include_bytes!("../../src/control.rs")).to_hex();
    let kernel = hash_blob(include_bytes!("../../src/control/stance_kernel.rs")).to_hex();
    let (mut a, mut full) = robot(name, yaw);
    let (mut b, mut candidate) = robot(name, yaw);
    let t0 = a.time();
    assert_eq!(t0, b.time());
    for world in [&mut a, &mut b] {
        world.set_slip_readback(true);
        world.set_torque_readback(true);
    }
    let first = candidate.telemetry.qp_solves;
    let initial_height = a.owner_state(name).unwrap().0[2];
    // The body yaw is a physical change, while frame_turn is a passive
    // re-expression of the solved loads. Exercise a nonidentity frame in
    // each live run, including an actual exchange of world x and y.
    let frame_turn = if yaw == 0. { 2 } else { 4 };
    let active = candidate.stance_request(frame_turn);
    assert_eq!(active, full.stance_request(frame_turn));
    let mut mismatch = active.clone();
    mismatch.actuators.swap(0, 1);
    let mut wrong_limit = active.clone();
    wrong_limit.effort_nm[0] *= 1.01;
    let diagonal = candidate.stance_request(1);
    let mut digests = BTreeMap::new();
    let mut fallback_ticks = Vec::new();
    let mut count = 0;
    let mut support_seen = 0;
    let mut switches = 0;
    let mut prior = None;
    let mut max_tau_delta = 0.0_f64;
    let mut max_load_delta = 0.0_f64;
    let mut max_pose_delta = 0.0_f64;
    let mut peak_power = 0.0_f64;
    let mut peak_effort = 0.0_f64;
    let mut violations = 0;
    let mut active_fallbacks = 0;
    let mut slide_m = 0.;
    let mut load_time = 0.;
    let mut controller_ns = [0u128; 2];
    let mut blocks = Vec::new();
    let mut block = [0u128; 2];
    let mut max_primal = 0.0_f64;
    let mut new_violations = 0;
    let mut torque_count = 0;
    let mut full_infeasible = 0;
    let mut candidate_infeasible = 0;
    // Give the 45-degree and stale/changed requests the same settled
    // operating point as a valid request. Then drive through double and
    // both single-support phases.
    for tick in 1..=600 {
        let command = if tick <= 10 { (0., 0.) } else { (0.22, 0.12) };
        full.set_base_command(command.0, 0., command.1);
        candidate.set_base_command(command.0, 0., command.1);
        let request = match tick {
            3 => Some(&diagonal),
            4 => None,
            5 => Some(&mismatch),
            6 => Some(&wrong_limit),
            _ => Some(&active),
        };
        // Alternate which controller gets the first use of the CPU cache.
        let mut elapsed = [0; 2];
        if tick % 2 == 0 {
            elapsed[0] = period(&mut a, &mut full, None);
            elapsed[1] = period(&mut b, &mut candidate, request);
        } else {
            elapsed[1] = period(&mut b, &mut candidate, request);
            elapsed[0] = period(&mut a, &mut full, None);
        }
        let time_s = a.time();
        assert_eq!(time_s, b.time());
        assert!((time_s - (t0 + tick as f64 * CONTROL_DT)).abs() < 1e-10);
        for i in 0..2 {
            controller_ns[i] += elapsed[i];
            block[i] += elapsed[i];
        }
        if tick % 50 == 0 {
            blocks.push(block);
            block = [0; 2];
        }
        assert!(full.last_stance_readout().is_none());
        let report = candidate
            .last_stance_readout()
            .expect("candidate telemetry");
        assert_eq!(report.tick, first + tick);
        assert_eq!(full.telemetry.qp_status, candidate.telemetry.qp_status);
        assert_eq!(full.telemetry.qp_failures, candidate.telemetry.qp_failures);
        full_infeasible += usize::from(full.telemetry.qp_status.contains("Infeasible"));
        candidate_infeasible += usize::from(candidate.telemetry.qp_status.contains("Infeasible"));
        match tick {
            3 => {
                verify_counterexample(&candidate);
                assert_eq!(report.program, Err(Fallback::FrictionFrame));
            }
            4 => assert_eq!(report.program, Err(Fallback::UnknownContext)),
            5 | 6 => assert_eq!(report.program, Err(Fallback::ActuatorLayout)),
            _ => {}
        }
        match report.program {
            Ok(hash) => {
                assert!(!report.active_changed);
                assert_eq!(candidate.telemetry.qp_status, "Optimal");
                assert!(report.primal_residual.is_finite() && report.primal_residual <= 4e-12);
                assert!(report.power_w.is_finite() && report.max_effort_fraction <= 1.);
                max_primal = max_primal.max(report.primal_residual);
                assert_eq!(hash.len(), 64);
                if let Some(old) = digests.insert(report.contacts, hash) {
                    assert_eq!(old, hash);
                }
                count += 1;
            }
            Err(reason) => {
                if reason == Fallback::ActiveSet {
                    active_fallbacks += 1;
                }
                fallback_ticks.push((tick, time_s, reason));
            }
        }
        let (qa, va) = a.owner_state(name).unwrap();
        let (qb, vb) = b.owner_state(name).unwrap();
        assert!(qa[2] > 0.6 * initial_height && qb[2] > 0.6 * initial_height);
        assert!(
            max_error(&qa, &qb) < 1e-10 && max_error(&va, &vb) < 1e-10,
            "{name} tick {tick}"
        );
        let ra = a.last_torques(name).unwrap();
        let rb = b.last_torques(name).unwrap();
        assert_eq!(ra.dof, rb.dof);
        assert_eq!(ra.effort, rb.effort);
        assert_eq!(ra.tau.len(), if name == "g1" { 29 } else { 54 });
        torque_count += ra.tau.len();
        max_tau_delta = max_tau_delta.max(max_error(&ra.tau, &rb.tau));
        assert!(max_tau_delta < 1e-9, "{name} tick {tick} {max_tau_delta}");
        assert!(max_error(&ra.peak_power_w, &rb.peak_power_w) < 1e-8);
        assert!(max_error(&ra.energy_j, &rb.energy_j) < 1e-8);
        for (i, &d) in rb.dof.iter().enumerate() {
            let bound = rb.effort[i];
            assert!(bound.is_finite() && bound > 0.);
            let ratio = rb.tau[i].abs() / bound;
            let power = (rb.tau[i] * vb[d]).abs();
            assert!(power.is_finite() && ratio.is_finite());
            peak_effort = peak_effort.max(ratio);
            peak_power = peak_power.max(power);
            if ratio > 1. {
                violations += 1;
                if ra.tau[i].abs() <= bound {
                    new_violations += 1;
                }
            }
            assert!(rb.over_s[i] <= ra.over_s[i] + 1e-12);
        }
        let range_a = a.owner_links(name).unwrap();
        let range_b = b.owner_links(name).unwrap();
        // Both measurements follow world.step. The controller's input Fz
        // is one period too old to label a support transition here.
        let forces_a = a.link_contact_forces().unwrap();
        let forces_b = b.link_contact_forces().unwrap();
        let poses_a = a.link_poses().unwrap();
        let poses_b = b.link_poses().unwrap();
        let mut mask = 0;
        for (i, f) in candidate.feet.iter().enumerate() {
            let la = range_a.start + full.feet[i].link;
            let lb = range_b.start + f.link;
            max_load_delta = max_load_delta.max(max_error(&forces_a[la], &forces_b[lb]));
            max_pose_delta = max_pose_delta.max(max_error(
                &poses_a[7 * la..7 * la + 7],
                &poses_b[7 * lb..7 * lb + 7],
            ));
            assert!(max_load_delta < 1e-8 && max_pose_delta < 1e-10);
            let a_floor = a.take_foot_floor(la);
            let b_floor = b.take_foot_floor(lb);
            assert_eq!(a_floor, b_floor);
            slide_m += b_floor.slide_m;
            load_time += b_floor.loaded_s;
            if forces_b[lb][2] > LOADED * candidate.mass * G {
                mask |= 1 << i;
            }
        }
        if matches!(mask, 1 | 2)
            && candidate.telemetry.stance.iter().filter(|&&on| on).count() == 1
            && candidate.telemetry.stance[(mask == 2) as usize]
        {
            support_seen |= mask;
        }
        if prior.is_some_and(|previous| previous != mask) {
            switches += 1;
        }
        prior = Some(mask);
    }
    assert_eq!(support_seen, 3, "both feet must exchange support");
    assert!(switches > 0 && load_time > 0. && slide_m.is_finite());
    assert!(count > 0 && active_fallbacks > 0);
    assert_eq!(count + fallback_ticks.len(), 600);
    assert_eq!(new_violations, 0);
    assert_eq!(candidate_infeasible, full_infeasible);
    assert!(peak_power > 0. && peak_effort > 0.);
    // A single noisy aggregate win is insufficient to recommend a reduced
    // path. A win must persist across controller blocks on each body.
    let faster = blocks.iter().filter(|t| t[1] < t[0]).count();
    let decision = if controller_ns[1] < controller_ns[0] && faster >= 11 {
        "candidate-only"
    } else {
        "retain-full"
    };
    println!(
        "body={name} yaw={yaw} urdf={urdf} hulls={hulls} controller={controller} kernel={kernel} start_s={t0} full_end_s={} candidate_end_s={} dt_s={CONTROL_DT} max_force_delta_n={max_load_delta} max_pose_delta={max_pose_delta}",
        a.time(),
        b.time()
    );
    println!(
        "body={name} yaw={yaw} frame_eighth_turns={frame_turn} program={digests:?} generated={count}/600 fallback_ticks={fallback_ticks:?} changes={switches} torque_samples={torque_count} max_delta_nm={max_tau_delta} peak_effort_fraction={peak_effort} peak_joint_power_w={peak_power} slip_m={slide_m} infeasible_full={full_infeasible} infeasible_candidate={candidate_infeasible} peak_primal={max_primal} realized_over_limit={violations} new_violations={new_violations} full_ns={} candidate_ns={} faster_blocks={faster}/12 decision={decision}",
        controller_ns[0], controller_ns[1]
    );
    digests
}

#[test]
fn one_compiled_readout_serves_g1_and_optimus_across_support_and_diagonal_turns() {
    let mut shared = BTreeMap::new();
    for yaw in [0., FRAC_PI_4] {
        let g1 = paired("g1", yaw);
        let optimus = paired("optimus", yaw);
        let mut common = 0;
        for (n, hash) in g1 {
            if let Some(other) = optimus.get(&n) {
                assert_eq!(hash, *other);
                if let Some(old) = shared.insert(n, hash) {
                    assert_eq!(old, hash);
                }
                common += 1;
            }
        }
        assert!(common > 0, "no common program executed on both bodies");
    }
}
