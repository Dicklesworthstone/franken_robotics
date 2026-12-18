#![forbid(unsafe_code)]

//! Owned integration test for `RCB-07E` AC1/AC6: composing `frob-mission::exact` with
//! `AU-05` `frob_mission::revalidate::Provenance` incremental provenance invalidation.

use frob_mission::revalidate::{FieldRef, Provenance};

#[test]
fn provenance_semiring_absorbs_redundant_terms_and_tracks_minimal_antichain() {
    let f_mass = FieldRef::new("chassis.mass_kg").expect("field");
    let f_wheel = FieldRef::new("front.wheel_radius_m").expect("field");
    let f_paint = FieldRef::new("chassis.color").expect("field");

    let p1 = Provenance::product([f_mass.clone(), f_wheel.clone()]);
    let p2 = Provenance::product([f_mass.clone(), f_wheel.clone(), f_paint.clone()]);

    // Disjunction absorbs superset `{mass, wheel, paint}` because `{mass, wheel}` already suffices
    let combined = p1.or(p2);
    assert_eq!(combined.terms().len(), 1);
    let only_term = combined.terms().iter().next().expect("minimal term");
    assert!(only_term.contains(&f_mass));
    assert!(only_term.contains(&f_wheel));
    assert!(!only_term.contains(&f_paint));
}

#[test]
fn mission_admission_lowering_farkas_refutation_partition_and_worklist_compose_end_to_end() {
    use frob_core::proof::Ratio;
    use frob_mission::admit::{MissionFragment, classify_mission};
    use frob_mission::answer::MissionAnswer;
    use frob_mission::chance::ChanceLevel;
    use frob_mission::cost::CostEnvelope;
    use frob_mission::kernel::{CellStatus, PartitionCell};
    use frob_mission::lower::static_lp::lower_threshold_push_lp;
    use frob_mission::refute::{CellRefutationOutcome, try_refute_linear_cell};
    use frob_mission::search::{CellWorklist, WorklistPolicy};
    use frob_spec::mission::MissionSpec;

    let m = MissionSpec::parse_toml(
        "schema = \"frob.mission/1\"\nname = \"cart-12mm\"\nquantifier = \"forall-worlds\"\nworld_family = \"lip\"\nacceptance_task = \"t\"\nmax_wall_ms = 5000\n",
    )
    .expect("parse mission");
    let adm = classify_mission(&m);
    assert_eq!(adm.fragment, MissionFragment::StaticLinearOrInterval);

    // Lower under-torqued 75mm cart (32 N < 32.3 N = 323/10 N) -> certified exact Farkas refutation!
    let lp_fail = lower_threshold_push_lp(Ratio::from_int(32), Ratio::new(323, 10).expect("32.3"));
    assert!(matches!(
        try_refute_linear_cell(&lp_fail, 64),
        CellRefutationOutcome::ExcludedByExactFarkas(_)
    ));

    // Lower feasible 60mm cart (40 N >= 37.5 N) -> CertifiedFeasible
    let lp_ok = lower_threshold_push_lp(Ratio::from_int(40), Ratio::new(75, 2).expect("37.5"));
    assert_eq!(
        try_refute_linear_cell(&lp_ok, 64),
        CellRefutationOutcome::CertifiedFeasible
    );

    // Partition bisection + deterministic width-first worklist + MissionAnswer with NoAuthorization
    let root = PartitionCell::new(
        1,
        Ratio::from_int(0),
        Ratio::from_int(10),
        CellStatus::Unresolved,
    );
    let (l, r) = root.bisect(2, 3).expect("bisect");
    let mut wl = CellWorklist::new(WorklistPolicy::UnresolvedMarginFirst);
    wl.push(l);
    wl.push(r);
    assert_eq!(wl.len(), 2);
    let popped = wl.pop_next().expect("pop");
    assert_eq!(popped.cell_id, 2);

    let mut ans = MissionAnswer::from_partition(
        "cart-12mm",
        &[
            PartitionCell::new(
                10,
                Ratio::from_int(0),
                Ratio::from_int(5),
                CellStatus::Inner,
            ),
            PartitionCell::new(
                11,
                Ratio::from_int(5),
                Ratio::from_int(10),
                CellStatus::Excluded,
            ),
        ],
    );
    assert!(ans.answer_id.starts_with("a:"));
    assert_eq!(ans.inner_cells, 1);
    assert_eq!(ans.excluded_cells, 1);
    assert!(!ans.envelope.authorization.execution_authorized.as_bool());
    ans.withdraw();
    assert!(ans.withdrawn);

    assert!(ChanceLevel(Ratio::new(9, 10).expect("0.9")).satisfied_by_counts(18, 20));
    let cost = CostEnvelope {
        min_cost: Ratio::from_int(100),
        max_cost: Ratio::from_int(250),
    };
    assert!(cost.certified_within_budget(Ratio::from_int(300)));
    assert!(cost.provably_over_budget(Ratio::from_int(80)));
}
