#![deny(unsafe_code)]

//! Analytic fixture tests and negative controls for late Frontier sensor models
//! (`N20a-29`, `WP-74`, §20.6, §20.7, §19.3.1):
//! - Event camera step-edge fixture (`event-camera`)
//! - Retroreflector saturation and bloom fixture (`retro-bloom`)
//! - Optical-volume single-scattering backscatter fixture (`volume-backscatter`)

use frob_conformance::pilots::PilotStatus;
use frob_conformance::pilots::frontier_sensors::{
    BackscatterMode, BackscatterSlabFixture, EventCameraDecisionInput, EventCameraMode,
    EventPolarity, EventStepFixture, FRONTIER_SENSOR_COST_LIMIT, FrontierSensorModel,
    FrontierSensorVerdict, NOT_DUE_REASON, RetroBloomDecisionInput, RetroBloomFixture,
    VolumeBackscatterDecisionInput, backscatter_gate_strength, backscatter_wall_return,
    bloom_angular_radius_rad, bloom_saturation_threshold_range_m, decide_event_camera,
    decide_retro_bloom, decide_volume_backscatter, event_count_per_pixel,
    first_false_near_return_m, retro_is_saturated, retro_return_strength, simulate_event_step_edge,
};

/// Planted defect selected by the e2e script's `--verify-plants` run (`FROB_PILOT_PLANT`). The
/// named mutant then replaces the honest model in the truth checks below, which must fail.
fn planted(name: &str) -> bool {
    std::env::var("FROB_PILOT_PLANT").is_ok_and(|plant| plant == name)
}

#[test]
fn event_count_step_edge() {
    let mode = if planted("one-event-per-crossing") {
        EventCameraMode::OneEventPerCrossing
    } else {
        EventCameraMode::Honest
    };
    // Plan worked point: rho = 4, C = 0.2 -> ln(4) = 1.38629..., floor(1.38629/0.2) = 6 per pixel.
    let n_rho4 = event_count_per_pixel(4.0, 0.2, mode);
    assert_eq!(n_rho4, 6);

    // Over 100 pixels -> 600 events total.
    let fixture = EventStepFixture::default();
    let stream = simulate_event_step_edge(&fixture, mode);
    assert_eq!(stream.len(), 600);

    // Below threshold: rho = 1.2 -> ln(1.2) = 0.18232... < 0.2 -> 0 events.
    let n_rho12 = event_count_per_pixel(1.2, 0.2, mode);
    assert_eq!(n_rho12, 0);

    // Negative control: one-event-per-crossing ignores contrast threshold and must disagree.
    let mutant_rho4 = event_count_per_pixel(4.0, 0.2, EventCameraMode::OneEventPerCrossing);
    let mutant_rho12 = event_count_per_pixel(1.2, 0.2, EventCameraMode::OneEventPerCrossing);
    assert_ne!(
        mutant_rho4, n_rho4,
        "one-event-per-crossing mutant must fail rho=4 count"
    );
    assert_ne!(
        mutant_rho12, n_rho12,
        "one-event-per-crossing mutant must fail rho=1.2 count"
    );
}

#[test]
fn event_times_in_pixel_order() {
    let fixture = EventStepFixture {
        rho: 4.0,
        contrast_threshold: 0.2,
        row_pixels: 100,
        speed_px_per_s: 50.0,
    };
    let stream = simulate_event_step_edge(&fixture, EventCameraMode::Honest);
    assert_eq!(stream.len(), 600);
    for (idx, ev) in stream.iter().enumerate() {
        let expected_pixel = idx / 6;
        let expected_t = (expected_pixel as f64) / fixture.speed_px_per_s;
        assert_eq!(ev.pixel, expected_pixel);
        assert!(
            (ev.time_s - expected_t).abs() < 1.0e-12,
            "pixel {expected_pixel}: expected t={expected_t}, got {}",
            ev.time_s
        );
        if idx > 0 {
            assert!(ev.pixel >= stream[idx - 1].pixel);
            assert!(ev.time_s >= stream[idx - 1].time_s);
        }
    }
}

#[test]
fn event_polarity() {
    let bright = EventStepFixture {
        rho: 4.0,
        contrast_threshold: 0.2,
        row_pixels: 10,
        speed_px_per_s: 20.0,
    };
    let dark = EventStepFixture {
        rho: 0.25,
        contrast_threshold: 0.2,
        row_pixels: 10,
        speed_px_per_s: 20.0,
    };
    let bright_events = simulate_event_step_edge(&bright, EventCameraMode::Honest);
    let dark_events = simulate_event_step_edge(&dark, EventCameraMode::Honest);
    assert_eq!(bright_events.len(), 60);
    assert_eq!(dark_events.len(), 60);
    assert!(
        bright_events
            .iter()
            .all(|e| e.polarity == EventPolarity::Positive)
    );
    assert!(
        dark_events
            .iter()
            .all(|e| e.polarity == EventPolarity::Negative)
    );
}

#[test]
fn backscatter_first_gate() {
    let fixture = BackscatterSlabFixture::default();
    let s_b0 = backscatter_gate_strength(&fixture, 1.0, BackscatterMode::TwoWayExtinction);
    assert!(
        (s_b0 - 0.10).abs() < 1.0e-12,
        "expected S_b(1.0 m) = 0.10, got {s_b0}"
    );
    assert!(s_b0 >= fixture.s_min);
    let false_return = first_false_near_return_m(&fixture, BackscatterMode::TwoWayExtinction);
    assert_eq!(false_return, Some(1.0));

    // Check two-way wall attenuation over L = 2 m: exp(-2 * 2 * 2) = exp(-8).
    let wall = backscatter_wall_return(&fixture, 1.0, BackscatterMode::TwoWayExtinction);
    assert!((wall - (-8.0_f64).exp()).abs() < 1.0e-12);
}

#[test]
fn backscatter_decay() {
    let fixture = BackscatterSlabFixture::default();
    let s = fixture.slab_entry_s0_m + 0.5;
    let two_way = if planted("one-way-extinction") {
        BackscatterMode::OneWayExtinction
    } else {
        BackscatterMode::TwoWayExtinction
    };
    let s_b_two_way = backscatter_gate_strength(&fixture, s, two_way);
    let expected_two_way = 0.10 * (-2.0_f64).exp() * (1.0 / 1.5_f64).powi(2);
    assert!((s_b_two_way - expected_two_way).abs() < 1.0e-12);
    assert!(
        (s_b_two_way - 0.0060).abs() < 2.0e-4,
        "expected ~0.0060, got {s_b_two_way}"
    );
    assert!(s_b_two_way < fixture.s_min);

    // Negative control: one-way extinction gives 0.10 * exp(-1) * (1/1.5)^2 = 0.01635... (~0.0164),
    // which is > 2.7x higher than two-way extinction and must fail the two-way tolerance.
    let s_b_one_way = backscatter_gate_strength(&fixture, s, BackscatterMode::OneWayExtinction);
    let expected_one_way = 0.10 * (-1.0_f64).exp() * (1.0 / 1.5_f64).powi(2);
    assert!((s_b_one_way - expected_one_way).abs() < 1.0e-12);
    assert!(
        (s_b_one_way - 0.0164).abs() < 1.0e-4,
        "expected one-way mutant ~0.0164, got {s_b_one_way}"
    );
    assert!(
        (s_b_one_way - expected_two_way).abs() > 0.01,
        "one-way-extinction mutant must cleanly fail backscatter_decay"
    );
}

#[test]
fn backscatter_below_threshold_case() {
    let fixture = BackscatterSlabFixture {
        albedo_omega: 0.1,
        ..BackscatterSlabFixture::default()
    };
    let s_b0 = backscatter_gate_strength(&fixture, 1.0, BackscatterMode::TwoWayExtinction);
    assert!(
        (s_b0 - 0.02).abs() < 1.0e-12,
        "expected S_b = 0.02 at omega = 0.1, got {s_b0}"
    );
    assert!(s_b0 < fixture.s_min);
    assert_eq!(
        first_false_near_return_m(&fixture, BackscatterMode::TwoWayExtinction),
        None
    );
}

#[test]
fn bloom_threshold_range() {
    let fixture = RetroBloomFixture::default();
    let d_sat = bloom_saturation_threshold_range_m(&fixture);
    let expected = 5.0_f64.sqrt();
    assert!(
        (d_sat - expected).abs() < 1.0e-12,
        "expected sqrt(5) = 2.2360679775 m, got {d_sat}"
    );
    assert!((d_sat - 2.236).abs() < 1.0e-3);

    // Strictly saturates for d < sqrt(5) and remains Solid for d >= sqrt(5).
    assert!(retro_is_saturated(&fixture, 2.20));
    assert!(retro_return_strength(&fixture, 2.20) > fixture.s_sat);
    assert!(bloom_angular_radius_rad(&fixture, 2.20) > 0.0);

    assert!(!retro_is_saturated(&fixture, 2.25));
    assert!(retro_return_strength(&fixture, 2.25) < fixture.s_sat);
    assert_eq!(bloom_angular_radius_rad(&fixture, 2.25), 0.0);
}

#[test]
fn falsifier_rule_tables() {
    // 1. Event camera
    assert_eq!(
        decide_event_camera(&EventCameraDecisionInput {
            registering_task: Some("TASK-HIGH-SPEED-GRASP".to_owned()),
            event_edge_error_px: 0.3,
            frame_interp_error_px: 2.5,
            added_cost_fraction: 0.20,
        }),
        FrontierSensorVerdict::FalsifierRejected
    );
    assert!(matches!(
        decide_event_camera(&EventCameraDecisionInput {
            registering_task: Some("TASK-HIGH-SPEED-GRASP".to_owned()),
            event_edge_error_px: 2.5,
            frame_interp_error_px: 2.5,
            added_cost_fraction: 0.10,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));
    assert!(matches!(
        decide_event_camera(&EventCameraDecisionInput {
            registering_task: Some("TASK-HIGH-SPEED-GRASP".to_owned()),
            event_edge_error_px: 0.1,
            frame_interp_error_px: 2.5,
            added_cost_fraction: FRONTIER_SENSOR_COST_LIMIT + 0.01,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));

    // 2. Retroreflector bloom
    assert_eq!(
        decide_retro_bloom(&RetroBloomDecisionInput {
            registering_task: Some("TASK-WAREHOUSE-VEST".to_owned()),
            has_measured_or_datasheet_card: true,
            max_bloom_radius_rad: 0.015,
            beam_spacing_rad: 0.005,
            added_cost_fraction: 0.12,
        }),
        FrontierSensorVerdict::FalsifierRejected
    );
    assert!(matches!(
        decide_retro_bloom(&RetroBloomDecisionInput {
            registering_task: Some("TASK-WAREHOUSE-VEST".to_owned()),
            has_measured_or_datasheet_card: false,
            max_bloom_radius_rad: 0.015,
            beam_spacing_rad: 0.005,
            added_cost_fraction: 0.12,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));
    assert!(matches!(
        decide_retro_bloom(&RetroBloomDecisionInput {
            registering_task: Some("TASK-WAREHOUSE-VEST".to_owned()),
            has_measured_or_datasheet_card: true,
            max_bloom_radius_rad: 0.004,
            beam_spacing_rad: 0.005,
            added_cost_fraction: 0.12,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));
    assert!(matches!(
        decide_retro_bloom(&RetroBloomDecisionInput {
            registering_task: Some("TASK-WAREHOUSE-VEST".to_owned()),
            has_measured_or_datasheet_card: true,
            max_bloom_radius_rad: 0.015,
            beam_spacing_rad: 0.005,
            added_cost_fraction: 0.30,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));

    // 3. Volume backscatter
    assert_eq!(
        decide_volume_backscatter(&VolumeBackscatterDecisionInput {
            registering_task: Some("TASK-STEAM-KITCHEN".to_owned()),
            max_gate_return: 0.10,
            s_min: 0.05,
            added_cost_fraction: 0.18,
        }),
        FrontierSensorVerdict::FalsifierRejected
    );
    assert!(matches!(
        decide_volume_backscatter(&VolumeBackscatterDecisionInput {
            registering_task: Some("TASK-STEAM-KITCHEN".to_owned()),
            max_gate_return: 0.02,
            s_min: 0.05,
            added_cost_fraction: 0.18,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));
    assert!(matches!(
        decide_volume_backscatter(&VolumeBackscatterDecisionInput {
            registering_task: Some("TASK-STEAM-KITCHEN".to_owned()),
            max_gate_return: 0.10,
            s_min: 0.05,
            added_cost_fraction: 0.26,
        }),
        FrontierSensorVerdict::FalsifierHolds { .. }
    ));
}

#[test]
fn not_due_record() {
    let ev = decide_event_camera(&EventCameraDecisionInput {
        registering_task: None,
        event_edge_error_px: 0.01,
        frame_interp_error_px: 10.0,
        added_cost_fraction: 0.01,
    });
    let bloom = decide_retro_bloom(&RetroBloomDecisionInput {
        registering_task: None,
        has_measured_or_datasheet_card: true,
        max_bloom_radius_rad: 0.10,
        beam_spacing_rad: 0.005,
        added_cost_fraction: 0.01,
    });
    let bs = decide_volume_backscatter(&VolumeBackscatterDecisionInput {
        registering_task: None,
        max_gate_return: 0.20,
        s_min: 0.05,
        added_cost_fraction: 0.01,
    });

    for (model, verdict) in [
        (FrontierSensorModel::EventCamera, ev),
        (FrontierSensorModel::RetroBloom, bloom),
        (FrontierSensorModel::VolumeBackscatter, bs),
    ] {
        assert_eq!(
            verdict,
            FrontierSensorVerdict::Withdrawn {
                reason: NOT_DUE_REASON,
            },
            "model {} with no registered task must be withdrawn with exact reason",
            model.slug()
        );
        assert_eq!(verdict.pilot_status(), PilotStatus::Withdrawn);
        assert!(!model.mask_only_fallback().is_empty());
        assert!(model.protocol_path().starts_with("docs/pilots/sense-"));
    }

    // Emit measured closed-form summary for `scripts/e2e/pilot_frontier_sensors.sh` under `--nocapture`.
    let ev_stream = simulate_event_step_edge(&EventStepFixture::default(), EventCameraMode::Honest);
    let bs = BackscatterSlabFixture::default();
    let sb0 = backscatter_gate_strength(&bs, 1.0, BackscatterMode::TwoWayExtinction);
    let sb05 = backscatter_gate_strength(&bs, 1.5, BackscatterMode::TwoWayExtinction);
    let d_sat = bloom_saturation_threshold_range_m(&RetroBloomFixture::default());
    #[allow(clippy::print_stdout)]
    {
        println!(
            "FRONTIER_SENSORS_METRICS {{\"events_per_pixel\":{},\"row_events\":{},\"sb_first_gate\":{:.6},\"sb_decay_0p5m\":{:.6},\"bloom_d_sat_m\":{:.6},\"cost_limit\":{:.2}}}",
            event_count_per_pixel(4.0, 0.2, EventCameraMode::Honest),
            ev_stream.len(),
            sb0,
            sb05,
            d_sat,
            FRONTIER_SENSOR_COST_LIMIT,
        );
    }
}
