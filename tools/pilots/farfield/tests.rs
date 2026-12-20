//! Unit tests and known-answer / negative-control checks for `PILOT-FARFIELD-01` (`N19c-33`).

use std::path::PathBuf;

use farfield_pilot::{
    CELLS_PER_TILE, ForkAction, GridSpec, PlantMode, SubstepEvents, TileEvent, ceiling_factor,
    dry_tile_digest, empty_event_digest, evaluate_claim_file, fork_cost, fork_factor,
    make_tile_key, oob_sentinel_digest, plane_cone_dirty_updates, row_cone_dirty_updates,
    run_controls, run_fork_both_arms, run_parent, threshold_dirty_fraction, tile_content_digest,
};

#[test]
fn cost_table() {
    let cases = [
        (0.95, 0.02, 0.01, 0.079_f64, 12.7_f64),
        (0.95, 0.0421, 0.01, 0.099_995_f64, 10.0_f64),
        (0.90, 0.02, 0.01, 0.128_f64, 7.8_f64),
        (0.20, 0.00, 0.01, 0.810_f64, 1.23_f64),
    ];
    for (a, d, b, exp_cost, exp_factor) in cases {
        let c = fork_cost(a, d, b);
        let f = fork_factor(a, d, b);
        assert!(
            (c - exp_cost).abs() < 1.0e-12,
            "cost({a}, {d}, {b}) = {c}, expected {exp_cost}"
        );
        let tol = if (exp_factor - 1.23).abs() < 1e-6 {
            0.01
        } else {
            0.05
        };
        assert!(
            (f - exp_factor).abs() < tol,
            "factor({a}, {d}, {b}) = {f}, expected {exp_factor}"
        );
    }
}

#[test]
fn ceiling_values() {
    let f_020 = ceiling_factor(0.20, 0.01);
    let f_080 = ceiling_factor(0.80, 0.01);
    let f_095 = ceiling_factor(0.95, 0.01);
    assert!((f_020 - 1.0 / 0.81).abs() < 1.0e-12);
    assert!((f_020 - 1.23).abs() < 0.01);
    assert!((f_080 - 1.0 / 0.21).abs() < 1.0e-12);
    assert!((f_080 - 4.76).abs() < 0.01);
    assert!((f_095 - 1.0 / 0.06).abs() < 1.0e-12);
    assert!((f_095 - 16.7).abs() < 0.05);
}

#[test]
fn threshold_d() {
    let d = threshold_dirty_fraction(0.95, 0.01, 10.0);
    assert!((d - (0.04 / 0.95)).abs() < 1.0e-15);
    assert!((d - 0.0421).abs() < 1.0e-4);
}

#[test]
fn row_cone_count() {
    let dirty = row_cone_dirty_updates(20);
    assert_eq!(dirty, 210);
    let share_100 = (dirty as f64) / (100.0 * 20.0);
    let share_1000 = (dirty as f64) / (1_000.0 * 20.0);
    assert!((share_100 - 0.105).abs() < 1.0e-12);
    assert!((share_1000 - 0.0105).abs() < 1.0e-12);
}

#[test]
fn plane_cone_count() {
    let mut sum = 0u64;
    for k in 0u64..20 {
        let side = 2 * k + 1;
        sum += side * side;
    }
    let closed = plane_cone_dirty_updates(20);
    assert_eq!(sum, 10_660);
    assert_eq!(closed, 10_660);
    assert_eq!(closed, 20 * 39 * 41 / 3);
    let share = (closed as f64) / (10_000.0 * 20.0);
    assert!((share - 0.0533).abs() < 1.0e-12);
}

#[test]
fn null_fork_empty_dirty_set() {
    let spec = GridSpec {
        tiles_x: 16,
        tiles_y: 16,
        has_wall: true,
        wall_x_left: 7,
        doorway_y_start: 7,
        doorway_y_end: 9,
    };
    let mut initial = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    initial[spec.idx(4, 8)] = [400u32; CELLS_PER_TILE];
    let mut parent_events = Vec::with_capacity(8);
    for _ in 0..8 {
        let mut evs = SubstepEvents::new();
        evs.insert(
            spec.idx(4, 8),
            TileEvent {
                contact_active: true,
                vx: 1,
                vy: 0,
                deposit_quanta: 15,
                fixture_tag: 0,
            },
        );
        parent_events.push(evs);
    }
    let mut parent = run_parent(spec, initial, 2, 8, parent_events.clone(), PlantMode::None);
    let metrics = run_fork_both_arms(
        &mut parent,
        0,
        0,
        ForkAction::Stop,
        &parent_events,
        PlantMode::None,
        true,
    );
    assert_eq!(metrics.dirty_tile_updates, 0);
    assert_eq!(metrics.digest_mismatches, 0);
    assert_eq!(metrics.first_mismatch, None);
    assert!(metrics.substep_samples.iter().all(|s| s.dirty_tiles == 0));
}

#[test]
fn omitted_event_retains_first_difference_and_counts_later_tiles() {
    let spec = GridSpec {
        tiles_x: 12,
        tiles_y: 9,
        has_wall: false,
        wall_x_left: 0,
        doorway_y_start: 0,
        doorway_y_end: 0,
    };
    let initial = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    let mut events = vec![SubstepEvents::new(); 4];
    // The first step agrees. Deposit on two tiles in reverse row order.
    for (x, y) in [(2, 6), (7, 3)] {
        events[1].insert(
            spec.idx(x, y),
            TileEvent {
                contact_active: true,
                deposit_quanta: 50,
                ..TileEvent::default()
            },
        );
    }
    let mut reference = initial.clone();
    farfield_pilot::step_dense(spec, &initial, &mut reference, &events[1]);
    let mut parent = run_parent(
        spec,
        initial,
        0,
        events.len(),
        vec![SubstepEvents::new(); events.len()],
        PlantMode::KeyWithoutEvents,
    );
    let fork = run_fork_both_arms(
        &mut parent,
        17,
        0x5eed,
        ForkAction::Stop,
        &events,
        PlantMode::KeyWithoutEvents,
        true,
    );
    let diff = fork.first_mismatch.expect("stale dry tile after deposit");
    assert_eq!((diff.substep, diff.tile_x, diff.tile_y), (1, 7, 3));
    assert_eq!(diff.reuse, dry_tile_digest());
    assert_eq!(
        diff.no_reuse,
        tile_content_digest(&reference[spec.idx(7, 3)])
    );
    assert_ne!(diff.reuse, diff.no_reuse);
    assert_eq!(fork.digest_mismatches, 6);
    assert_eq!(fork.substep_samples.len(), events.len());
}

#[test]
fn content_equal_recompute_does_not_spread() {
    let spec = GridSpec {
        tiles_x: 16,
        tiles_y: 16,
        has_wall: true,
        wall_x_left: 7,
        doorway_y_start: 7,
        doorway_y_end: 9,
    };
    let initial = vec![[0u32; CELLS_PER_TILE]; spec.total_tiles()];
    let parent_events = vec![SubstepEvents::new(); 8];
    let mut fork_events = vec![SubstepEvents::new(); 8];
    // Event overlaps dry tile (5, 8) at substep 0 without depositing film (door/fixture motion).
    fork_events[0].insert(
        spec.idx(5, 8),
        TileEvent {
            contact_active: false,
            vx: 0,
            vy: 0,
            deposit_quanta: 0,
            fixture_tag: 7,
        },
    );
    let mut parent = run_parent(spec, initial, 0, 8, parent_events, PlantMode::None);
    let metrics = run_fork_both_arms(
        &mut parent,
        0,
        1,
        ForkAction::Stop,
        &fork_events,
        PlantMode::None,
        true,
    );
    // Tile (5, 8) recomputes at substep 0, stays dry (identical digest), and no neighbour's key changes!
    assert_eq!(metrics.substep_samples[0].dirty_tiles, 1);
    for s in &metrics.substep_samples[1..] {
        assert_eq!(
            s.dirty_tiles, 0,
            "content-equal recompute spread at substep {}",
            s.substep
        );
    }
    assert_eq!(metrics.digest_mismatches, 0);
}

#[test]
fn key_changes_with_stencil_neighbour() {
    let dry = dry_tile_digest();
    let ev = empty_event_digest();
    let oob = oob_sentinel_digest();

    let mut perturbed_tile = [0u32; CELLS_PER_TILE];
    perturbed_tile[17] = 1;
    let perturbed = tile_content_digest(&perturbed_tile);
    assert_ne!(dry, perturbed);

    let base_key = make_tile_key(0, &dry, &dry, &dry, &dry, &dry, &ev, PlantMode::None);
    // Changing any of the 4 stencil neighbours changes the key.
    let key_n = make_tile_key(0, &dry, &perturbed, &dry, &dry, &dry, &ev, PlantMode::None);
    let key_s = make_tile_key(0, &dry, &dry, &perturbed, &dry, &dry, &ev, PlantMode::None);
    let key_e = make_tile_key(0, &dry, &dry, &dry, &perturbed, &dry, &ev, PlantMode::None);
    let key_w = make_tile_key(0, &dry, &dry, &dry, &dry, &perturbed, &ev, PlantMode::None);
    assert_ne!(base_key, key_n);
    assert_ne!(base_key, key_s);
    assert_ne!(base_key, key_e);
    assert_ne!(base_key, key_w);

    // Changing a tile outside the stencil does not change a tile's own key.
    let spec = GridSpec {
        tiles_x: 16,
        tiles_y: 16,
        has_wall: false,
        wall_x_left: 7,
        doorway_y_start: 7,
        doorway_y_end: 9,
    };
    let mut digests_a = vec![dry; spec.total_tiles()];
    let mut digests_b = vec![dry; spec.total_tiles()];
    digests_b[spec.idx(12, 12)] = perturbed; // far outside stencil of (4, 4)
    let key_a = make_tile_key(
        0,
        &digests_a[spec.idx(4, 4)],
        &digests_a[spec.idx(4, 3)],
        &digests_a[spec.idx(4, 5)],
        &digests_a[spec.idx(5, 4)],
        &digests_a[spec.idx(3, 4)],
        &ev,
        PlantMode::None,
    );
    let key_b = make_tile_key(
        0,
        &digests_b[spec.idx(4, 4)],
        &digests_b[spec.idx(4, 3)],
        &digests_b[spec.idx(4, 5)],
        &digests_b[spec.idx(5, 4)],
        &digests_b[spec.idx(3, 4)],
        &ev,
        PlantMode::None,
    );
    assert_eq!(key_a, key_b);
    let _ = (&mut digests_a, oob);
}

#[test]
fn whole_world_claim_rejected_cxh_c() {
    let fixture_path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("fixtures/cxh-c.toml");
    let decision = evaluate_claim_file(&fixture_path).expect("evaluate cxh-c.toml");
    assert_eq!(decision.fixture_id, "CXH-C");
    assert!(
        !decision.accepted,
        "CXH-C whole-world claim must be rejected, got accepted: {}",
        decision.reason
    );
    assert!((decision.cost_floor - 0.81).abs() < 1.0e-12);
    assert!((decision.ceiling_factor - 1.23).abs() < 0.01);
    assert!(
        decision.reason.contains("a = 0.20") && decision.reason.contains("a >= 0.8"),
        "rejection reason must name a and the a >= 0.8 field-tile rule: {}",
        decision.reason
    );

    // Also confirm all three planted negative controls fire cleanly.
    let ctrl = run_controls(&fixture_path).expect("run negative controls");
    assert!(ctrl.all_ok, "expected all controls to pass: {ctrl:?}");
}
