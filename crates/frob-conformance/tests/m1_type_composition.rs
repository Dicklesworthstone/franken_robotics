#![forbid(unsafe_code)]

//! M1 type-composition checks (`RCB-07`, `RCB-T07`, `RCB-05B`, `RCB-07E`). Each test calls the
//! crates' public types on hand-made inputs to show that they compose; none of them simulates a
//! robot or runs a control loop, and none produces evidence for a design. The threshold-cart
//! comparison on contact physics is `frob eval compare --task sill-crossing` (RC2-02).
//!
//! 1. **Threshold cart 60 mm vs 75 mm, static arithmetic**: Astra §4.4's mechanics (`40 N`,
//!    `36.0 mm` arm, `0.750` push/load vs `32 N`, `40.694 mm` arm, `0.6459` push/load), the
//!    8-stage `design check` (< 2.0 s), the betting e-process fed a constant, and the `N34-07`
//!    doorway refusing a `Tested` scorecard built from hand-typed outcomes (RC2-06).
//! 2. **Three offline `.frobcert` proof bundles (`GATE-LEMMA-00` / `GATE-LEMMA-04`)**:
//!    Emits and independently verifies all 3 distinct standalone bundle families through
//!    zero-dependency `frob-cert` (`lp-farkas` threshold-cart refutation, `finite-game`
//!    three-tick docking per `registries/milestones.toml` M1 `exit_observable`, and
//!    `rational-ldlt` exact-rational SOS Gram PSD certificate) plus negative controls
//!    (1-byte tamper, late docking packet, negative SOS pivot).
//! 3. **Quadruped-12dof (`NS-01`) component calls + Spark `NC-0414`/`NC-0419` fixture check**:
//!    a two-link Featherstone ABA + Discrete Noether RK4 audit (`< 1e-9` relative residual),
//!    one 3D Lorentz-cone Coulomb SOCP solve, `SE_2(3)` Right-Invariant EKF steps, the Layer-5
//!    SOS/CBF projection guard on a stance controller fed zero joint states (its output drives
//!    no body), and both `fixtures/spark/nc_0414_prelude_contraction_on.toml` and
//!    `fixtures/spark/nc_0419_unanchored_1km_drift.toml`.

use std::fs;
use std::path::PathBuf;
use std::time::Instant;

use frob_actuate::envelope::MotorEnvelope;
use frob_analyze::{DesignCheckInput, run_design_check_8_stage};
use frob_arena::VerdictKind;
use frob_arena::metrics::EpisodeOutcome;
use frob_arena::registry::SplitPartition;
use frob_arena::runner::{
    DoorwayRefusalCode, RecordedEpisode, RecordedScorecard, RunId, RunSource, RunSourceError,
    StoredEpisodeRecord, StoredRunRecord, WorldAddress, issue_tested_scorecard_claim,
};
use frob_arena::scorecard::Scorecard;
use frob_arena::study::eprocess_mlmc::{EProcessVerdict, OnsBettingEProcess};
use frob_cert::{Verdict, audit_bytes, audit_bytes_with_query, limits::COMPILED_LIMITS};
use frob_contact::{ContactProblem, solve_lorentz_socp};
use frob_control::{QuadrupedStanceController, RightInvariantEkf, Se23State};
use frob_core::evidence::{DetClass, EvidenceClass, FlagSet, TierMeet};
use frob_core::id::hash_blob;
use frob_core::proof::{OrderedPorts, PortId, Ratio};
use frob_core::qty::{Current, Energy, Resistance, TorqueConstant, Voltage};
use frob_dyn::{
    PlanarLink, SerialRevoluteChain, evaluate_threshold_cart_climb, integrate_chain_rk4_noether,
};
use frob_lemma::bundle::docking::{
    DockingBundleInput, DockingContext, DockingGame, ThresholdPolicy, write_docking_bundle,
};
use frob_lemma::bundle::mission::{
    FarkasBundleInput, FarkasContext, FarkasRhs, ForceAuthority, write_farkas_bundle,
};
use frob_lemma::bundle::sos::{SosGramInput, write_sos_gram_bundle};
use frob_lemma::issue::{AuditorAcceptAttestation, issue_certified_proof_claim};
use frob_mission::exact::{FarkasSearchOutcome, search_exact_farkas_1d};
use frob_shield::{
    FenergyRecord, SosBarrierRuntime, SosCbfTickAction, WassersteinDroBudget,
    evaluate_sos_cbf_tick, synthesize_dsos_barrier,
};

fn workspace_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("crates/")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn cart_motor() -> MotorEnvelope {
    MotorEnvelope {
        torque_constant: TorqueConstant::new(0.25),
        phase_resistance: Resistance::new(0.4),
        max_bus_voltage: Voltage::new(24.0),
        max_phase_current: Current::new(15.0),
    }
}

#[test]
fn threshold_cart_60mm_vs_75mm_either_design_can_lose_and_8_stage_design_check() {
    // Astra §4.4 exact mechanics at 2.4 N*m total front-axle torque (1.2 N*m/shaft), 12 mm lip:
    // - 60 mm wheel: 40.0 N tread push, 36.0 mm lever arm, 0.750 push/load ratio
    // - 75 mm wheel: 32.0 N tread push, 40.694 mm lever arm, 0.6459 push/load ratio (plan KA-605 and KA-606:
    //   x = sqrt(2rh - h^2) = sqrt(0.001656) m, and x / (r - h))
    let c60_high_load = evaluate_threshold_cart_climb(0.060, 0.012, 2.4, 50.0, 0.85);
    let c75_high_load = evaluate_threshold_cart_climb(0.075, 0.012, 2.4, 50.0, 0.85);

    assert!((c60_high_load.tread_push_n - 40.0).abs() < 1.0e-9);
    assert!((c60_high_load.lever_arm_m - 0.036).abs() < 1.0e-9);
    assert!((c60_high_load.push_over_load_ratio - 0.750).abs() < 1.0e-9);

    assert!((c75_high_load.tread_push_n - 32.0).abs() < 1.0e-9);
    assert!((c75_high_load.lever_arm_m - 0.040_693_979_898_751_606).abs() < 1.0e-9);
    assert!((c75_high_load.push_over_load_ratio - 0.645_936_188_869_073_1).abs() < 1.0e-9);

    // Regime A (high front-axle load = 50 N, high grip mu = 0.85): 60 mm wins, 75 mm stalls on torque.
    assert!(
        c60_high_load.climbs,
        "60 mm must climb in torque-limited regime"
    );
    assert!(!c75_high_load.torque_sufficient);
    assert!(
        !c75_high_load.climbs,
        "75 mm must lose in torque-limited regime"
    );

    // Regime B (moderate load = 40 N, lower grip mu = 0.70): 75 mm wins, 60 mm slips on grip.
    let c60_low_grip = evaluate_threshold_cart_climb(0.060, 0.012, 2.4, 40.0, 0.70);
    let c75_low_grip = evaluate_threshold_cart_climb(0.075, 0.012, 2.4, 40.0, 0.70);
    assert!(!c60_low_grip.grip_sufficient);
    assert!(
        !c60_low_grip.climbs,
        "60 mm must lose in grip-limited regime"
    );
    assert!(
        c75_low_grip.climbs,
        "75 mm must climb in grip-limited regime"
    );

    // 8-stage `design check` on both cart variants completes well below the 2.0 s M1 p95 gate.
    for (name, r_mm, load_n, mu, expect_pass) in [
        ("threshold-cart-60", 60, 50.0, 0.85, true),
        ("threshold-cart-75", 75, 40.0, 0.70, true),
    ] {
        let fbot = format!(
            "name = \"{name}\"\nfamily = \"wheeled-cart\"\nwheel_radius = {r_mm} mm\nchassis_mass = 8.5 kg\naxle_torque = 2.4 N*m\n"
        );
        let t0 = Instant::now();
        let report = run_design_check_8_stage(&DesignCheckInput {
            fbot_source: fbot,
            motor: cart_motor(),
            lip_height_m: 0.012,
            front_axle_load_n: load_n,
            mu,
            max_torque_budget_nm: 4.0,
            reachable_samples: vec![[0.0, 0.0], [0.06, 0.0], [0.0, 0.06]],
            rips_radius: 0.15,
        });
        let elapsed_ms = t0.elapsed().as_millis();
        assert_eq!(report.stages.len(), 8);
        assert_eq!(report.overall_pass, expect_pass);
        assert!(
            elapsed_ms < 2000,
            "8-stage design check exceeded 2000 ms budget: {elapsed_ms} ms"
        );
    }

    // The ONS betting e-process rejects on a constant 0.95 stream. No two designs are compared here.
    let mut eproc = OnsBettingEProcess::new(0.05, 0.5).expect("eproc");
    let mut rejected = false;
    for _ in 0..32 {
        if eproc.update(0.95) == Some(EProcessVerdict::RejectedNull) {
            rejected = true;
            break;
        }
    }
    assert!(
        rejected,
        "CRN e-process must reject null under 0.95 paired advantage"
    );

    let outcomes = [
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(2.5),
            time_to_verdict_s: 0.42,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Pass,
            margin: Some(2.1),
            time_to_verdict_s: 0.45,
            censored: false,
        },
        EpisodeOutcome {
            verdict: VerdictKind::Infeasible,
            margin: None,
            time_to_verdict_s: 0.01,
            censored: false,
        },
    ];
    let scorecard = Scorecard::build(
        "m1-threshold-cart-60-vs-75",
        &[(
            "lip-12mm-high-load",
            SplitPartition::ConfirmHeldOut,
            &outcomes,
        )],
        false,
    );
    assert_eq!(scorecard.total_episodes, 3);
    assert_eq!(scorecard.total_infeasible, 1);
    assert!(!scorecard.authorization.execution_authorized.as_bool());

    // RC2-06: hand-typed outcomes without recorded ledger runs cannot obtain a Tested claim.
    struct EmptyRunSource;
    impl RunSource for EmptyRunSource {
        fn lookup_run(&self, _: &RunId) -> Result<Option<StoredRunRecord>, RunSourceError> {
            Ok(None)
        }
        fn lookup_episode(
            &self,
            _: &RunId,
            _: WorldAddress,
        ) -> Result<Option<StoredEpisodeRecord>, RunSourceError> {
            Ok(None)
        }
    }

    let unrecorded_run = RunId::new("r:unrecorded-hand-typed-cart").expect("run id");
    let recorded_episodes: Vec<RecordedEpisode> = outcomes
        .iter()
        .enumerate()
        .map(|(idx, &outcome)| RecordedEpisode {
            run: unrecorded_run.clone(),
            world: WorldAddress::recorded(1, idx as u32, 0),
            trace_digest: hash_blob(format!("invented-cart-trace-{idx}").as_bytes()),
            outcome,
        })
        .collect();
    let recorded = RecordedScorecard::build(
        "m1-threshold-cart-60-vs-75",
        "threshold-cart-60",
        "c:invented-controller",
        &[(
            "lip-12mm-high-load",
            SplitPartition::ConfirmHeldOut,
            &recorded_episodes,
        )],
        false,
    );
    let refusal = issue_tested_scorecard_claim(
        recorded,
        &EmptyRunSource,
        None,
        TierMeet::Static,
        DetClass::D1CrossBackend,
        FlagSet::new(),
    )
    .expect_err("hand-typed outcomes without ledger runs must be refused");
    assert_eq!(refusal.code, DoorwayRefusalCode::MissingRun);
    assert_eq!(refusal.task_name, "lip-12mm-high-load");
    assert_eq!(refusal.row_index, 0);
    assert_eq!(
        refusal.run_id.as_deref(),
        Some("r:unrecorded-hand-typed-cart")
    );
}

#[test]
fn three_offline_frobcert_bundles_verified_by_zero_dep_frob_cert_with_tamper_controls() {
    // Bundle 1: Threshold Cart infeasible under-torqued Farkas refutation (`lp-farkas`)
    let a_col = [Ratio::new(1, 1).expect("1"), Ratio::new(-1, 1).expect("-1")];
    let b = [
        Ratio::new(32, 1).expect("32"),
        Ratio::new(-38, 1).expect("-38"),
    ];
    let cert_y = match search_exact_farkas_1d(&a_col, &b, 16) {
        FarkasSearchOutcome::Refuted(w) => w.dual_y[0],
        other => panic!("expected strict Farkas refutation, got {other:?}"),
    };
    let ports = OrderedPorts::new(vec![PortId::new("wheel.front_tread").expect("port")])
        .expect("ordered ports");
    let farkas_written = write_farkas_bundle(&FarkasBundleInput {
        context: FarkasContext {
            model: "m:threshold-cart-75mm-underpowered".to_owned(),
            ports,
            authority: ForceAuthority::IndependentNormalForce,
            class: EvidenceClass::Certified,
        },
        matrix: vec![vec![Ratio::new(1, 1).expect("1")]],
        capacities_newton: vec![Ratio::new(32, 1).expect("32")],
        force_floors_newton: vec![Ratio::new(0, 1).expect("0")],
        multipliers: vec![cert_y],
        rhs: FarkasRhs::Fixed {
            rhs_newton: vec![Ratio::new(38, 1).expect("38")],
        },
    })
    .expect("write_farkas_bundle");

    // Bundle 2: Three-tick docking finite-game bundle (`finite-game`, M1 exit_observable)
    // Exact two-gain policy for gains [1, 2], bound = 3/4, epsilon = 1/4, arrival = 1:
    // probe = (3/4 + 1/2)/2 = 5/8, threshold = 5/8 + 1/4 = 7/8,
    // reading_le = [1 - 5/4, 5/8 - 1] = [-1/4, -3/8], reading_gt = [1/2 - 5/4, 5/8 - 1/2] = [-3/4, 1/8].
    let docking_policy = ThresholdPolicy {
        probe: Ratio::new(5, 8).expect("5/8"),
        threshold: Ratio::new(7, 8).expect("7/8"),
        without_packet: [Ratio::zero(), Ratio::zero()],
        reading_le: [
            Ratio::new(-1, 4).expect("-1/4"),
            Ratio::new(-3, 8).expect("-3/8"),
        ],
        reading_gt: [
            Ratio::new(-3, 4).expect("-3/4"),
            Ratio::new(1, 8).expect("1/8"),
        ],
    };
    let docking_written = write_docking_bundle(&DockingBundleInput {
        context: DockingContext {
            model: "docking:three-unit-ticks-two-fixed-gains".to_owned(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: Ratio::new(3, 4).expect("3/4"),
            reading_error: Ratio::new(1, 4).expect("1/4"),
            packet_arrival_time: Ratio::one(),
        },
        policy: docking_policy.clone(),
    })
    .expect("write_docking_bundle");

    // Bundle 3: Exact-rational SOS Gram PSD bundle (`rational-ldlt`, RCB-15 / GATE-LEMMA-00)
    let sos_bytes = write_sos_gram_bundle(&SosGramInput {
        model: "m:quadruped-sos-cbf-gram".to_owned(),
        gram_matrix: vec![
            vec![
                Ratio::new(4, 1).expect("4"),
                Ratio::new(-1, 2).expect("-1/2"),
            ],
            vec![
                Ratio::new(-1, 2).expect("-1/2"),
                Ratio::new(3, 1).expect("3"),
            ],
        ],
    })
    .expect("write_sos_gram_bundle");

    // Independently verify all 3 bundles via zero-dependency `frob-cert` and record elapsed time
    let t0 = Instant::now();
    let r1 = audit_bytes_with_query(
        &farkas_written.bundle_bytes,
        Some(&farkas_written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    let r2 = audit_bytes_with_query(
        &docking_written.bundle_bytes,
        Some(&docking_written.query_bytes),
        COMPILED_LIMITS,
        false,
    );
    let r3 = audit_bytes(sos_bytes.as_bytes());
    let audit_ms = t0.elapsed().as_millis();

    assert_eq!(
        r1.verdict,
        Verdict::Accept,
        "Farkas bundle rejected: {r1:?}"
    );
    assert_eq!(r1.kind.as_deref(), Some("lp-farkas"));
    assert_eq!(
        r2.verdict,
        Verdict::Accept,
        "Docking bundle rejected: {r2:?}"
    );
    assert_eq!(r2.kind.as_deref(), Some("finite-game"));
    assert_eq!(
        r3.verdict,
        Verdict::Accept,
        "SOS Gram bundle rejected: {r3:?}"
    );
    assert_eq!(r3.kind.as_deref(), Some("rational-ldlt"));
    assert!(
        audit_ms < 250,
        "offline audit of 3 .frobcert bundles took {audit_ms} ms"
    );

    // Issue doorway Certified claim for the audited docking certificate
    let docking_att = AuditorAcceptAttestation {
        bundle_digest: docking_written.bundle_digest,
        query_digest: docking_written.query_digest,
        merkle_root: docking_written.merkle_root,
        auditor_version: frob_cert::AUDITOR_VERSION.to_owned(),
        equations_reviewed: false,
    };
    let certified = issue_certified_proof_claim(
        &docking_att,
        TierMeet::Static,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    assert_eq!(certified.claim.class(), EvidenceClass::Certified);
    assert!(!certified.authorization.execution_authorized.as_bool());

    // Negative control A: 1-byte tamper on docking bundle fails zero-dep audit
    let mut bad_docking = docking_written.bundle_bytes.clone();
    let mid = bad_docking.len() / 2;
    bad_docking[mid] ^= 0x01;
    assert!(
        audit_bytes_with_query(
            &bad_docking,
            Some(&docking_written.query_bytes),
            COMPILED_LIMITS,
            false,
        )
        .verdict
        .is_reject()
    );

    // Negative control B: late packet arrival (t = 2) on docking game fails zero-dep audit
    let late_docking = write_docking_bundle(&DockingBundleInput {
        context: DockingContext {
            model: "docking:late-packet-negative-control".to_owned(),
            class: EvidenceClass::Certified,
        },
        game: DockingGame {
            gains: vec![Ratio::one(), Ratio::from_int(2)],
            command_bound: Ratio::new(3, 4).expect("3/4"),
            reading_error: Ratio::new(1, 4).expect("1/4"),
            packet_arrival_time: Ratio::from_int(2),
        },
        policy: docking_policy,
    })
    .expect("write late docking candidate");
    assert!(
        audit_bytes_with_query(
            &late_docking.bundle_bytes,
            Some(&late_docking.query_bytes),
            COMPILED_LIMITS,
            false,
        )
        .verdict
        .is_reject()
    );

    // Negative control C: non-PSD negative pivot in SOS Gram fails zero-dep audit
    let bad_sos = write_sos_gram_bundle(&SosGramInput {
        model: "m:quadruped-sos-cbf-negative-pivot".to_owned(),
        gram_matrix: vec![
            vec![Ratio::new(4, 1).expect("4"), Ratio::zero()],
            vec![Ratio::zero(), Ratio::new(-1, 1).expect("-1")],
        ],
    })
    .expect("write bad sos candidate");
    let bad_sos_report = audit_bytes(bad_sos.as_bytes());
    assert!(
        matches!(
            &bad_sos_report.verdict,
            Verdict::Reject { rule, .. } if *rule == "rational-ldlt.check-failed"
        ),
        "non-PSD SOS Gram must fail the LDLT check itself: {:?}",
        bad_sos_report.verdict
    );
}

#[test]
fn quadruped_12dof_ns01_component_calls_noether_socp_iekf_shield_and_spark_fixtures() {
    // 1. Two-link planar leg chain integrated with Featherstone ABA + RK4 Noether audit (< 1e-9 rel)
    let leg_chain = SerialRevoluteChain {
        links: vec![
            PlanarLink {
                mass_kg: 1.2,
                inertia_com: 0.012,
                length_m: 0.22,
                com_x_m: 0.11,
                damping_nms: 0.04,
            },
            PlanarLink {
                mass_kg: 0.8,
                inertia_com: 0.008,
                length_m: 0.22,
                com_x_m: 0.11,
                damping_nms: 0.03,
            },
        ],
        gravity_mps2: 9.806_65,
    };
    let mut q = vec![0.35, -0.70];
    let mut qd = vec![0.10, -0.05];
    let tau = [1.5, -0.8];
    for _ in 0..20 {
        let (qn, qdn, ledger) =
            integrate_chain_rk4_noether(&leg_chain, &q, &qd, &tau, 0.0005).expect("rk4 noether");
        assert!(
            ledger.relative_residual.abs() < 1.0e-9,
            "Noether energy residual breached 1e-9: {:?}",
            ledger
        );
        q = qn;
        qd = qdn;
    }

    // 2. 3D Lorentz-cone Coulomb contact solve confirms Stronge passive friction dissipation
    let contact = solve_lorentz_socp(
        ContactProblem {
            v_free: [-0.6, 0.35, -0.15],
            delassus: [[1.2, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            mu: 0.8,
            restitution: 0.0,
        },
        64,
        1.0e-11,
    )
    .expect("lorentz SOCP");
    assert!(contact.residual < 1.0e-9);
    assert!(contact.friction_dissipation_j >= -1.0e-12);

    // 3. Quadruped-12dof SE2(3) IEKF + Layer-5 SOS/CBF guard + .fenergy First-Law closure
    let mut iekf = RightInvariantEkf::new(Se23State::default(), 11.345);
    let ctrl = QuadrupedStanceController::new(
        frob_control::PdGains { kp: 18.0, kd: 1.5 },
        frob_control::PdGains { kp: 18.0, kd: 1.5 },
        frob_control::PdGains { kp: 12.0, kd: 1.0 },
    );
    let gram = synthesize_dsos_barrier(
        &[Ratio::new(4, 1).expect("4"), Ratio::new(3, 1).expect("3")],
        &[(0, 1, Ratio::new(-1, 2).expect("-1/2"))],
    )
    .expect("dsos");
    let runtime = SosBarrierRuntime::compile_certified(&gram, 2.0).expect("sos runtime");
    let dro = WassersteinDroBudget {
        wasserstein_eps: 0.10,
        cvar_alpha: 0.95,
        loss_budget: 0.50,
        min_update_period_s: 1.0,
    };

    for tick in 0..25u64 {
        iekf.propagate_imu([0.0, 0.0, 0.0], [0.0, 0.0, 9.806_65], 0.001);
        let prop = ctrl.propose_stance(&[0.0; 12], &[0.0; 12], &[0.04; 12], tick);
        let u0 = prop.inner().torques_nm[0];
        let act = evaluate_sos_cbf_tick(&runtime, &dro, &[0.7, 0.2], 0.4, -0.4, 1.0, u0, 12.0);
        assert!(matches!(
            act,
            SosCbfTickAction::Nominal { .. } | SosCbfTickAction::CbfProjected { .. }
        ));
        let fe = FenergyRecord::from_balance(
            tick,
            Energy::new(0.15),
            Energy::new(0.05),
            Energy::new(0.25),
            Energy::new(0.05),
            0.4,
        );
        assert!(fe.closes_within(Energy::new(1.0e-12)));
    }

    // 4. Verify both Spark negative-control fixtures (NC-0414 & NC-0419) exist on disk
    let root = workspace_root();
    let nc414 = fs::read_to_string(root.join("fixtures/spark/nc_0414_prelude_contraction_on.toml"))
        .expect("NC-0414 fixture");
    assert!(nc414.contains("control_id = \"NC-0414\""));
    let nc419 = fs::read_to_string(root.join("fixtures/spark/nc_0419_unanchored_1km_drift.toml"))
        .expect("NC-0419 fixture");
    assert!(nc419.contains("control_id = \"NC-0419\""));
    assert!(nc419.contains("unanchored_origin_m = 1000.0"));
}
