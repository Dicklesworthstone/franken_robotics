//! N36-20. Synthetic declarations require no device or process.
use frob_core::envelope::*;
use frob_core::envelope_escrow::EnvelopeClass::{E0, E1, E2, E3};
use frob_core::refusal::RefusalCode;
use frob_core::registries::ComputeRegistries;
use frob_core::registry::refusals::RefusalRegistry;

const SCRATCH: &str = include_str!("../../../fixtures/envelope-guard/compute_envelope.toml");
const GATE: &str = "gate:GATE-SPARK-21";
const NOW: u64 = 1_800_000_000 * US_PER_SECOND;

fn demand(scope: &str, devices: u32, wall: u64) -> Demand {
    Demand {
        scope: scope.to_owned(),
        machine: "synthetic".to_owned(),
        devices: (0..devices).collect(),
        memory_bytes: 8 * GIB,
        cores: 8,
        wall_s_upper: wall,
    }
}

fn context(registries: &ComputeRegistries, consumed_us: u64) -> Admission<'_> {
    Admission {
        registries,
        consumed_us,
        started_us: NOW,
        id: "test-token".into(),
        job: "test-job".into(),
        request: None,
    }
}

#[test]
fn needed_class_cases() {
    let r = ComputeRegistries::new(Some(SCRATCH));
    let p = r.decision();
    for (scope, devices, minutes, used, class) in [
        ("adhoc", 1, 50, 0, Some(E0)),
        (GATE, 2, 90, 0, Some(E1)),
        ("adhoc", 1, 70, 0, Some(E1)),
        ("adhoc", 2, 90, 0, Some(E1)),
        ("adhoc", 1, 180, 0, None),
        ("campaign:study", 2, 60, 28, Some(E2)),
        ("pretrain:test", 2, 60, 298, Some(E3)),
        ("pretrain:test", 2, 60, 598, None),
    ] {
        assert_eq!(
            needed_class(&demand(scope, devices, minutes * 60), used * US_PER_HOUR, p),
            class
        );
    }
    let d = Demand {
        cores: 24,
        ..demand(GATE, 1, 1800)
    };
    assert_eq!(needed_class(&d, 0, p), Some(E1));
}

#[test]
fn upper_end_not_point() {
    let record = ComputeRegistries::new(None);
    let token = admit(demand("adhoc", 1, 3000), context(&record, 0)).unwrap();
    assert_eq!(token.permit().class_wall_s, 3600);
    for (d, field) in [
        (demand("adhoc", 2, 3000), "devices"),
        (demand("adhoc", 1, 4200), "wall"),
        (
            Demand {
                cores: 24,
                ..demand("adhoc", 1, 3000)
            },
            "cores",
        ),
        (
            Demand {
                memory_bytes: 20 * GIB,
                ..demand("adhoc", 1, 3000)
            },
            "memory",
        ),
        (
            Demand {
                memory_bytes: 16 * GIB + 1,
                ..demand("adhoc", 1, 3000)
            },
            "memory",
        ),
    ] {
        let r = admit(d, context(&record, 0)).unwrap_err();
        assert_eq!(r.code, RefusalCode::FrobRef761);
        assert!(r.observed.contains("needed=E1"));
        assert_eq!(r.pointer, field);
    }
}

#[test]
fn cumulative_limit_e1() {
    let r = ComputeRegistries::new(Some(SCRATCH));
    let used = 23 * US_PER_HOUR / 2;
    let hold = admit(demand(GATE, 2, 720), context(&r, used)).unwrap_err();
    assert_eq!(hold.detail.as_deref(), Some("scratch-approval"));
    let over = admit(demand(GATE, 2, 1800), context(&r, used)).unwrap_err();
    assert_eq!(over.pointer, "device_hours");
    assert!(over.required.contains("remaining_device_hours=0.5"));
    assert!(over.detail.is_none());
    let cap = 12 * US_PER_HOUR;
    assert!(
        admit(
            demand(GATE, 1, 1800),
            context(&r, cap - 1800 * US_PER_SECOND)
        )
        .is_ok()
    );
    assert_eq!(
        admit(
            demand(GATE, 1, 1800),
            context(&r, cap - 1800 * US_PER_SECOND + 1)
        )
        .unwrap_err()
        .pointer,
        "device_hours"
    );
    assert!(admit(demand("adhoc", 1, 3600), context(&r, cap)).is_ok());
}

#[test]
fn class_in_force_is_per_scope() {
    let r = ComputeRegistries::new(Some(SCRATCH));
    for (scope, class) in [
        (GATE, E1),
        ("campaign:study", E2),
        ("gate:GATE-SPARK-20", E0),
        ("gate:expired", E0),
        ("pretrain:test", E0),
        ("adhoc", E0),
    ] {
        assert_eq!(
            class_in_force(scope, r.decision(), "2026-12-19").class,
            class
        );
    }
    assert_eq!(class_in_force(GATE, r.decision(), "2025-12-31").class, E0);
    assert_eq!(class_in_force(GATE, r.decision(), "2026-02-29").class, E0);
    assert_eq!(
        class_in_force(
            GATE,
            ComputeRegistries::new(Some("bad")).decision(),
            "2026-12-19"
        )
        .class,
        E0
    );
    let p = SCRATCH.replace("proposed", "approved");
    let r = ComputeRegistries::new(Some(&p));
    assert_eq!(
        class_in_force("pretrain:test", r.decision(), "2026-12-19").class,
        E3
    );
    for key in ["kill_rule", "ceiling"] {
        let missing = p.replace(&format!("{key} ="), "other =");
        let r = ComputeRegistries::new(Some(&missing));
        assert_eq!(
            admit(demand("pretrain:test", 1, 100), context(&r, 0))
                .unwrap_err()
                .pointer,
            "ceiling"
        );
    }
}

#[test]
fn r15_never_grants_unscoped_e1_or_escapes_the_combined_limit() {
    let record = ComputeRegistries::new(None);
    let d = demand("gate:KILL-EQUIV", 1, 3600);
    let mut a = context(&record, 9 * US_PER_HOUR);
    a.request = Some("R15");
    let t = admit(d.clone(), a).unwrap();
    assert_eq!(t.permit().class, E1);
    assert_eq!(t.permit().metered_pilot.as_deref(), Some("PILOT-EQUIV-01"));
    assert_eq!(
        class_in_force(GATE, record.record(), "2026-12-19").class,
        E0
    );
    assert!(!record.record().classes[&E1].approved);
    for (d, used, field) in [
        (d.clone(), 9 * US_PER_HOUR + 1, "device_hours"),
        (
            Demand {
                cores: 9,
                ..d.clone()
            },
            0,
            "cores",
        ),
        (
            Demand {
                memory_bytes: 16 * GIB + 1,
                ..d.clone()
            },
            0,
            "memory",
        ),
        (
            Demand {
                wall_s_upper: 3601,
                ..d.clone()
            },
            0,
            "wall",
        ),
        (
            Demand {
                devices: vec![0, 1],
                ..d.clone()
            },
            0,
            "devices",
        ),
        (demand(GATE, 1, 100), 0, "request"),
    ] {
        let mut a = context(&record, used);
        a.request = Some("R15");
        assert_eq!(admit(d, a).unwrap_err().pointer, field);
    }
    assert_eq!(
        admit(d.clone(), context(&record, 0)).unwrap_err().pointer,
        "request"
    );
    let override_root = ComputeRegistries::new(Some(SCRATCH));
    assert!(admit(d, context(&override_root, 0)).is_err());
}

#[test]
fn repairs_are_the_registry_row() {
    let p = ComputeRegistries::new(None);
    let r = admit(demand(GATE, 2, 600), context(&p, 0)).unwrap_err();
    let registry = RefusalRegistry::load().unwrap();
    let expected = registry.row(RefusalCode::FrobRef761).unwrap();
    assert_eq!(
        r.repairs
            .iter()
            .map(|r| r.action.clone())
            .collect::<Vec<_>>(),
        expected.repairs
    );
    assert_eq!(r.repairs.len(), 4);
    assert!(r.repairs[2].detail.as_deref().unwrap().contains("R1"));
    assert_eq!(
        r.repairs[3].detail.as_ref().unwrap(),
        &p.record()
            .requests
            .iter()
            .find(|r| r.id == "R1")
            .unwrap()
            .not_approved_fallback
    );
}

#[test]
fn device_hour_arithmetic() {
    let steps = [50_000, 500_000].map(|v| v * 3600);
    assert_eq!(steps, [180_000_000, 1_800_000_000]);
    let hours = |n| [500_000, 50_000].map(|rate| device_hours(n, rate));
    for (n, bounds) in [
        (1_600_000_000, [0.89, 8.9]),
        (5_000_000_000, [2.8, 28.0]),
        (2_000_000_000_000, [1100.0, 11000.0]),
    ] {
        for (actual, expected) in hours(n).into_iter().zip(bounds) {
            assert!((actual - expected).abs() / expected < 0.011);
        }
    }
    for (h, days) in hours(2_000_000_000_000).into_iter().zip([23.0, 230.0]) {
        assert!((elapsed_days(h, 2) - days).abs() / days < 0.01);
        assert!((elapsed_days(h, 1) - days).abs() / days > 0.99);
    }
    let r = ComputeRegistries::new(Some(SCRATCH));
    assert_eq!(
        needed_class(
            &demand("campaign:study", 2, 3600),
            43 * US_PER_HOUR,
            r.decision()
        ),
        Some(E2)
    );
    assert_eq!(
        needed_class(
            &demand("pretrain:test", 2, 3600),
            1109 * US_PER_HOUR,
            r.decision()
        ),
        None
    );
}

#[test]
fn not_run_reason_text() {
    assert_eq!(not_run_reason(E1), "OPEN-SPARK-2: class E1 not approved");
    assert_eq!(utc(0), "1970-01-01T00:00:00.000000Z");
    assert_eq!(utc(1_709_164_800_123_456), "2024-02-29T00:00:00.123456Z");
}
