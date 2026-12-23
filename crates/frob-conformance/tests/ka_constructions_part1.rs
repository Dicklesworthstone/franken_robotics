#![deny(unsafe_code)]
//! N10-KA1. Verify the construction registry and its arithmetic independently
//! of the eventual law suites. Seeding here only changes the in-memory copy.
use frob_conformance::{
    compendium::{
        d5,
        rat::{BigNat, r, ri},
    },
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{
        ValidationOptions, check_printouts_match, format_registry_toml, is_boundary_only,
        is_no_stated_control, load_and_validate, load_derivation_file, parse_and_validate,
    },
    pilots::load_register,
    reasons::HarnessReason,
    tiers::{Ctx, Milestone, Outcome, Site, Tier, TierTable},
};
use frob_core::{
    id::hash_blob,
    registry::toml,
    testkit::registry::{Controls, Counterexamples, KnownAnswers, Row, Tolerance},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

#[path = "support/actuator_gates.rs"]
mod actuator_gates;
#[path = "support/construction_mechanics.rs"]
mod construction_mechanics;

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

/// The number of a `KA-` id, so a chapter's range is numeric: in string order the four-digit ids from KA-1000
/// on sort inside ranges such as `KA-092..=KA-141`.
fn ka_number(id: &str) -> Option<u32> {
    id.strip_prefix("KA-")?.parse().ok()
}

fn chapter(rows: &KnownAnswers) -> impl Iterator<Item = &Row> {
    rows.all()
        .iter()
        .filter(|row| matches!(ka_number(&row.id), Some(37..=91)))
}

fn complete(rows: &KnownAnswers) -> bool {
    chapter(rows)
        .map(|r| r.id.as_str())
        .eq((37..=91).map(|i| format!("KA-{i:03}")))
}

#[test]
fn ka1_records_complete() {
    let ws = root();
    let (rows, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    check_printouts_match(&ws, rows.all(), &report).unwrap();
    assert!(complete(&rows));
    let gates = GateRegistry::load(&ws).unwrap();
    for row in chapter(&rows) {
        let id = &row.id;
        assert!(gates.get(&row.owner).is_some(), "{id} {}", row.owner);
        assert!(
            !row.fixture.is_empty() && !row.case.is_empty() && !row.sites.is_empty(),
            "{id}"
        );
        assert!(
            row.truth.value.as_str().is_some_and(|s| !s.is_empty()),
            "{id}"
        );
        assert!(
            matches!(row.tier.as_str(), "G0" | "G1" | "G2" | "G3"),
            "{id}"
        );
        assert_eq!(row.label, "DESIGN", "{id}");
        let doc = load_derivation_file(&ws, &row.derivation).unwrap().unwrap();
        let mut matches = doc.front_matter.row_entries.iter().filter(|e| e.id == *id);
        let binding = matches
            .next()
            .unwrap_or_else(|| panic!("missing test mapping for {id}"));
        assert!(matches.next().is_none(), "{id}");
        let spec = match id.as_str() {
            "KA-067" => "N10a-10".to_owned(),
            "KA-077" | "KA-079" | "KA-080" => "N10a-11".to_owned(),
            _ => format!("SPEC-{}", row.section),
        };
        assert_eq!(binding.carrier.as_deref(), Some(spec.as_str()), "{id}");
        assert!(
            !binding.tests.is_empty() && binding.tests.iter().all(|t| t.split("::").count() >= 3),
            "{id}"
        );
        let eligibility = report.row(id).unwrap();
        writeln!(
            io::stdout().lock(),
            "KA1_ROW {id} {} {} {} {spec} eligible={} {}",
            row.tier,
            row.sites.join(","),
            row.due,
            eligibility.is_eligible(),
            row.tolerance
        )
        .unwrap();
    }
}

#[test]
fn ka1_no_open_obligations() {
    let rows = KnownAnswers::load(&root()).unwrap().0;
    assert!(complete(&rows));
    for row in chapter(&rows) {
        assert_ne!(row.tolerance, Tolerance::ToSet, "{}", row.id);
        assert!(
            !is_no_stated_control(&row.control) && !is_boundary_only(&row.control),
            "{}",
            row.id
        );
    }
}

#[test]
fn ka1_controls_resolve() {
    let ws = root();
    let gates = GateRegistry::load(&ws).unwrap();
    let (mut rule_gates, exists) = RuleGates::load(&ws).unwrap();
    if !exists {
        rule_gates = RuleGates::derive_from_workspace(&ws, &gates);
    }
    let pilots = load_register(&ws).unwrap();
    let known = KnownAnswers::load(&ws).unwrap().0;
    assert!(complete(&known));
    let seeded = seed_in_memory(SeedInput {
        root: &ws,
        counterexamples: Counterexamples::load(&ws).unwrap().0,
        known_answers: known.clone(),
        controls: Controls::load(&ws).unwrap().0,
        gates,
        rule_gates,
        seed_map: SeedMap::load(&ws).unwrap().0,
        existing_findings: SeedFindings::load(&ws).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();
    // The negative-control allocator owns the IDs. Check the generated
    // route before passing any identity to the end-to-end harnesses.
    use frob_conformance::control_runner::mutation::{MutationRoute, resolve_mutation_route};
    for (seed, feature, gate, test) in [
        ("KA-055", "ka-055", "GATE-TRAC-01", "s7_pyramid_excess"),
        ("CX-026", "cx-026", "GATE-TRAC-01", "s7_pyramid_excess"),
        (
            "KA-056",
            "ka-056",
            "GATE-MARROW-01",
            "s1_projection_three_cases_exact",
        ),
        (
            "KA-056",
            "negative-curvature",
            "GATE-MARROW-01",
            "s4_hessian_psd",
        ),
        ("KA-057", "ka-057", "GATE-TRAC-09", "s6_factor_reuse_bound"),
        ("KA-077", "ka-077", "GATE-AUGUR-17", "b3_divergent_loop"),
        ("KA-079", "ka-079", "GATE-SKEL-06", "b6_controls"),
        ("KA-080", "ka-080", "GATE-AUGUR-17", "b5_two_finger_bus"),
    ] {
        let (owner, package, target, marker) = match seed {
            "KA-077" | "KA-079" | "KA-080" => ("N10a-11", "frob-design", "laws_c12_budget", "C12"),
            _ => ("SPEC-C-06", "frob-algebra", "laws_c06", "C06"),
        };
        let plant = format!("{owner}:{feature}");
        let id = seeded
            .seed_map
            .get(seed, &plant)
            .unwrap_or_else(|| panic!("missing {plant}"));
        let ctrl = seeded.controls.iter().find(|c| c.id == id).unwrap();
        assert!(ctrl.gate.iter().any(|g| g == gate), "{plant} {gate}");
        assert_eq!(ctrl.target, plant);
        if seed.starts_with("KA-") {
            let ka = seeded.known_answers.iter().find(|r| r.id == seed).unwrap();
            assert!(ka.control.nc.iter().any(|nc| nc == id));
        }
        let tier = if seed == "KA-079" {
            "g3_metamorphic"
        } else {
            "g1_known_answers"
        };
        let route = resolve_mutation_route(&ws, ctrl, gate, tier, false).unwrap();
        let MutationRoute::LawSuite {
            crate_name,
            feature: actual,
            test_target,
            test_name,
        } = route
        else {
            panic!("wrong law target for {plant}")
        };
        assert_eq!(crate_name, package);
        assert_eq!(actual, feature);
        assert_eq!(test_target, target);
        assert_eq!(test_name.as_deref(), Some(test));
        writeln!(
            io::stdout().lock(),
            "{marker}_CONTROL {feature} {gate} {test} {id}"
        )
        .unwrap();
    }
    for original in chapter(&known) {
        let row = seeded
            .known_answers
            .iter()
            .find(|r| r.id == original.id)
            .unwrap();
        let ids = &row.control.nc;
        assert!(!ids.is_empty(), "{} unseeded", row.id);
        assert_eq!(
            ids.len(),
            ids.iter().collect::<BTreeSet<_>>().len(),
            "{}",
            row.id
        );
        assert!(
            original.control.nc.iter().all(|id| ids.contains(id)),
            "{}",
            row.id
        );
        let mut covered = false;
        for id in ids {
            let control = seeded.controls.iter().find(|c| c.id == *id).unwrap();
            assert!(!control.gate.is_empty(), "{id}");
            covered |= control.gate.contains(&row.owner);
        }
        assert!(covered, "{} missing {}", row.id, row.owner);
        if row.id == "KA-081" {
            let mut plants = BTreeSet::new();
            for key in [
                "SPEC-C-13:s7_planted_bias",
                "SPEC-C-13:s2_shrunk_covariance_caught",
            ] {
                let id = seeded.seed_map.get(&row.id, key).unwrap();
                assert!(ids.iter().any(|n| n == id) && plants.insert(id), "{key}");
            }
        }
        writeln!(
            io::stdout().lock(),
            "KA1_SEED {} {} present={} seeded={}",
            row.id,
            row.owner,
            original.control.nc.len(),
            ids.len()
        )
        .unwrap();
    }
}

// Baseline at 11f140a4. Only the correction explicitly requested in review
// 838 may differ. Verify the replacement first and reconstruct the original
// bytes for the digest so a second edit cannot quietly change the baseline.
const OLD_NEES: &str = "Mean normalized estimation error squared in the two-sided 95% interval [7.82,10.18] centred on 9";
const NEES: &str = "At least 90 of 100 run-averaged NEES values lie within the two-sided 95% χ²(450)/50 bounds [7.862, 10.213] to three decimals";

fn matches_baseline(rows: &KnownAnswers) -> bool {
    let mut text = String::new();
    for row in chapter(rows) {
        let Some(mut truth) = row.truth.value.as_str() else {
            return false;
        };
        if row.id == "KA-081" {
            if truth != NEES {
                return false;
            }
            truth = OLD_NEES;
        }
        text.push_str(&format!("{}\t{truth}\n", row.id));
    }
    hash_blob(text.as_bytes()).to_hex()
        == "0b758debcb3e027f7f97c5c451285b5cdaea2604ade0f658fc2adcfde80e8083"
}

#[test]
fn ka1_printed_values_unchanged() {
    let rows = KnownAnswers::load(&root()).unwrap().0;
    assert!(matches_baseline(&rows));
}

#[test]
fn direct_g1_actuator_filters_run_their_checks_without_certifying_the_whole_gate() {
    use frob_conformance::{
        control_runner::{ControlRunnerConfig, ControlStatus, run_controls_for_gate_default},
        tiers::{RunOptions, builtins, select_entries},
    };
    let table = builtins::g1_table()
        .and_then(actuator_gates::extend)
        .expect("actuator gates");
    let ws = root();
    let (controls, _) = Controls::load(&ws).expect("controls");
    let mut cfg = ControlRunnerConfig::new(ws.clone(), Milestone::M1);
    cfg.evidence_dir = None;
    for (gate, sites, expected_ids) in [
        (
            "GATE-SINEW-01",
            &[(Site::Referee, "N15a-24")][..],
            &["NC-1451"][..],
        ),
        (
            "GATE-SINEW-04",
            &[(Site::Referee, "N15b-37")][..],
            &["NC-1449", "NC-1450"][..],
        ),
        (
            "GATE-SINEW-05",
            &[(Site::Referee, "BD-072"), (Site::Host, "N15a-26")][..],
            &["NC-1453"][..],
        ),
        (
            "GATE-MARROW-06",
            &[(Site::Referee, "N13-36")][..],
            &["NC-1895", "NC-1896"][..],
        ),
    ] {
        let opts = RunOptions {
            filter: Some(gate.into()),
            milestone: Milestone::M1,
            ..RunOptions::from_env()
        };
        let selected = select_entries(&table, &opts).expect("direct gate filter");
        assert_eq!(selected.entries.len(), sites.len(), "{gate}");
        for &(site, owner) in sites {
            let entry = selected
                .entries
                .iter()
                .find(|e| e.site == site)
                .expect("registered site");
            let mut ctx = Ctx {
                seed: 0,
                tier: entry.tier,
                site,
                milestone: entry.milestone,
                workspace_root: ws.clone(),
                requested_count: None,
                target_count: None,
            };
            let outcome = (entry.run)(&mut ctx);
            assert!(
                matches!(&outcome, Outcome::Obligation{reason} if reason.contains(owner)),
                "{gate}: {outcome:?}"
            );
        }
        for id in expected_ids {
            assert!(
                selected.entries.iter().any(|e| e.controls.contains(id)),
                "{gate} missing {id}"
            );
            assert!(
                controls
                    .get(id)
                    .expect("registered plant")
                    .gate
                    .iter()
                    .any(|g| g == gate)
            );
        }
        // KA-257 is a G0 mutation child. Its execution belongs to the tier
        // runner, never a recursive build inside this integration test.
        if gate == "GATE-MARROW-06" {
            continue;
        }
        let report = run_controls_for_gate_default(gate, false, &controls, &cfg);
        for id in expected_ids {
            let line = report
                .lines
                .iter()
                .find(|l| l.id == *id)
                .expect("Sinew plant");
            assert_eq!(line.status, ControlStatus::Caught, "{line:?}");
        }
    }
}

#[test]
fn turn_controls_require_the_first_bad_prefix_from_the_g0_child() {
    use frob_conformance::control_runner::expect_matches;
    let (controls, _) = Controls::load(&root()).expect("controls");
    let summary = "tier=G0 filter=KA-257 seed=9\n  entry ka:KA-257@host [host]: fail diff=KA-257 failed: turn counter diverged at prefix step 1 (angle 0.20 -> -0.20): reported 1 against f64 reference 0\ncounts: pass=0 fail=1 refused=0 skipped=0 obligations=0\nreceipt: out.json\n";
    for id in ["NC-1895", "NC-1896"] {
        let expected = &controls.get(id).expect("turn control").expect;
        assert!(expect_matches(expected, summary), "{id}");
        for bad in [
            summary.replace("tier=G0", "tier=G1"),
            summary.replace("prefix step 1", "prefix step 2"),
            summary.replace(
                "reported 1 against f64 reference 0",
                "reported 2 against f64 reference 1",
            ),
            summary.replace("pass=0 fail=1", "pass=1 fail=0"),
            summary.repeat(2),
        ] {
            assert!(!expect_matches(expected, &bad), "{id} accepted {bad}");
        }
    }
}

#[test]
fn ka1_mechanics_hosts_match_registry() {
    use frob_core::evidence::DetClass;
    let ws = root();
    let rows = KnownAnswers::load(&ws).unwrap().0;
    assert!(matches_baseline(&rows));
    let mut seen = BTreeSet::new();
    for tier in [Tier::G0Laws, Tier::G1KnownAnswers, Tier::G3Metamorphic] {
        let table = construction_mechanics::extend(TierTable::new(tier, &[]).unwrap()).unwrap();
        for entry in table.entries() {
            let (id, site) = entry
                .id
                .strip_prefix("ka:")
                .unwrap()
                .split_once('@')
                .unwrap();
            let lockstep = matches!(id, "KA-055" | "KA-057");
            assert_eq!(site, if lockstep { "lockstep" } else { "host" });
            let row = rows.get(id).unwrap();
            assert!(seen.insert(id), "duplicate {id}");
            assert_eq!(row.tier, tier.code(), "{id}");
            assert_eq!(
                entry.site,
                if lockstep { Site::Lockstep } else { Site::Host }
            );
            assert!(row.sites.iter().any(|s| s == site), "{id}");
            assert_eq!(entry.gates, [row.owner.as_str()], "{id}");
            assert_eq!(Some(entry.milestone), Milestone::parse(&row.due), "{id}");
            let mut ctx = Ctx {
                seed: 0,
                tier,
                site: entry.site,
                milestone: entry.milestone,
                workspace_root: ws.clone(),
                requested_count: None,
                target_count: None,
            };
            let outcome = (entry.run)(&mut ctx);
            let Outcome::Pass {
                measured: Some(m),
                synthetic: true,
                determinism: Some(class),
            } = outcome
            else {
                panic!("{id} {outcome:?}");
            };
            assert!(m.met && !m.value.is_empty(), "{id} {m:?}");
            match (&row.tolerance, id) {
                (Tolerance::Rel(_), "KA-066") => {
                    // This site uses exact rational dynamics. The floating
                    // tolerance belongs to the additional referee sites.
                    assert_eq!(class, DetClass::D0Exact);
                    assert_eq!(m.value, "(true, true)");
                }
                (Tolerance::Abs(bound) | Tolerance::Rel(bound), _) => {
                    assert_eq!(class, DetClass::D3Tolerance, "{id}");
                    let error = m.value.parse::<f64>().unwrap();
                    let limit = bound.parse::<f64>().unwrap();
                    assert_eq!(
                        m.threshold_value.as_ref().unwrap().parse::<f64>().unwrap(),
                        limit,
                        "{id}"
                    );
                    assert!((0.0..=limit).contains(&error), "{id} {m:?}");
                }
                // The registry's exact host identity also has a floating projection check.
                (Tolerance::Exact, "KA-056") => {
                    assert_eq!(m.unit, "ulp");
                    assert!(m.value.parse::<f64>().unwrap() <= 64.);
                }
                (Tolerance::Exact, _) | (Tolerance::Gate(_), "KA-049") => {
                    assert_eq!(class, DetClass::D0Exact, "{id}");
                    assert_eq!(m.value, m.threshold, "{id}");
                }
                other => panic!("unexpected tolerance {other:?}"),
            }
            match id {
                "KA-044" => assert_eq!(m.value, "true,3/250,false"),
                "KA-045" => assert_eq!(m.value, "true,1/100,true"),
                "KA-046" => assert_eq!(m.value, format!("{},{}", r(648, 10), r(275967, 80000))),
                "KA-049" => assert_eq!(m.value, "-3/10,-3/10"),
                "KA-055" => assert_eq!(m.value, "2,(true, false, true)"),
                "KA-057" => assert_eq!(m.value, "1/100663296,3"),
                "KA-067" => assert_eq!(m.value, "[1, 1, 4]"),
                "KA-070" => assert_eq!(m.value, "4,2"),
                "KA-072" => assert_eq!(m.value, "8,23/6,26/8,3"),
                "KA-073" => assert_eq!(m.value, "1/2,[0, 1/4],3/4"),
                "KA-079" => assert_eq!(m.value, "96"),
                "KA-084" => assert_eq!(m.value, "1,0"),
                _ => {}
            }
            let tag = if lockstep { "KA1_LOCKSTEP" } else { "KA1_HOST" };
            writeln!(io::stdout().lock(), "{tag} {id} {}", m.value).unwrap();
        }
    }
    let expected = [
        43, 44, 45, 46, 48, 49, 50, 51, 55, 56, 57, 58, 59, 60, 62, 63, 64, 65, 66, 67, 68, 69, 70,
        71, 72, 73, 74, 77, 79, 80, 83, 84,
    ];
    assert!(
        seen.iter()
            .copied()
            .eq(expected.map(|i| format!("KA-{i:03}"))),
        "{seen:?}"
    );
}

#[test]
fn ka1_shared_fixtures() {
    let rows = KnownAnswers::load(&root()).unwrap().0;
    assert!(complete(&rows));
    let mut files = BTreeMap::new();
    for row in chapter(&rows) {
        if let Some(previous) = files.insert(&row.fixture, &row.derivation) {
            assert_eq!(previous, &row.derivation, "{}", row.id);
        }
        for other in rows
            .all()
            .iter()
            .filter(|r| r.same_as == row.id || r.id == row.same_as && !row.same_as.is_empty())
        {
            assert_eq!(
                other.derivation, row.derivation,
                "{} vs {}",
                row.id, other.id
            );
            assert_eq!(other.fixture, row.fixture);
        }
    }
    for ids in [
        ["KA-044", "KA-045"],
        ["KA-049", "KA-050"],
        ["KA-070", "KA-071"],
        ["KA-089", "KA-090"],
    ] {
        let [a, b] = ids.map(|id| rows.get(id).unwrap());
        assert_eq!(a.derivation, b.derivation);
    }
}

#[test]
fn ka1_rejects_planted_edits() {
    let ws = root();
    let rows = KnownAnswers::load(&ws).unwrap().0;
    let base = std::env::var_os("FROB_KA_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    let dir = base.join(format!(
        "ka1-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    let opts = ValidationOptions::for_root(&ws);
    let read_copy = |plant: &str, copy: &[Row]| {
        let file = dir.join(format!("{plant}.toml"));
        fs::write(&file, format_registry_toml(copy)).unwrap();
        parse_and_validate(&fs::read(&file).unwrap(), &opts)
    };
    let clean = read_copy("clean", rows.all()).unwrap().0;
    assert!(complete(&clean) && matches_baseline(&clean));
    for plant in ["boundary-control", "printed-edit", "renumber", "duplicate"] {
        let mut copy = rows.all().to_vec();
        let row = copy.iter_mut().find(|r| r.id == "KA-059").unwrap();
        match plant {
            "boundary-control" => {
                row.control.text = "The input is refused at the limit".to_owned();
                row.control.nc.clear();
                row.control.removed_check = None;
            }
            "printed-edit" => {
                row.truth.value = toml::Value::Str("The chord is (0, 1) m".to_owned())
            }
            "renumber" => row.id = "KA-999".into(),
            "duplicate" => row.id = "KA-060".into(),
            _ => unreachable!(),
        }
        let result = read_copy(plant, &copy);
        match plant {
            "boundary-control" => {
                let (ka, report) = result.unwrap();
                assert!(is_boundary_only(&ka.get("KA-059").unwrap().control));
                assert!(
                    report
                        .row("KA-059")
                        .unwrap()
                        .has_flag(HarnessReason::BoundaryOnly)
                );
                assert!(!report.row("KA-059").unwrap().is_eligible());
            }
            "printed-edit" => assert!(!matches_baseline(&result.unwrap().0)),
            // KA-999 is legal on its own. The first subsequent plan-time
            // number is where the reader can distinguish the two defects.
            "renumber" | "duplicate" => {
                let err = result.unwrap_err();
                let reason = if plant == "renumber" {
                    HarnessReason::OutOfOrder
                } else {
                    HarnessReason::Reused
                };
                assert_eq!(err.reason, Some(reason), "{err}");
                assert_eq!(err.row.as_deref(), Some("KA-060"), "{err}");
            }
            _ => unreachable!(),
        }
        writeln!(
            io::stdout().lock(),
            "KA1_REJECT {plant} KA-059 {}",
            dir.display()
        )
        .unwrap();
    }
}

// For 450 degrees of freedom, the upper tail at mean x is
// S_224(25x)/exp(25x), S_n(z) = sum_{k=0}^n z^k/k!.
// At a half step in the third decimal, 25x = numerator/80. Scale both
// sums by n! 80^n. From term 700 onwards each ratio is below 1/2, so
// the entire omitted tail is less than the last included term.
fn check_nees_quantile(milli: u64, fortieths: u64) {
    for a in [2 * milli - 1, 2 * milli + 1] {
        assert!(2 * a < 701 * 80);
        let z = BigNat::from_u64(a);
        let mut term = BigNat::one();
        let mut finite = BigNat::one();
        let mut sum = BigNat::one();
        for n in 1..=700 {
            let factor = BigNat::from_u64(n * 80);
            term = term.mul_nat(&z);
            sum = sum.mul_nat(&factor).add_nat(&term);
            finite = finite.mul_nat(&factor);
            if n <= 224 {
                finite = finite.add_nat(&term);
            }
        }
        let scaled = finite.mul_nat(&BigNat::from_u64(40));
        let p = BigNat::from_u64(fortieths);
        if a < 2 * milli {
            assert!(scaled > sum.add_nat(&term).mul_nat(&p));
        } else {
            assert!(scaled < sum.mul_nat(&p));
        }
    }
}

fn gait_checks() {
    let group = d5::group_z4_x_z2();
    let cyclic = d5::enumerate_hk_pairs(&group);
    let abelian = d5::enumerate_normal_pairs_unfiltered(&group);
    let count = |pairs: &[d5::HkPair]| {
        (
            pairs.len(),
            pairs.iter().filter(|p| p.h.len() == group.order()).count(),
        )
    };
    assert_eq!(group.subgroups().len(), 8);
    assert_eq!(count(&cyclic), (23, 6));
    assert_eq!(count(&abelian), (26, 8));
    assert_eq!(d5::enumerate_hk_pairs(&d5::group_c2()).len(), 3);
    let half = r(1, 2);
    let a = vec![
        vec![Some(half.clone()), Some(r(1, 4))],
        vec![Some(r(3, 4)), Some(half.clone())],
    ];
    let phases = [ri(0), r(1, 4)];
    assert_eq!(d5::maxplus_eigenvalue(&a), Some(half.clone()));
    assert!(d5::maxplus_verify_eigenpair(&a, &half, &phases));
    let largest = d5::maxplus_wrong_max_entry(&a).unwrap();
    assert_eq!(largest, r(3, 4));
    assert!(!d5::maxplus_verify_eigenpair(&a, &largest, &phases));
}

fn mechanics() {
    let limit = r(1, 10).powu(2);
    let required = ri(3) * r(8, 1000) / ri(2);
    assert_eq!(required, r(12, 1000));
    assert!(required > limit);
    let moment = r(2, 3) * limit.clone();
    assert_eq!(moment, r(1, 150));
    assert_eq!(ri(3) * moment / ri(2), limit);
    let volume = r(4, 10) * r(3, 10) * r(2, 10);
    let inside = r(395, 1000) * r(295, 1000) * r(195, 1000);
    let solid = volume.clone() * ri(2700);
    let shell = (volume - inside) * ri(2700);
    assert_eq!(solid, r(648, 10));
    assert_eq!(shell, r(275967, 80000));
    let ratio = solid / shell;
    assert!(r(1875, 100) < ratio && ratio < r(1885, 100));
    // Planar joint columns are z cross (tool minus joint origin).
    let tool = [r(4, 10), r(3, 10)];
    let columns = [ri(0), tool[0].clone()].map(|x| [-&tool[1], &tool[0] - &x]);
    assert_eq!(columns, [[r(-3, 10), r(4, 10)], [r(-3, 10), ri(0)]]);
    let tau = columns.clone().map(|c| &c[0] * &ri(10));
    assert_eq!(tau, [ri(-3), ri(-3)]);
    let q = [r(2, 10), r(-1, 10)];
    let speed = [0, 1].map(|i| &columns[0][i] * &q[0] + &columns[1][i] * &q[1]);
    assert_eq!(speed, [r(-3, 100), r(8, 100)]);
    assert_eq!(&tau[0] * &q[0] + &tau[1] * &q[1], r(-3, 10));
    assert_eq!(&speed[0] * &ri(10), r(-3, 10));
    for i in 0..6 {
        for j in 0..6 {
            let schur = ri(i64::from(i == j)) - ri(i64::from(i == 0)) * ri(i64::from(j == 0));
            assert_eq!(schur, ri(i64::from(i == j && i != 0)));
        }
    }
    // A full relative turn at zero angular momentum, measured in units of π.
    assert_eq!(-ri(2) * ri(1) / (ri(3) + ri(1)), r(-1, 2));
    let gain = |length| ri(12) * r(1, 4) * r(981, 100) * length / ri(15);
    let k = gain(r(30, 100));
    assert_eq!(k, r(5886, 10000));
    let m = ri(1) / (ri(1) - k);
    assert!(r(2425, 1000) < m && m < r(2435, 1000));
    assert!(gain(r(52, 100)) > ri(1));
}

fn statistics() {
    check_nees_quantile(7862, 39);
    check_nees_quantile(10213, 1);
    let inflated = ri(9) / r(8, 10);
    assert_eq!(inflated, r(45, 4));
    assert!(inflated > r(10214, 1000));
    for (exceed, first) in [(0, 16), (1, 22), (2, 29)] {
        let promotes = |n| r(19, 14).powu(n - exceed) * r(1, 6).powu(exceed) >= ri(100);
        assert!(!promotes(first - 1) && promotes(first));
    }
    for (tail, rounded, first) in [(r(1, 80), 662, 86), (r(1, 40), 560, 72)] {
        let survival = |twice| (ri(1) - r(twice, 20000)).powu(64);
        assert!(survival(2 * rounded - 1) > tail && survival(2 * rounded + 1) < tail);
        assert!(r(19, 20).powu(first - 1) > tail && r(19, 20).powu(first) <= tail);
    }
    let mut total = ri(0);
    for i in 1..=100 {
        assert_eq!(r(1, i * (i + 1)), r(1, i) - r(1, i + 1));
        total = total + r(1, i * (i + 1));
        assert_eq!(total, r(i, i + 1));
    }
}

#[test]
fn ka1_hand_values_recompute() {
    let rows = KnownAnswers::load(&root()).unwrap().0;
    assert!(matches_baseline(&rows));
    mechanics();
    let Tolerance::Abs(value) = &rows.get("KA-059").unwrap().tolerance else {
        panic!("KA-059 chord budget")
    };
    let y = std::f64::consts::FRAC_2_PI;
    let budget = value.parse::<f64>().unwrap();
    assert_eq!(budget, f64::from_bits(y.to_bits() + 4) - y);
    assert!((1.0 - y) > budget);
    // Unit-speed half turn. Scaling the same path to duration π gives the disk.
    let chord = |seconds: f64| {
        [
            seconds * std::f64::consts::PI.sin() / std::f64::consts::PI,
            seconds * (1.0 - std::f64::consts::PI.cos()) / std::f64::consts::PI,
        ]
    };
    let [x, dy] = chord(1.0);
    assert!(x.abs() <= budget && (dy - y).abs() <= budget);
    let radius = r(1, 10) * ri(10) / ri(1);
    assert_eq!(radius, ri(1));
    let [x, dy] = chord(std::f64::consts::PI);
    assert!(x.abs() <= budget && (dy - 2.0).abs() <= budget);
    gait_checks();
    let filter = rows.get("KA-081").unwrap();
    assert_eq!(filter.tolerance, Tolerance::Gate("GATE-REFLEX-03".into()));
    assert!(filter.control.text.contains("0.8") && filter.control.text.contains("11.25"));
    statistics();
}
