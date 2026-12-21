#![deny(unsafe_code)]
//! N10-KA2. The plan seed is a frozen comparison input. The live registry
//! and its two generated views are always read from the checkout under test.
#[path = "support/construction_missions.rs"]
mod construction_missions;
#[path = "support/construction_orbits.rs"]
mod construction_orbits;
#[path = "support/construction_scaling.rs"]
mod construction_scaling;

use frob_conformance::{
    compendium::{
        d5,
        rat::{Rat, r, ri},
    },
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, SeedOutput, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{
        DerivationFile, Eligibility, ValidationOptions, check_printouts_match,
        check_row_eligible_for_gate, format_registry_toml, is_boundary_only, is_no_stated_control,
        load_and_validate, load_derivation_file, load_plan_time_seed, parse_and_validate,
        parse_derivation_bytes,
    },
    pilots::load_register,
    reasons::{HarnessReason, workspace_root},
    tiers::{Ctx, Milestone, Outcome, Site, Tier, TierTable},
};
use frob_core::{
    id::hash_blob,
    registry::toml,
    testkit::registry::{ControlState, Controls, Counterexamples, KnownAnswers, Row, Tolerance},
};
use std::{
    collections::BTreeSet,
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

/// The number of a `KA-` id, so a chapter's range is numeric: in string order the four-digit ids from KA-1000
/// on sort inside ranges such as `KA-092..=KA-141`.
fn ka_number(id: &str) -> Option<u32> {
    id.strip_prefix("KA-")?.parse().ok()
}

fn chapter(ka: &KnownAnswers) -> impl Iterator<Item = &Row> {
    ka.all()
        .iter()
        .filter(|r| matches!(ka_number(&r.id), Some(92..=141)))
}

fn load() -> KnownAnswers {
    KnownAnswers::load(&workspace_root()).unwrap().0
}

fn scratch(plant: &str) -> PathBuf {
    let root = std::env::var_os("FROB_KA_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    let dir = root.join(format!(
        "ka2-{plant}-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

fn caught(plant: &str, file: &Path) {
    writeln!(io::stdout().lock(), "KA2_REJECT {plant} {}", file.display()).unwrap();
}

#[test]
fn ka2_records_complete() {
    let root = workspace_root();
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    check_printouts_match(&root, ka.all(), &report).unwrap();
    let gates = GateRegistry::load(&root).unwrap();
    assert!(
        chapter(&ka)
            .map(|r| r.id.as_str())
            .eq((92..=141).map(|i| format!("KA-{i:03}")))
    );
    for row in chapter(&ka) {
        let id = &row.id;
        assert!(
            !row.case.is_empty() && !row.fixture.is_empty() && !row.sites.is_empty(),
            "{id}"
        );
        assert!(
            row.truth.value.as_str().is_some_and(|v| !v.is_empty()),
            "{id}"
        );
        assert!(gates.get(&row.owner).is_some(), "{id} {}", row.owner);
        assert!(Milestone::parse(&row.due).is_some(), "{id}");
        let result = report.row(id).unwrap();
        if row.control.nc.is_empty() {
            assert!(
                !result.is_eligible() && result.has_state(&Eligibility::ObligationControl),
                "{id}"
            );
        }
        writeln!(
            io::stdout().lock(),
            "KA2_ROW {id} {} {} {} {} eligible={} {}",
            row.tier,
            row.sites.join(","),
            row.due,
            row.owner,
            result.is_eligible(),
            row.tolerance
        )
        .unwrap();
    }
}

fn part(id: &str) -> Option<&'static str> {
    Some(match id {
        "KA-094" | "KA-096" => "N10b-02",
        "KA-095" | "KA-097" => "N10b-01",
        "KA-101" | "KA-102" => "N10b-04",
        "KA-107" => "N10b-06",
        "KA-108" | "KA-109" | "KA-110" | "KA-111" => "N10b-08",
        "KA-114" | "KA-115" => "N10b-09",
        "KA-127" => "N10b-12",
        "KA-129" | "KA-130" => "N10b-14",
        _ => return None,
    })
}

fn has_owner(row: &Row, doc: &DerivationFile) -> bool {
    let mut matches = doc
        .front_matter
        .row_entries
        .iter()
        .filter(|e| e.id == row.id);
    let Some(entry) = matches.next() else {
        return false;
    };
    let Some(carrier) = &entry.carrier else {
        return false;
    };
    let mut owners = carrier.split(',').map(str::trim);
    let spec = format!("SPEC-{}", row.section);
    matches.next().is_none()
        && owners.clone().any(|s| s == spec)
        && part(&row.id).is_none_or(|p| owners.any(|s| s == p))
        && !entry.tests.is_empty()
        && entry
            .tests
            .iter()
            .all(|t| t.starts_with("frob-") && t.split("::").count() == 3)
}

#[test]
fn ka2_obligations_have_owners() {
    let root = workspace_root();
    for row in chapter(&load()) {
        let doc = load_derivation_file(&root, &row.derivation)
            .unwrap()
            .unwrap();
        assert!(has_owner(row, &doc), "{} in {}", row.id, row.derivation);
    }
}

// A stated control can resolve to an obligation. Never publish the
// in-memory allocation or infer a catch from the presence of an ID.
fn resolved_controls(row: &Row, seeded: &SeedOutput) -> Option<usize> {
    let mut seen = BTreeSet::new();
    let mut runnable = 0;
    for id in &row.control.nc {
        let control = seeded.controls.iter().find(|c| c.id == *id)?;
        if !seen.insert(id)
            || !seeded.seed_map.has_mapping_for_nc(&row.id, id)
            || !control.gate.contains(&row.owner)
            || control.target.trim().is_empty()
            || control.defect.trim().is_empty()
            || control.expect.trim().is_empty()
        {
            return None;
        }
        runnable += usize::from(control.state == ControlState::Runnable);
    }
    (!seen.is_empty()).then_some(runnable)
}

#[test]
fn ka2_controls_resolve() {
    let root = workspace_root();
    let gates = GateRegistry::load(&root).unwrap();
    let (mut rule_gates, found) = RuleGates::load(&root).unwrap();
    if !found {
        rule_gates = RuleGates::derive_from_workspace(&root, &gates);
    }
    let pilots = load_register(&root).unwrap();
    let known = load();
    let seeded = seed_in_memory(SeedInput {
        root: &root,
        counterexamples: Counterexamples::load(&root).unwrap().0,
        known_answers: known.clone(),
        controls: Controls::load(&root).unwrap().0,
        gates,
        rule_gates,
        seed_map: SeedMap::load(&root).unwrap().0,
        existing_findings: SeedFindings::load(&root).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();
    assert_eq!(chapter(&known).count(), 50);
    for original in chapter(&known) {
        let row = seeded
            .known_answers
            .iter()
            .find(|r| r.id == original.id)
            .unwrap();
        let runnable = resolved_controls(row, &seeded)
            .unwrap_or_else(|| panic!("{} unresolved or misrouted controls", row.id));
        assert_eq!(row.owner, original.owner);
        assert!(
            original
                .control
                .nc
                .iter()
                .all(|id| row.control.nc.contains(id))
        );
        writeln!(
            io::stdout().lock(),
            "KA2_SEED {} {} {} {} {runnable}",
            row.id,
            row.owner,
            original.control.nc.len(),
            row.control.nc.len()
        )
        .unwrap();
        let mut wrong = row.clone();
        wrong.owner.clear();
        assert_eq!(resolved_controls(&wrong, &seeded), None);
        wrong.owner.clone_from(&row.owner);
        wrong.control.nc.push(row.control.nc[0].clone());
        assert_eq!(resolved_controls(&wrong, &seeded), None);
        wrong.control.nc = vec!["NC-missing".into()];
        assert_eq!(resolved_controls(&wrong, &seeded), None);
    }
}

fn printed_matches(row: &Row, baseline: &KnownAnswers) -> bool {
    let original = baseline.get(&row.id).unwrap();
    // The only wording change in a truth is the registry's explicit
    // expansion of the C-19 cross-reference. No arithmetic changes.
    let printed = original.truth.value.as_str().unwrap();
    let expected = if row.id == "KA-105" {
        printed.replace("of C-19", "of the docking fixture")
    } else {
        printed.to_owned()
    };
    row.truth.kind == original.truth.kind && row.truth.value.as_str() == Some(expected.as_str())
}

#[test]
fn ka2_printed_values_unchanged() {
    let baseline = load_plan_time_seed(&workspace_root()).unwrap();
    for row in chapter(&load()) {
        assert!(printed_matches(row, &baseline), "{}", row.id);
    }
}

#[test]
fn ka2_owner_set_cells() {
    let ka = load();
    let mut controls = String::new();
    let mut open_tolerances = 0;
    let mut open_controls = 0;
    let mut unseeded = 0;
    for row in chapter(&ka) {
        let id = row.id[3..].parse::<u16>().unwrap();
        let expected = match id {
            94 => Tolerance::Rel("1e-9".into()),
            116 => Tolerance::Abs("1e-8".into()),
            132 => Tolerance::Rel("0.03".into()),
            97 | 128 | 131 | 135 | 140 | 141 => Tolerance::Gate(row.owner.clone()),
            _ => Tolerance::Exact,
        };
        assert_eq!(row.tolerance, expected, "{}", row.id);
        open_tolerances += usize::from(row.tolerance == Tolerance::ToSet);
        open_controls +=
            usize::from(is_no_stated_control(&row.control) || is_boundary_only(&row.control));
        unseeded += usize::from(row.control.nc.is_empty());
        if matches!(
            id,
            93 | 96
                | 103
                | 107
                | 108
                | 109
                | 111
                | 112
                | 115
                | 116
                | 118
                | 119
                | 121
                | 125
                | 126
                | 129
                | 130
                | 132
                | 133
                | 134
                | 138
                | 139
                | 140
        ) {
            controls.push_str(&format!("{}\t{}\n", row.id, row.control.text));
        }
        if matches!(id, 92..=95 | 97 | 98 | 101 | 102) {
            let next = if id < 98 { "referee" } else { "auditor" };
            assert_eq!(row.sites, ["host", next], "{}", row.id);
        }
    }
    // BLAKE3 of the 23 owner-authored control cells in N10-KA2, with the
    // "(set: ...)" attribution moved to the derivation's carrier field.
    assert_eq!(controls.lines().count(), 23);
    assert_eq!(
        hash_blob(controls.as_bytes()).to_hex(),
        "57ec85e7fd75beb1403e890b643c61e9838e955791109348e7c13f02d6b695c9"
    );
    writeln!(
        io::stdout().lock(),
        "KA2_COUNTS {open_tolerances} {open_controls} {unseeded}"
    )
    .unwrap();
    assert_eq!((open_tolerances, open_controls), (0, 0));
}

#[test]
fn ka2_not_counted_while_open() {
    let root = workspace_root();
    let ka = load();
    let opts = ValidationOptions::for_root(&root);
    let baseline = load_plan_time_seed(&root).unwrap();
    let input = scratch("registry");
    for plant in [
        "clean",
        "to-set-eligible",
        "printed-edit",
        "duplicate",
        "split-fixture",
    ] {
        let mut rows = ka.all().to_vec();
        let row = rows.iter_mut().find(|r| r.id == "KA-096").unwrap();
        match plant {
            "to-set-eligible" => row.tolerance = Tolerance::ToSet,
            "printed-edit" => row.truth.value = toml::Value::Str("81/4 = 20.25 strata".into()),
            "duplicate" => row.id = "KA-097".into(),
            "split-fixture" => row.fixture = "independent-contact-count".into(),
            _ => {}
        }
        let path = input.join(format!("{plant}.toml"));
        fs::write(&path, format_registry_toml(&rows)).unwrap();
        let read = parse_and_validate(&fs::read(&path).unwrap(), &opts);
        match plant {
            "duplicate" | "split-fixture" => {
                let err = read.unwrap_err();
                let (reason, id) = if plant == "duplicate" {
                    (HarnessReason::Reused, "KA-097")
                } else {
                    (HarnessReason::SameAsInvalid, "KA-838")
                };
                assert_eq!(err.reason, Some(reason), "{err}");
                assert_eq!(err.row.as_deref(), Some(id), "{err}");
            }
            _ => {
                let (copy, report) = read.unwrap();
                let row = copy.get("KA-096").unwrap();
                let status = report.row(&row.id).unwrap();
                assert_eq!(printed_matches(row, &baseline), plant != "printed-edit");
                assert_eq!(
                    status.has_state(&Eligibility::ObligationTolerance),
                    plant == "to-set-eligible"
                );
                if plant == "to-set-eligible" {
                    assert!(!status.is_eligible());
                    assert!(check_row_eligible_for_gate(row, status).is_err());
                    // Even a falsely positive report must not override the
                    // open tolerance in the actual row supplied to the gate.
                    let mut forged = status.clone();
                    forged.eligibility = Eligibility::Eligible;
                    forged.states = vec![Eligibility::Eligible];
                    assert!(forged.is_eligible());
                    assert!(check_row_eligible_for_gate(row, &forged).is_err());
                }
            }
        }
        if plant != "clean" {
            caught(plant, &path);
        }
    }
    let row = ka.get("KA-096").unwrap();
    let path = input.join("owner-missing.md");
    let source = fs::read_to_string(root.join(&row.derivation)).unwrap();
    let edit = source.replacen("SPEC-C-16, N10b-02", "SPEC-C-16", 1);
    assert_ne!(source, edit);
    fs::write(&path, edit).unwrap();
    let doc = parse_derivation_bytes(&fs::read(&path).unwrap(), &row.derivation).unwrap();
    assert!(doc.front_matter.serves_row(row));
    assert!(!has_owner(row, &doc));
    caught("owner-missing", &path);
}

#[test]
fn ka2_ka096_shares_contact_strata() {
    let root = workspace_root();
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    let first = ka.get("KA-096").unwrap();
    let also = ka.get("KA-838").unwrap();
    assert!(first.same_as.is_empty());
    assert_eq!(also.same_as, first.id);
    assert_eq!(first.fixture, "contact-strata");
    assert_eq!(first.fixture, also.fixture);
    assert_eq!(first.derivation, "docs/derivations/contact-strata.md");
    assert_eq!(first.derivation, also.derivation);
    let doc = load_derivation_file(&root, &first.derivation)
        .unwrap()
        .unwrap();
    assert!(doc.front_matter.serves_row(first) && doc.front_matter.serves_row(also));
    assert!(
        report
            .same_as
            .entries
            .iter()
            .any(|e| e.row_id == also.id && e.target_id == first.id && !e.printed)
    );
    let group = d5::group_c2_x_c2_feet();
    assert_eq!(d5::brute_force_orbit_count(&group, 3), 27);
    assert_eq!(d5::burnside_orbit_count(&group, 3), 27);
    assert_eq!(group.order(), 4);
    assert_eq!(
        group
            .elements
            .iter()
            .filter(|p| p.fixed_point_count() != 0)
            .count(),
        1
    );
    assert_eq!(3usize.pow(4) * 4 * 2 / group.order(), 162);
}

fn choose(n: i64, k: i64) -> i64 {
    (1..=k).fold(1, |c, j| c * (n + 1 - j) / j)
}

// ln((1+z)/(1-z)) for 0 < z < 1. Bound the omitted positive terms
// by replacing every remaining denominator with 19.
fn log_bounds(z: Rat) -> (Rat, Rat) {
    let lower = (1..19u32)
        .step_by(2)
        .fold(ri(0), |sum, k| sum + r(2, i64::from(k)) * z.powu(k));
    let tail = r(2, 19) * z.powu(19) / (ri(1) - z.powu(2));
    (lower.clone(), lower + tail)
}

fn check_sqrt_rounding(value: Rat, digits: i64, scale: i64) {
    assert!(r(2 * digits - 1, 2 * scale).powu(2) < value);
    assert!(r(2 * digits + 1, 2 * scale).powu(2) > value);
}

#[test]
fn ka2_arithmetic_spot_checks() {
    let ka = load();
    let truth = |id| ka.get(id).unwrap().truth.value.as_str().unwrap();
    let rotations = |k: i64| k.pow(6) + 2 * k + 2 * k.pow(2) + k.pow(3);
    let all = |k: i64| rotations(k) + 3 * k.pow(4) + 3 * k.pow(3);
    assert_eq!(3_i64.pow(4) + 3 * 3_i64.pow(2), 4 * 27);
    assert_eq!(3_i64.pow(4) * 4 * 2, 4 * 162);
    assert_eq!(all(10), 12 * 86_185);
    assert_eq!(10_i64.pow(6) + 10_i64.pow(3), 2 * 500_500);
    assert_eq!(all(3), 12 * 92);
    let wrong = rotations(3) + 6 * 3_i64.pow(3);
    assert_eq!((wrong, wrong % 12), (942, 6));
    assert_eq!((rotations(3), rotations(3) / 6), (780, 130));
    let k = 3;
    assert_eq!(4 * k * k + 4 * k, 8 * 6);
    let oriented = 2 * k;
    assert_eq!(oriented * oriented + oriented, 2 * 21);
    assert_eq!(choose(24, 8), 735_471);
    let moments = |x: i64, y: i64| (x + y, x * x + y * y);
    assert_eq!(moments(1, 4), (5, 17));
    assert_eq!(moments(2, 3), (5, 13));

    for (n, num, den) in [(3, 27, 32), (5, 459, 512), (7, 3807, 4096)] {
        let favorable = (n / 2 + 1..=n)
            .map(|j| choose(n, j) * 3_i64.pow(j as u32))
            .sum::<i64>();
        assert_eq!(r(favorable, 4_i64.pow(n as u32)), r(num, den));
        assert!(truth("KA-113").contains(&format!("{num}/{den}")));
    }
    let rank = |n: u64| ((n + 1) * 95).div_ceil(100);
    assert_eq!((rank(39), rank(18)), (38, 19));
    assert!((0..19).all(|n| rank(n) > n));

    let load_pair = |e: Rat, w: Rat| w * (ri(1) + e) / ri(2);
    let (e, w) = (r(9, 10), r(19, 10));
    assert_eq!(load_pair(ri(0), w.clone()), r(19, 20));
    assert_eq!(load_pair(e.clone(), ri(1)), r(19, 20));
    let midpoint = load_pair(e / ri(2), (w + ri(1)) / ri(2));
    assert_eq!(midpoint, r(841, 800));
    assert!(midpoint > ri(1) && truth("KA-101").contains("841/800"));

    let probe = (r(3, 4) + r(1, 2)) / ri(2);
    let epsilon = r(5, 16);
    assert_eq!(&probe + &epsilon, r(15, 16));
    assert_eq!(ri(2) * probe.clone() - epsilon, r(15, 16));
    for (gain, required) in [(1, -1), (2, -3)] {
        assert_eq!(r(1, gain) - ri(2) * probe.clone(), r(required, 4));
    }
    assert_eq!((ri(10) - ri(1)) * r(1, 2).powu(2), r(225, 100));
    check_sqrt_rounding(ri(1) - r(1, 5), 894, 1000);
    check_sqrt_rounding(ri(1) - r(1, 10), 949, 1000);
    check_sqrt_rounding(ri(6) * r(9, 10) / (r(1, 10) * ri(10_000)), 735, 10_000);

    // ln(20) = 4 ln(2) + ln(5/4). For the exact zero-failure
    // bound also bracket -ln(1-x) with its positive Taylor tail.
    let (a, b) = log_bounds(r(1, 3));
    let (c, d) = log_bounds(r(1, 9));
    let (lo, hi) = (ri(4) * a + c, ri(4) * b + d);
    let x = r(1, 10_000);
    assert!(ri(29_957) * x.clone() < lo && ri(29_958) * x.clone() > hi);
    let min = x.clone() + x.powu(2) / ri(2);
    let max = min.clone() + x.powu(3) / (ri(3) * (ri(1) - x));
    assert!(ri(29_955) * max < lo && ri(29_956) * min > hi);
}

#[test]
fn ka2_scaling_and_audit_hosts_match_registry() {
    use frob_core::{evidence::DetClass, testkit::CmpOp};
    let seed = frob_conformance::tiers::RunOptions::from_env().seed;
    let ka = load();
    let mut seen = BTreeSet::new();
    for (tier, ids) in [
        (Tier::G0Laws, &[135, 137, 141][..]),
        (
            Tier::G1KnownAnswers,
            &[114, 115, 119, 120, 121, 132, 133, 134, 136, 138, 139, 140][..],
        ),
        (Tier::G3Metamorphic, &[122][..]),
    ] {
        let table = construction_scaling::extend(TierTable::new(tier, &[]).unwrap()).unwrap();
        assert_eq!(table.entries().len(), ids.len());
        for &n in ids {
            let id = format!("KA-{n:03}");
            assert!(seen.insert(id.clone()));
            let row = ka.get(&id).unwrap();
            let entry = table.get(&format!("ka:{id}@host")).unwrap();
            assert_eq!(entry.gates, [row.owner.as_str()]);
            assert_eq!(entry.site, Site::Host);
            assert!(row.sites.iter().any(|s| s == "host"));
            assert_eq!(Some(tier), Tier::parse(&row.tier));
            assert_eq!(Some(entry.milestone), Milestone::parse(&row.due));
            let mut ctx = Ctx {
                seed,
                tier,
                site: Site::Host,
                milestone: entry.milestone,
                workspace_root: workspace_root(),
                requested_count: None,
                target_count: None,
            };
            let result = (entry.run)(&mut ctx);
            let Outcome::Pass {
                measured: Some(m),
                synthetic: true,
                determinism: Some(class),
            } = result
            else {
                panic!("{id} seed={seed} {result:?}");
            };
            assert!(m.met && !m.value.is_empty(), "{id} {m:?}");
            match n {
                132 | 135 | 140 | 141 => {
                    let (tol, limit) = match n {
                        132 => (Tolerance::Rel("0.03".into()), 0.03),
                        140 => (Tolerance::Gate(row.owner.clone()), 2.),
                        _ => (Tolerance::Gate(row.owner.clone()), 0.05),
                    };
                    assert_eq!(row.tolerance, tol);
                    assert_eq!(class, DetClass::D3Tolerance);
                    assert_eq!(m.threshold_op, Some(CmpOp::Le));
                    assert_eq!(m.threshold_value.unwrap().parse::<f64>().unwrap(), limit);
                    assert!(
                        (0.0..=limit).contains(&m.value.parse::<f64>().unwrap()),
                        "{id}"
                    );
                }
                _ => {
                    assert_eq!(row.tolerance, Tolerance::Exact);
                    assert_eq!(class, DetClass::D0Exact);
                    assert_eq!(m.value, m.threshold, "{id}");
                }
            }
            writeln!(io::stdout().lock(), "KA2_HOST {id} {}", m.value).unwrap();
        }
    }
    assert_eq!(seen.len(), 16);
}

#[test]
fn ka2_host_missions_match_registry() {
    let ka = load();
    for (tier, ids) in [
        (Tier::G0Laws, &[102, 106, 107, 112][..]),
        (
            Tier::G1KnownAnswers,
            &[
                98, 99, 100, 101, 103, 104, 105, 108, 109, 110, 111, 113, 116, 117, 118,
            ][..],
        ),
    ] {
        let table = construction_missions::extend(TierTable::new(tier, &[]).unwrap()).unwrap();
        assert_eq!(table.entries().len(), ids.len());
        for n in ids {
            let id = format!("KA-{n:03}");
            let row = ka.get(&id).unwrap();
            let entry = table.get(&format!("ka:{id}@host")).unwrap();
            assert_eq!(entry.gates, [row.owner.as_str()]);
            assert_eq!(entry.site, Site::Host);
            assert_eq!(Some(tier), Tier::parse(&row.tier));
            assert_eq!(Some(entry.milestone), Milestone::parse(&row.due));
            if *n == 116 {
                assert_eq!(row.tolerance, Tolerance::Abs("1e-8".into()));
            } else {
                assert_eq!(row.tolerance, Tolerance::Exact);
            }
            let mut ctx = Ctx {
                seed: 1806,
                tier,
                site: Site::Host,
                milestone: entry.milestone,
                workspace_root: workspace_root(),
                requested_count: None,
                target_count: None,
            };
            let outcome = (entry.run)(&mut ctx);
            let Outcome::Pass {
                measured: Some(m),
                synthetic: true,
                ..
            } = outcome
            else {
                panic!("{id} {outcome:?}");
            };
            assert!(!m.value.is_empty() && m.value == m.threshold, "{id} {m:?}");
            match *n {
                99 => assert_eq!(m.value, "0,1/18446744073709551616"),
                100 => assert_eq!(m.value, "{18: 380, 19: 20}"),
                102 => assert_eq!(m.value, "5"),
                103 => assert_eq!(m.value, "4"),
                104 => assert_eq!(m.value, "1/65"),
                106 => assert_eq!(m.value, "1"),
                116 => assert_eq!(m.value, "4/4/6"),
                _ => {}
            }
        }
    }
}

#[test]
fn ka2_host_orbits_match_registry() {
    let table =
        construction_orbits::extend(TierTable::new(Tier::G1KnownAnswers, &[]).unwrap()).unwrap();
    let mut ctx = Ctx {
        seed: 0,
        tier: Tier::G1KnownAnswers,
        site: Site::Host,
        milestone: Milestone::M1,
        workspace_root: workspace_root(),
        requested_count: None,
        target_count: None,
    };
    let ka = load();
    for (id, expected) in [
        ("KA-096", "27/162"),
        ("KA-123", "86185"),
        ("KA-124", "500500"),
        ("KA-125", "92"),
        ("KA-126", "8/6/21"),
        ("KA-127", "placements=735471,classes=24546"),
    ] {
        let entry = table
            .entries()
            .iter()
            .find(|e| e.id == format!("ka:{id}@host"))
            .unwrap();
        let row = ka.get(id).unwrap();
        assert_eq!(entry.gates, [row.owner.as_str()]);
        assert_eq!(Some(entry.milestone), Milestone::parse(&row.due));
        ctx.milestone = entry.milestone;
        let outcome = (entry.run)(&mut ctx);
        let Outcome::Pass {
            measured: Some(m),
            synthetic: true,
            ..
        } = outcome
        else {
            panic!("{id} {outcome:?}");
        };
        assert_eq!(m.value, expected, "{id}");
    }
    // A correct computation against an edited answer must fail.
    let mut rows = ka.all().to_vec();
    let row = rows.iter_mut().find(|r| r.id == "KA-123").unwrap();
    row.truth.value = toml::Value::Str(
        row.truth
            .value
            .as_str()
            .unwrap()
            .replace("86,185", "86,186"),
    );
    ctx.workspace_root = scratch("wrong-orbit");
    let file = ctx
        .workspace_root
        .join(frob_core::testkit::registry::KNOWN_ANSWERS_PATH);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(file, format_registry_toml(&rows)).unwrap();
    let entry = table
        .entries()
        .iter()
        .find(|e| e.id == "ka:KA-123@host")
        .unwrap();
    assert!(
        matches!((entry.run)(&mut ctx),Outcome::Fail{first_diff,..} if first_diff.contains("86185") && first_diff.contains("86,186"))
    );
}
