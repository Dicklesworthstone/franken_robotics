//! Admission is tested against the real Ledger, including reopening it in
//! the middle of a reservation. No process or device runs in these tests.
use super::*;
use crate::dispatch::SessionBudget;
use frob_core::envelope::{GIB, Outcome, US_PER_HOUR, Usage, settle};
use frob_core::refusal::{RefusalCode, Repair, RetryPolicy};
use std::sync::Mutex;
const GATE: &str = "gate:GATE-SPARK-21";
const SCRATCH: &str = include_str!("../../../../fixtures/envelope-guard/compute_envelope.toml");

fn meter() -> Meter {
    let trace = m0::new_trace(now_us() / 1000).unwrap();
    Meter::at(
        std::env::temp_dir()
            .join(format!("frob-envelope-{trace}"))
            .join("ledger.db"),
    )
}
fn policy() -> ComputeRegistries {
    ComputeRegistries::new(Some(SCRATCH))
}
fn d(scope: &str, devices: u32) -> Demand {
    Demand {
        machine: "test".into(),
        scope: scope.into(),
        memory_bytes: GIB,
        cores: 8,
        devices: (0..devices).collect(),
        wall_s_upper: 120,
    }
}
fn input(p: &ComputeRegistries) -> RunInputs<'_> {
    RunInputs {
        demand: d("adhoc", 1),
        job: "synthetic",
        registries: p,
        fit: None,
        session: None,
        token: None,
        citation: None,
    }
}
fn issued(m: &Meter, p: &ComputeRegistries) -> Admitted {
    let mut outer = d(GATE, 1);
    outer.wall_s_upper = 600;
    m.launch(outer, "launcher", p, None).unwrap()
}
fn refusal(result: Result<AdmittedRun, Error>) -> Box<Refusal> {
    let Error::Refused(r) = result.expect_err("run should be refused") else {
        unreachable!("expected a registered refusal, received a meter fault")
    };
    r
}
fn usage(outcome: Outcome, wall_us: u64) -> Usage {
    Usage {
        wall_us,
        core_us: 0,
        peak_memory_bytes: 0,
        outcome,
    }
}

#[test]
fn fit_slot_runs_first() {
    let m = meter();
    let p = policy();
    let fit = |_: &Demand| {
        Err(Box::new(Refusal::new(
            RefusalCode::FrobRef602,
            "synthetic fit",
            "slab",
            "large",
            "small",
            "bytes",
            RetryPolicy::AfterChange,
            vec![Repair::new("reduce slab")],
        )))
    };
    let budget = Mutex::new(SessionBudget::new().with_unit("device_seconds", 0));
    let mut i = input(&p);
    i.demand = d("adhoc", 2);
    i.fit = Some(&fit);
    i.session = Some(&budget);
    assert_eq!(
        fit_first(i.fit, &i.demand).unwrap_err().code,
        RefusalCode::FrobRef602
    );
    assert_eq!(refusal(admit_run(&m, i)).code, RefusalCode::FrobRef602);
    let mut i = input(&p);
    i.demand = d("adhoc", 2);
    i.session = Some(&budget);
    assert_eq!(refusal(admit_run(&m, i)).code, RefusalCode::FrobRef761);
    let mut i = input(&p);
    i.session = Some(&budget);
    assert_eq!(refusal(admit_run(&m, i)).code, RefusalCode::FrobRef701);
    assert_eq!(m.total("adhoc").unwrap().rows, 0);
}

#[test]
fn meter_counts_cancelled_and_failed() {
    let m = meter();
    let p = policy();
    for (outcome, delta) in [(Outcome::Cancelled, 7), (Outcome::Failed, 19)] {
        let token = issued(&m, &p);
        m.append(&settle(token, usage(outcome, delta))).unwrap();
    }
    assert_eq!(
        Meter::at(m.path()).total(GATE).unwrap(),
        Total {
            rows: 2,
            device_us: 26
        }
    );
}

#[test]
fn meter_ignores_refused() {
    let m = meter();
    let p = policy();
    let mut i = input(&p);
    i.citation = Some("adhoc");
    let r = refusal(admit_run(&m, i));
    assert_eq!(r.code, RefusalCode::FrobRef802);
    assert_eq!(r.pointer, "/envelope_scope");
    assert_eq!(m.total("adhoc").unwrap(), Total::default());
    assert!(!m.path().exists() || m.total(GATE).unwrap().rows == 0);
}

#[test]
fn meter_is_append_only() {
    let m = meter();
    let p = policy();
    let row = settle(issued(&m, &p), usage(Outcome::Completed, 20));
    m.append(&row).unwrap();
    let before = m.row(&row.permit.id).unwrap().unwrap();
    assert!(m.append(&row).is_err());
    assert_eq!(m.row(&row.permit.id).unwrap().unwrap(), before);
    let mut db = m0::open(m.path()).unwrap();
    let mut t = db.begin().unwrap();
    assert!(
        t.put(TableId::EnvelopeMeter, row.permit.id.as_bytes(), b"{}")
            .is_err()
    );
}

#[test]
fn meter_row_has_started() {
    let m = meter();
    let p = policy();
    let mut s = settle(issued(&m, &p), usage(Outcome::Completed, 123));
    let start = s.permit.started_us;
    s.permit.started_us = 0;
    assert!(m.append(&s).is_err());
    s.permit.started_us = start;
    let r = m.append(&s).unwrap();
    assert_eq!(r.get("started"), Some(&state::text(utc(start))));
    assert_eq!(r.get("finished"), Some(&state::text(utc(start + 123))));
    assert!(utc(start).ends_with('Z'));
}

#[test]
fn token_adopted_by_child_verb() {
    let m = meter();
    let p = policy();
    let outer = issued(&m, &p);
    let mut i = input(&p);
    i.token = Some(&outer.permit().id);
    let child = admit_run(&Meter::at(m.path()), i).unwrap();
    assert_eq!(child.demand.scope, GATE);
    assert_eq!(child.permit(), outer.permit());
    assert!(
        child
            .finish(&m, Outcome::Completed, 1, 1)
            .unwrap()
            .is_none()
    );
    assert_eq!(m.total(GATE).unwrap().rows, 0);
    m.append(&settle(outer, usage(Outcome::Completed, 17)))
        .unwrap();
    assert_eq!(
        m.total(GATE).unwrap(),
        Total {
            rows: 1,
            device_us: 17
        }
    );
    assert_eq!(m.total("adhoc").unwrap(), Total::default());
}

#[test]
fn token_too_small_is_761() {
    let m = meter();
    let p = policy();
    let mut small = d(GATE, 1);
    small.cores = 2;
    small.wall_s_upper = 600;
    let token = m.launch(small, "launcher", &p, None).unwrap();
    for (field, mut demand) in [
        ("cores", d("adhoc", 1)),
        (
            "devices",
            Demand {
                devices: vec![7],
                ..d("adhoc", 1)
            },
        ),
        (
            "memory",
            Demand {
                memory_bytes: 2 * GIB,
                ..d("adhoc", 1)
            },
        ),
        (
            "wall",
            Demand {
                wall_s_upper: 601,
                ..d("adhoc", 1)
            },
        ),
    ] {
        if field != "cores" {
            demand.cores = 2;
        }
        let mut i = input(&p);
        i.demand = demand;
        i.token = Some(&token.permit().id);
        let r = refusal(admit_run(&m, i));
        assert_eq!(r.code, RefusalCode::FrobRef761);
        assert_eq!(r.pointer, field);
        assert!(r.required.contains("cores=2"));
    }
    let row = m
        .append(&settle(token, usage(Outcome::Failed, 19)))
        .unwrap();
    assert_eq!(row.get("outcome"), Some(&state::text("failed")));
}

#[test]
fn invalid_token_is_ignored() {
    let m = meter();
    let p = policy();
    let t = issued(&m, &p);
    let id = t.permit().id.clone();
    m.append(&settle(t, usage(Outcome::Completed, 43))).unwrap();
    for old in [id.as_str(), "unknown"] {
        let mut i = input(&p);
        i.token = Some(old);
        let run = admit_run(&m, i).unwrap();
        assert!(run.invalid_token);
        assert_eq!(run.demand.scope, "adhoc");
        run.finish(&m, Outcome::Completed, 0, 0).unwrap();
    }
    assert_eq!(m.total("adhoc").unwrap().rows, 2);
}

#[test]
fn citation_contradicting_token_is_761() {
    let m = meter();
    let p = policy();
    let t = issued(&m, &p);
    let other = "gate:GATE-SPARK-20";
    let mut i = input(&p);
    i.token = Some(&t.permit().id);
    i.citation = Some(other);
    let r = refusal(admit_run(&m, i));
    assert_eq!(r.code, RefusalCode::FrobRef761);
    assert_eq!(r.pointer, "/envelope_scope");
    assert_eq!(r.observed, other);
    assert_eq!(r.required, GATE);
    assert_eq!(r.repairs.len(), 2);
    assert!(r.repairs[0].action.starts_with("Drop"));
    assert!(r.repairs[1].action.starts_with("Run"));
    let mut i = input(&p);
    i.token = Some(&t.permit().id);
    i.citation = Some(GATE);
    let run = admit_run(&m, i).unwrap();
    assert_eq!(run.source, "token");
    run.finish(&m, Outcome::Completed, 0, 0).unwrap();
    m.append(&settle(t, usage(Outcome::Failed, 21))).unwrap();
    assert_eq!(m.total(GATE).unwrap().rows, 1);
}

#[test]
fn scope_of_direct_verb_is_adhoc() {
    let m = meter();
    let p = policy();
    let mut i = input(&p);
    i.demand = d("adhoc", 2);
    let r = refusal(admit_run(&m, i));
    assert_eq!(r.pointer, "devices");
    assert!(r.detail.is_none());
}

#[test]
fn cited_scope_admitted() {
    let m = meter();
    let p = policy();
    let mut i = input(&p);
    i.citation = Some(GATE);
    let run = admit_run(&m, i).unwrap();
    assert_eq!(run.demand.scope, GATE);
    run.finish(&m, Outcome::Completed, 0, 0).unwrap();
    let mut i = input(&p);
    i.citation = Some("gate:GATE-SPARK-20");
    i.demand = d("adhoc", 2);
    let r = refusal(admit_run(&m, i));
    assert_eq!(r.pointer, "devices");
    assert!(r.detail.is_none());
    assert_eq!(m.total(GATE).unwrap().rows, 1);
    assert_eq!(m.total("adhoc").unwrap().rows, 0);
}

#[test]
fn scope_order() {
    let m = meter();
    let p = policy();
    let outer = issued(&m, &p);
    for (derived, citation, token, expected, source) in [
        (
            "campaign:study",
            Some(GATE),
            Some(outer.permit().id.as_str()),
            GATE,
            "token",
        ),
        ("campaign:study", Some(GATE), None, GATE, "citation"),
        ("campaign:study", None, None, "campaign:study", "verb"),
        ("adhoc", None, None, "adhoc", "adhoc"),
    ] {
        let mut i = input(&p);
        i.demand.scope = derived.to_owned();
        i.citation = citation;
        i.token = token;
        let run = admit_run(&m, i).unwrap();
        assert_eq!(run.demand.scope, expected);
        assert_eq!(run.source, source);
        run.finish(&m, Outcome::Completed, 0, 0).unwrap();
    }
    m.append(&settle(outer, usage(Outcome::Completed, 1)))
        .unwrap();
}

#[test]
fn scratch_approval_decides_but_holds_m0() {
    let m = meter();
    let p = policy();
    let mut i = input(&p);
    i.citation = Some(GATE);
    i.demand = d("adhoc", 2);
    let r = refusal(admit_run(&m, i));
    assert_eq!(r.detail.as_deref(), Some("scratch-approval"));
    assert_eq!(
        m.snapshot().unwrap().get("worlds_stepped"),
        Some(&state::num(0))
    );
    assert_eq!(m.total(GATE).unwrap(), Total::default());
}

#[test]
fn scratch_root_no_hold_within_record() {
    let m = meter();
    let p = policy();
    let mut i = input(&p);
    i.citation = Some(GATE);
    let run = admit_run(&m, i).unwrap();
    assert_eq!(run.permit().class_wall_s, 3600);
    run.finish(&m, Outcome::Completed, 0, 0).unwrap();
}

#[test]
fn timeout_equals_per_run_limit() {
    let m = meter();
    let p = policy();
    let at = std::time::Instant::now();
    let run = admit_run(&m, input(&p)).unwrap();
    assert!(run.deadline >= at + std::time::Duration::from_secs(3600));
    assert!(run.deadline <= std::time::Instant::now() + std::time::Duration::from_secs(3600));
    run.finish(&m, Outcome::Cancelled, 0, 0).unwrap();
}

#[test]
fn settle_writes_meter_row() {
    let m = meter();
    let p = policy();
    let mut one = d(GATE, 1);
    one.wall_s_upper = 1200;
    let t = m.launch(one, "test", &p, None).unwrap();
    m.append(&settle(t, usage(Outcome::Completed, 3 * US_PER_HOUR / 10)))
        .unwrap();
    assert_eq!(
        m.total(GATE).unwrap(),
        Total {
            rows: 1,
            device_us: 3 * US_PER_HOUR / 10
        }
    );
}

#[test]
fn unsettled_token_charged_at_limit() {
    let m = meter();
    let p = policy();
    let t = issued(&m, &p);
    let start = t.permit().started_us;
    // M0 scratch never grants a longer *actual* timeout than E0.
    assert_eq!(t.permit().class_wall_s, 3600);
    assert!(t.permit().abandoned(start + 4199 * US_PER_SECOND).is_none());
    m.transaction(start + 4200 * US_PER_SECOND, |_, _| Ok(((), false)))
        .unwrap();
    assert_eq!(m.total(GATE).unwrap().device_us, US_PER_HOUR);
    assert_eq!(
        m.row(&t.permit().id).unwrap().unwrap().get("outcome"),
        Some(&state::text("unsettled"))
    );
    assert!(m.append(&settle(t, usage(Outcome::Completed, 0))).is_err());
}

#[test]
fn admit_run_raises_761_never_704() {
    let m = meter();
    let p = policy();
    for (scope, wall, pointer) in [("adhoc", 100, "devices"), (GATE, 9000, "wall")] {
        let mut i = input(&p);
        i.demand = d(scope, 2);
        i.demand.wall_s_upper = wall;
        let r = refusal(admit_run(&m, i));
        assert_eq!(r.pointer, pointer);
        assert_eq!(r.code, RefusalCode::FrobRef761);
    }
    let d = Demand {
        wall_s_upper: 3600,
        ..d(GATE, 1)
    };
    let mut held = Vec::new();
    for _ in 0..12 {
        held.push(m.launch(d.clone(), "test", &p, None).unwrap());
    }
    let mut i = input(&p);
    i.citation = Some(GATE);
    let r = refusal(admit_run(&Meter::at(m.path()), i));
    assert_eq!(r.pointer, "device_hours");
    for t in held {
        m.append(&settle(t, usage(Outcome::Cancelled, 0))).unwrap();
    }
    assert_eq!(
        m.total(GATE).unwrap(),
        Total {
            rows: 12,
            device_us: 0
        }
    );
    assert!(!include_str!("run.rs").contains("FrobRef704"));
    assert!(!include_str!("../../../frob-core/src/envelope.rs").contains("FrobRef704"));
}

#[test]
fn ownership_distinguishes_live_expired_and_missing() {
    let m = meter();
    let other = meter();
    let p = policy();
    let t = issued(&m, &p);
    let saved = t.permit().clone();

    assert_eq!(m.ownership(&saved).unwrap(), Ownership::Live);
    assert!(m.owns(&saved).unwrap());
    // Distinct meter without an initialized ledger does not own the permit and
    // must not spuriously create a ledger file on a read-only ownership probe.
    assert_eq!(other.ownership(&saved).unwrap(), Ownership::Missing);
    assert!(!other.owns(&saved).unwrap());
    assert!(!other.path().exists());

    // Tampered permit fields miss the fast cache and fail full ledger equality.
    let mut tampered = saved.clone();
    tampered.started_us = saved.started_us.saturating_sub(1);
    assert_eq!(m.ownership(&tampered).unwrap(), Ownership::Missing);

    // Settling removes the permit from both the ledger and the local cache.
    m.append(&settle(t, usage(Outcome::Completed, 10))).unwrap();
    assert_eq!(m.ownership(&saved).unwrap(), Ownership::Missing);
    assert!(!m.owns(&saved).unwrap());

    // Sweeping an abandoned permit also invalidates cached ownership.
    let t2 = issued(&m, &p);
    let saved2 = t2.permit().clone();
    assert_eq!(m.ownership(&saved2).unwrap(), Ownership::Live);
    m.transaction(saved2.started_us + 4200 * US_PER_SECOND, |_, _| {
        Ok(((), false))
    })
    .unwrap();
    assert_eq!(m.ownership(&saved2).unwrap(), Ownership::Missing);
    assert!(!m.owns(&saved2).unwrap());
    drop(t2);
}

#[test]
fn ownership_reports_expired_before_abandonment_grace() {
    let m = meter();
    let p = policy();
    let mut one_sec = d(GATE, 1);
    one_sec.wall_s_upper = 1;
    let t = m.launch(one_sec, "short-launch", &p, None).unwrap();
    let saved = t.permit().clone();
    assert_eq!(m.ownership(&saved).unwrap(), Ownership::Live);

    std::thread::sleep(std::time::Duration::from_millis(1050));
    assert_eq!(m.ownership(&saved).unwrap(), Ownership::Expired);
    assert!(!m.owns(&saved).unwrap());

    // Reopening via a fresh Meter handle agrees on Expired, then Missing after settlement.
    let reopened = Meter::at(m.path());
    assert_eq!(reopened.ownership(&saved).unwrap(), Ownership::Expired);
    m.append(&settle(t, usage(Outcome::TimedOut, 1_050_000)))
        .unwrap();
    assert_eq!(m.ownership(&saved).unwrap(), Ownership::Missing);
}
