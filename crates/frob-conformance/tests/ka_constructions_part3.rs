#![deny(unsafe_code)]
//! N10-KA3 checks on the real registry and isolated negative inputs.
#[path = "support/construction_cayley.rs"]
mod construction_cayley;
#[path = "support/construction_contact.rs"]
mod construction_contact;
#[path = "support/construction_monitors.rs"]
mod construction_monitors;

use frob_conformance::{
    compendium::{
        d8,
        rat::{Rat, r, ri},
    },
    control_runner::{
        ControlEval, ControlRunnerConfig, evaluate_control_default, expect_matches,
        ka3_constructions,
    },
    controls::{
        CONTROLS_PATH, ControlReason, check_registry,
        load_and_validate_with_known_answers as load_and_validate_controls_with_ka,
        serialize_controls_file,
    },
    controls_print::{CONTROL_HISTORY_PATH, CONTROLS_PRINTOUT_PATH, print as print_controls_md},
    counterexamples::{RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory},
    gates_v0::GateRegistry,
    known_answers::{
        DerivationFile, Eligibility, ValidationOptions, check_printouts_match,
        check_row_eligible_for_gate,
        coverage::{
            CoveragePlanTime, compute_obligations_report, compute_obligations_report_from_parts,
            render_obligations_markdown_table,
        },
        format_registry_toml, is_boundary_only, is_no_stated_control, load_and_validate,
        load_derivation_file, load_plan_time_seed, parse_and_validate, parse_derivation_bytes,
    },
    oracles::{ORACLES_PATH, OracleRegister, scan_and_verify_fixtures},
    pilots::load_register,
    reasons::{HarnessReason, workspace_root},
    tiers::{Ctx, Milestone, Outcome, RunOptions, Site, Tier, TierTable, stance},
};
use frob_core::{
    id::hash_blob,
    registry::toml,
    testkit::registry::{ControlState, Controls, Counterexamples, KnownAnswers, Row, Tolerance},
};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
};

fn load() -> KnownAnswers {
    KnownAnswers::load(&workspace_root()).unwrap().0
}

/// The number of a `KA-` id, so a chapter's range is numeric: in string order the four-digit ids from KA-1000
/// on sort inside ranges such as `KA-092..=KA-141`.
fn ka_number(id: &str) -> Option<u32> {
    id.strip_prefix("KA-")?.parse().ok()
}

fn chapter(ka: &KnownAnswers) -> impl Iterator<Item = &Row> {
    ka.all()
        .iter()
        .filter(|r| matches!(ka_number(&r.id), Some(142..=190)))
}

#[test]
fn ka3_records_complete() {
    let root = workspace_root();
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    check_printouts_match(&root, ka.all(), &report).unwrap();
    let gates = GateRegistry::load(&root).unwrap();
    assert!(
        chapter(&ka)
            .map(|r| r.id.as_str())
            .eq((142..=190).map(|n| format!("KA-{n}")))
    );
    for row in chapter(&ka) {
        let id = &row.id;
        assert!(
            !row.fixture.is_empty() && !row.sites.is_empty() && !row.case.is_empty(),
            "{id}"
        );
        let gate = gates.get(&row.owner).unwrap();
        assert_eq!(gate.milestone, row.due, "{id}");
        let status = report.row(id).unwrap();
        if row.control.nc.is_empty() {
            assert!(
                status.has_state(&Eligibility::ObligationControl) && !status.is_eligible(),
                "{id}"
            );
        }
        if id == "KA-166" {
            assert!(row.label.starts_with("FACT"));
            let doc = load_derivation_file(&root, &row.derivation)
                .unwrap()
                .unwrap();
            if doc.front_matter.reread.is_none() {
                assert!(status.has_state(&Eligibility::ObligationRerun));
            }
        }
        writeln!(
            io::stdout().lock(),
            "KA3_ROW {id} {} {} {} {} eligible={} {}",
            row.tier,
            row.sites.join(","),
            row.due,
            row.owner,
            status.is_eligible(),
            row.tolerance
        )
        .unwrap();
    }
}

fn carries(row: &Row, doc: &DerivationFile) -> bool {
    let part = match row.id[3..].parse::<u16>().unwrap() {
        146..=148 => Some("N10c-01"),
        155 | 156 => Some("N10c-02"),
        166 | 167 => Some("N10c-05"),
        169 | 170 => Some("N10c-06"),
        171 => Some("N10c-07"),
        175..=177 => Some("N10c-08"),
        188 => Some("N10c-09"),
        _ => None,
    };
    let mut entries = doc
        .front_matter
        .row_entries
        .iter()
        .filter(|e| e.id == row.id);
    let Some(entry) = entries.next() else {
        return false;
    };
    let Some(carrier) = &entry.carrier else {
        return false;
    };
    let names: Vec<_> = carrier.split(',').map(str::trim).collect();
    let spec = format!("SPEC-{}", row.section);
    entries.next().is_none()
        && names.contains(&spec.as_str())
        && part.is_none_or(|p| names.contains(&p))
        && !entry.tests.is_empty()
        && entry
            .tests
            .iter()
            .all(|t| t.starts_with("frob-") && t.split("::").count() == 3)
}

#[test]
fn ka3_obligations_have_owners() {
    let root = workspace_root();
    for row in chapter(&load()) {
        let doc = load_derivation_file(&root, &row.derivation)
            .unwrap()
            .unwrap();
        assert!(carries(row, &doc), "{} {}", row.id, row.derivation);
    }
}

fn printed(row: &Row, seed: &KnownAnswers) -> bool {
    let old = seed.get(&row.id).unwrap();
    row.section == old.section
        && row.case == old.case
        && row.tier == old.tier
        && row.truth.kind == old.truth.kind
        && row.truth.value.as_str() == old.truth.value.as_str()
        && row.truth.value.as_str().is_some_and(|v| !v.is_empty())
}

#[test]
fn ka3_printed_values_unchanged() {
    let seed = load_plan_time_seed(&workspace_root()).unwrap();
    for row in chapter(&load()) {
        assert!(printed(row, &seed), "{}", row.id);
        let original = seed.get(&row.id).unwrap();
        if matches!(row.id.as_str(), "KA-147" | "KA-148" | "KA-176") {
            assert_eq!(row.sites, ["host", "referee"]);
        } else {
            assert_eq!(row.sites, original.sites, "{}", row.id);
        }
        if !is_no_stated_control(&original.control) {
            assert_eq!(row.control.text, original.control.text, "{}", row.id);
        }
    }
}

#[test]
fn ka3_owner_set_cells() {
    let seed = load_plan_time_seed(&workspace_root()).unwrap();
    let mut controls = String::new();
    let (mut tolerances, mut empty, mut unseeded) = (0, 0, 0);
    let mut resolved = 0;
    for row in chapter(&load()) {
        let original = seed.get(&row.id).unwrap();
        let n = row.id[3..].parse::<u16>().unwrap();
        let target = match n {
            148 | 161 | 162 | 168 | 173 | 176 => Tolerance::Gate(row.owner.clone()),
            171 | 177 | 184 => Tolerance::Rel("1e-9".into()),
            172 => Tolerance::Abs("1e-7".into()),
            174 | 180 => Tolerance::Rel("1e-12".into()),
            175 => Tolerance::Rel("1e-3".into()),
            178 | 185 => Tolerance::Rel("0.005".into()),
            179 | 182 | 183 => Tolerance::Rel("0.01".into()),
            181 => Tolerance::Abs("1".into()),
            187 => Tolerance::Abs("1e-10".into()),
            _ => Tolerance::Exact,
        };
        assert_eq!(row.tolerance, target, "{}", row.id);
        if original.tolerance == Tolerance::ToSet {
            resolved += 1;
            assert!(row.label.contains("TARGET"));
        }
        if is_no_stated_control(&original.control) {
            assert!(row.label.contains("TARGET"));
            controls.push_str(&format!("{}\t{}\n", row.id, row.control.text));
        }
        tolerances += usize::from(row.tolerance == Tolerance::ToSet);
        empty += usize::from(is_no_stated_control(&row.control) || is_boundary_only(&row.control));
        unseeded += usize::from(row.control.nc.is_empty());
    }
    // Independent BLAKE3 of the 22 owner cells in N10-KA3, excluding
    // the attribution markers carried in the derivation front matter.
    assert_eq!((resolved, controls.lines().count()), (17, 22));
    assert_eq!(
        hash_blob(controls.as_bytes()).to_hex(),
        "f2903f4cf1a8b6841b52cc51f03c53178015ab2e7ac05297fe35be549535b307"
    );
    writeln!(
        io::stdout().lock(),
        "KA3_COUNTS {tolerances} {empty} {unseeded}"
    )
    .unwrap();
    assert_eq!((tolerances, empty, unseeded), (0, 0, 0));
}

#[test]
fn ka3_gauntlet_counts_follow_the_registry() {
    let root = workspace_root();
    let live = compute_obligations_report(&root, "M1").unwrap();
    live.check_coverage_reconciliation().unwrap();
    let seed = load_plan_time_seed(&root).unwrap();
    let printed = compute_obligations_report_from_parts(
        &root,
        Milestone::M1,
        &CoveragePlanTime::load(&root).unwrap(),
        seed.all(),
        &[],
        0,
        0,
    )
    .unwrap();
    let before = render_obligations_markdown_table(&printed);
    let after = render_obligations_markdown_table(&live);
    for (block, tolerances, controls) in [
        ("N10-KA1 KA-037..KA-091", 23, 27),
        ("N10-KA2 KA-092..KA-141", 7, 23),
        ("N10-KA3 KA-142..KA-190", 17, 22),
    ] {
        let matches = |s: &str, t: usize, c: usize| {
            let line = format!("- {block} open_tolerances={t} open_controls={c}");
            s.lines().filter(|&l| l == line).count() == 1
        };
        assert!(matches(&before, tolerances, controls), "{block}");
        assert!(matches(&after, 0, 0), "{block}");
    }
}

fn caught(name: &str, path: &Path) {
    writeln!(io::stdout().lock(), "KA3_REJECT {name} {}", path.display()).unwrap();
}

#[test]
fn ka3_not_counted_while_open() {
    let root = workspace_root();
    let opts = ValidationOptions::for_root(&root);
    let ka = load();
    let seed = load_plan_time_seed(&root).unwrap();
    let scratch = std::env::var_os("FROB_KA_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from)
        .join(format!(
            "ka3-{}-{}",
            std::process::id(),
            std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
        ));
    fs::create_dir_all(&scratch).unwrap();
    for plant in ["clean", "duplicate", "printed-edit", "to-set-eligible"] {
        let mut rows = ka.all().to_vec();
        let row = rows.iter_mut().find(|r| r.id == "KA-171").unwrap();
        match plant {
            "duplicate" => row.id = "KA-172".into(),
            "printed-edit" => row.truth.value = toml::Value::Str("ratio 1 : sqrt(8)".into()),
            "to-set-eligible" => row.tolerance = Tolerance::ToSet,
            _ => {}
        }
        let path = scratch.join(format!("{plant}.toml"));
        fs::write(&path, format_registry_toml(&rows)).unwrap();
        let result = parse_and_validate(&fs::read(&path).unwrap(), &opts);
        if plant == "duplicate" {
            let e = result.unwrap_err();
            assert_eq!(e.reason, Some(HarnessReason::Reused), "{e}");
            assert_eq!(e.row.as_deref(), Some("KA-172"));
        } else {
            let (copy, report) = result.unwrap();
            let row = copy.get("KA-171").unwrap();
            assert_eq!(printed(row, &seed), plant != "printed-edit");
            let status = report.row(&row.id).unwrap();
            assert_eq!(
                status.has_state(&Eligibility::ObligationTolerance),
                plant == "to-set-eligible"
            );
            if plant == "to-set-eligible" {
                assert!(!status.is_eligible() && check_row_eligible_for_gate(row, status).is_err());
                let mut forged = status.clone();
                forged.eligibility = Eligibility::Eligible;
                forged.states = vec![Eligibility::Eligible];
                assert!(forged.is_eligible() && check_row_eligible_for_gate(row, &forged).is_err());
            }
        }
        if plant != "clean" {
            caught(plant, &path);
        }
    }
    let row = ka.get("KA-171").unwrap();
    let path = scratch.join("owner-missing.md");
    let doc = fs::read_to_string(root.join(&row.derivation)).unwrap();
    fs::write(&path, doc.replacen("SPEC-C-35, N10c-07", "SPEC-C-35", 1)).unwrap();
    let parsed = parse_derivation_bytes(&fs::read(&path).unwrap(), &row.derivation).unwrap();
    assert!(parsed.front_matter.serves_row(row) && !carries(row, &parsed));
    caught("owner-missing", &path);
}

fn observation(
    ka: &KnownAnswers,
    table: &TierTable,
    id: &str,
    site: Site,
) -> Result<String, String> {
    let row = ka.get(id).unwrap();
    let entry = table.get(&format!("ka:{id}@{}", site.as_str())).unwrap();
    assert_eq!(entry.site, site);
    assert_eq!(entry.gates, [row.owner.as_str()]);
    assert_eq!(Tier::parse(&row.tier), Some(table.tier()));
    assert_eq!(Milestone::parse(&row.due), Some(entry.milestone));
    assert!(row.sites.iter().any(|s| s == site.as_str()));
    let mut ctx = Ctx {
        seed: RunOptions::from_env().seed,
        tier: table.tier(),
        site,
        milestone: entry.milestone,
        workspace_root: workspace_root(),
        requested_count: None,
        target_count: None,
    };
    let result = (entry.run)(&mut ctx);
    let Outcome::Pass {
        measured: Some(m),
        synthetic: true,
        ..
    } = result
    else {
        return Err(format!("{id} at {site:?}, seed {}: {result:?}", ctx.seed));
    };
    assert!(m.met && !m.value.is_empty());
    writeln!(
        io::stdout().lock(),
        "KA3_OBS {id}@{} {}",
        site.as_str(),
        m.value
    )
    .unwrap();
    Ok(m.value)
}

#[test]
fn ka3_stance_witnesses() -> Result<(), String> {
    let ka = load();
    let table = stance::extend(TierTable::new(Tier::G1KnownAnswers, &[]).unwrap()).unwrap();
    for (id, site, value) in [
        ("KA-157", Site::Auditor, "3/14"),
        ("KA-158", Site::Auditor, "165"),
        ("KA-159", Site::Host, "175"),
        ("KA-160", Site::Auditor, "30,-60,0"),
    ] {
        let row = ka.get(id).unwrap();
        assert_eq!(row.fixture, "stance-family");
        assert_eq!(row.derivation, ka.get("KA-019").unwrap().derivation);
        assert_eq!(observation(&ka, &table, id, site)?, value);
    }
    Ok(())
}

#[test]
fn monitor_gate_replays_closed_windows_without_claiming_the_full_campaign() {
    use frob_conformance::{
        compendium::d7::{self, Robustness},
        tiers::select_entries,
    };
    let trace = [ri(1), ri(2), ri(-3)];
    let (mut values, _) = d7::always_future_streaming_deque(&trace, 1);
    let check = |values: &[Robustness]| construction_monitors::compare_windows(&trace, 1, values);
    check(&values).expect("closed windows");
    assert!(check(&values[..2]).is_err());
    // Truncating the final window would report its only sample as a verdict.
    values[2] = Robustness::Known(ri(-3));
    assert!(check(&values).unwrap_err().contains("tick=2"));
    values[2] = Robustness::Undetermined;
    values[1] = Robustness::Known(ri(2));
    assert!(check(&values).unwrap_err().contains("tick=1"));

    let tier = Tier::G5Determinism;
    let table = construction_monitors::extend(TierTable::new(tier, &[]).unwrap()).unwrap();
    let opts = RunOptions {
        filter: Some("GATE-ARENA-03".into()),
        milestone: Milestone::M1,
        ..RunOptions::from_env()
    };
    let selected = select_entries(&table, &opts).expect("arena gate");
    assert_eq!(selected.entries.len(), 1);
    let entry = &selected.entries[0];
    assert_eq!(entry.site, Site::Host);
    for seed in [0, 19, u64::MAX] {
        let mut ctx = Ctx {
            seed,
            tier,
            site: entry.site,
            milestone: entry.milestone,
            workspace_root: workspace_root(),
            requested_count: None,
            target_count: None,
        };
        let result = (entry.run)(&mut ctx);
        assert!(
            matches!(&result, Outcome::Obligation{reason} if reason.contains("KA-597")),
            "{result:?}"
        );
    }
}

#[test]
fn ka3_monitor_and_contact_witnesses() -> Result<(), String> {
    let ka = load();
    let monitors =
        |tier| construction_monitors::extend(TierTable::new(tier, &[]).unwrap()).unwrap();
    let g0 = construction_contact::extend(monitors(Tier::G0Laws)).unwrap();
    let g1 = monitors(Tier::G1KnownAnswers);
    let g3 = monitors(Tier::G3Metamorphic);
    for (id, table, site, expected) in [
        ("KA-149", &g1, Site::Host, "1/5,3/2"),
        ("KA-150", &g1, Site::Host, "1280"),
        ("KA-151", &g1, Site::Host, "Undetermined"),
        ("KA-152", &g3, Site::Host, "45"),
        ("KA-153", &g1, Site::Auditor, "149/100"),
        ("KA-154", &g1, Site::Auditor, "2943/3125"),
        ("KA-155", &g1, Site::Host, "1,1/2"),
        ("KA-156", &g0, Site::Auditor, "false,true"),
        ("KA-176", &g0, Site::Host, "1000"),
        ("KA-180", &g0, Site::Host, "27"),
    ] {
        assert_eq!(observation(&ka, table, id, site)?, expected, "{id}");
    }
    Ok(())
}

#[test]
fn ka3_cayley_differential() -> Result<(), String> {
    let table = construction_cayley::extend(TierTable::new(Tier::G0Laws, &[]).unwrap()).unwrap();
    let value = observation(&load(), &table, "KA-172", Site::Host)?
        .parse::<f64>()
        .map_err(|e| e.to_string())?;
    assert!((0.0..=1e-7).contains(&value));
    Ok(())
}

fn rounded_root(square: Rat, digits: i64, scale: i64) {
    assert!(r(2 * digits - 1, 2 * scale).powu(2) < square);
    assert!(square < r(2 * digits + 1, 2 * scale).powu(2));
}

#[test]
fn ka3_arithmetic_spot_checks() {
    let ka = load();
    for (id, fragment) in [
        ("KA-153", "50.5 ms"),
        ("KA-154", "0.94176"),
        ("KA-155", "(1, 0.5)"),
        ("KA-157", "3/14"),
        ("KA-158", "165"),
        ("KA-160", "(30, −60, 0)"),
        ("KA-167", "0.157671"),
        ("KA-169", "0.0625"),
        ("KA-171", "0.0894"),
        ("KA-179", "3πR/16"),
        ("KA-183", "10 ms"),
        ("KA-185", "35.8"),
        ("KA-188", "0.9"),
    ] {
        assert!(
            ka.get(id)
                .unwrap()
                .truth
                .value
                .as_str()
                .unwrap()
                .contains(fragment),
            "{id}"
        );
    }
    let kinetic = r(1, 2) * ri(8) * r(4, 10).powu(2);
    let work = ri(20) * r(25, 1000);
    let cap = ri(50) * r(40, 1000);
    assert_eq!(kinetic, r(64, 100));
    assert_eq!(work, r(1, 2));
    assert_eq!(cap, ri(2));
    let base = kinetic + r(1, 4) + r(1, 10);
    assert_eq!(base.clone() + work, r(149, 100));
    let available = cap - base;
    assert_eq!(available.clone() / ri(20), r(505, 10000));
    assert_eq!((available - r(1, 10)) / ri(20), r(455, 10000));
    assert_eq!(ri(8) * r(981, 100) * r(12, 1000), r(94176, 100000));
    let clipped = [r(5, 4), r(1, 4)].map(|v| v.min(ri(1)));
    assert_eq!(clipped, [ri(1), r(1, 4)]);
    assert!(&clipped[0] + &clipped[1] < r(3, 2));
    let diff = |b: Rat| ri(90) + ri(15) / b;
    assert_eq!(diff(r(3, 14)), ri(160));
    assert_eq!(diff(r(1, 5)), ri(165));
    let moments = [ri(60), ri(30)];
    assert_eq!(
        [moments[1].clone(), ri(0) - moments[0].clone(), ri(0)],
        [ri(30), ri(-60), ri(0)]
    );
    rounded_root(ri(8), 2828, 1000);
    assert_eq!(ri(360) / ri(48) / ri(2), r(375, 100));
    assert!(ri(1) + ri(4) <= r(7, 2) + ri(3));
    // Compare (13 - 3 sqrt(17))/4 to both rounding endpoints.
    let squared = |alpha: Rat| (ri(13) - ri(4) * alpha).powu(2);
    assert!(squared(r(315341, 2_000_000)) > ri(153));
    assert!(squared(r(315343, 2_000_000)) < ri(153));
    let high = r(1000, 16000);
    let low = r(1_000_000, 2_000_000);
    assert_eq!(low, r(1, 2));
    assert_eq!(high, r(625, 10000));
    assert_eq!(&high / &(&low + &high), r(1, 9));
    assert_eq!(r(894, 10000) / r(447, 10000), ri(2));
    assert_eq!(ri(2).powu(3), ri(8));
    assert_ne!(ri(2).powu(2), ri(8));
    rounded_root(r(1, 500), 447, 10000);
    rounded_root(r(4, 500), 894, 10000);
    assert_eq!(r(1, 500) + r(4, 500), r(1, 10).powu(2));
    assert_eq!(ri(2) - r(6, 10) * r(24525, 100000), r(185285, 100000));
    assert_eq!(r(2, 3) * ri(3), ri(2));
    // A rational enclosure of pi fixes the rounded Hertz radius.
    assert!(r(3, 16) * r(314159, 100000) > r(5885, 10000));
    assert!(r(3, 16) * r(314160, 100000) < r(5895, 10000));
    assert_eq!(r(10, 1000) / ri(1), r(1, 100));
    rounded_root(r(1, 2) / r(39, 100000), 358, 10);
    assert_eq!(
        [r(1, 2), ri(1), r(3, 2)]
            .each_ref()
            .map(d8::friction_law_mu2),
        [r(1, 2), r(7, 10), r(9, 10)]
    );
}

#[test]
fn ka3_seeded_controls_pass_bd025_loader() {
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
        gates: gates.clone(),
        rule_gates,
        seed_map: SeedMap::load(&root).unwrap().0,
        existing_findings: SeedFindings::load(&root).unwrap().0,
        pilots: Some(&pilots),
    })
    .unwrap();

    let ka3_controls: Vec<_> = seeded
        .controls
        .iter()
        .filter(|c| matches!(ka_number(&c.seed), Some(142..=190)))
        .cloned()
        .collect();
    assert!(!ka3_controls.is_empty(), "N10-KA3 must seed controls");

    let serialized = serialize_controls_file(&ka3_controls);
    load_and_validate_controls_with_ka(
        &serialized,
        CONTROLS_PATH,
        None,
        &gates,
        Some(&known),
        &root,
    )
    .unwrap_or_else(|findings| {
        let rendered: Vec<String> = findings.iter().map(ToString::to_string).collect();
        panic!(
            "BD-025 rejected seeded N10-KA3 controls:\n{}",
            rendered.join("\n")
        );
    });

    for id in ["KA-153", "KA-158"] {
        let mut ctrl = ka3_controls
            .iter()
            .find(|c| c.seed == id)
            .unwrap_or_else(|| panic!("{id} must have a seeded control"))
            .clone();
        assert!(
            ctrl.removed_check
                .as_deref()
                .is_some_and(|s| !s.trim().is_empty()),
            "{id} must carry removed_check for BD-025 Rule 5"
        );
        ctrl.removed_check = None;
        let stripped = serialize_controls_file(&[ctrl]);
        let errs = load_and_validate_controls_with_ka(
            &stripped,
            CONTROLS_PATH,
            None,
            &gates,
            Some(&known),
            &root,
        )
        .expect_err("stripping removed_check from KA-153/KA-158 must trip Rule 5");
        assert!(
            errs.iter()
                .any(|f| f.reason == ControlReason::BoundaryNotControl),
            "{id} without removed_check expected boundary-not-control, got {errs:?}"
        );
    }
}

#[test]
fn ka3_all_49_controls_registered_and_19_m1_caught_honestly() {
    let root = workspace_root();
    let (ka, report) = load_and_validate(&root, &ValidationOptions::for_root(&root)).unwrap();
    let (controls, _) = Controls::load(&root).unwrap();
    let gates = GateRegistry::load(&root).unwrap();

    // Live registry & CONTROLS.md printout agree byte-for-byte.
    let reg_report = check_registry(&gates, &controls);
    assert!(
        reg_report.is_ok(),
        "live check_registry failed:\n{}",
        reg_report.format_summary()
    );
    let printed_controls = print_controls_md(
        &fs::read(root.join(CONTROLS_PATH)).unwrap(),
        &fs::read(root.join(CONTROL_HISTORY_PATH)).unwrap(),
    )
    .unwrap();
    assert_eq!(
        fs::read_to_string(root.join(CONTROLS_PRINTOUT_PATH)).unwrap(),
        printed_controls,
        "docs/registers/CONTROLS.md must match controls.toml byte-for-byte"
    );

    let cfg = ControlRunnerConfig::new(root.clone(), Milestone::M1);
    let mut m1_checked = 0usize;
    let mut total_checked = 0usize;

    for row in chapter(&ka) {
        total_checked += 1;
        assert_eq!(
            row.control.nc.len(),
            1,
            "{}: expected 1 registered NC control",
            row.id
        );
        let nc_id = &row.control.nc[0];
        let ctrl = controls
            .get(nc_id)
            .unwrap_or_else(|| panic!("{}: control `{nc_id}` missing from controls.toml", row.id));
        assert_eq!(ctrl.seed, row.id);
        assert!(
            ctrl.gate.iter().any(|g| g == &row.owner),
            "{nc_id} must list owner gate {}",
            row.owner
        );
        let gate = gates.get(&row.owner).unwrap();
        assert!(
            gate.controls.iter().any(|c| c == nc_id),
            "gate {} must list {nc_id}",
            row.owner
        );

        let status = report.row(&row.id).unwrap();
        assert!(
            !status.has_state(&Eligibility::ObligationControl),
            "{} must have zero control obligation once {nc_id} is registered",
            row.id
        );

        if row.due == "M1" {
            m1_checked += 1;
            assert!(
                status.is_eligible(),
                "M1 row {} must be eligible, got {:?}",
                row.id,
                status.states
            );
            assert_eq!(
                ctrl.state,
                ControlState::Runnable,
                "M1 control {nc_id} ({}) must be runnable",
                row.id
            );

            // Planted fixture must fail with matching observable.
            let eval = evaluate_control_default(ctrl, &row.owner, &cfg);
            let ControlEval::Failed { observed } = eval else {
                panic!(
                    "M1 control {nc_id} ({}) expected Failed, got {eval:?}",
                    row.id
                );
            };
            assert!(
                expect_matches(&ctrl.expect, &observed),
                "M1 control {nc_id} ({}) observed `{observed}` did not match expect `{}`",
                row.id,
                ctrl.expect
            );

            // Clean unplanted twin must NOT fail (proving zero hard-coded catches).
            let leaf = ctrl
                .target
                .strip_prefix("frob-conformance::control_runner::ka3_constructions::")
                .unwrap_or_else(|| {
                    panic!(
                        "{nc_id} target `{}` missing ka3_constructions prefix",
                        ctrl.target
                    )
                });
            let clean_fixture = format!(
                "# synthetic\nfixture_kind = \"synthetic\"\nka = \"{}\"\nmode = \"clean\"\n",
                row.id
            );
            let clean_eval = ka3_constructions::evaluate(&root, leaf, &clean_fixture);
            assert!(
                matches!(clean_eval, ControlEval::DidNotFail { .. }),
                "M1 control {nc_id} ({}) clean twin must not fail, got {clean_eval:?}",
                row.id
            );
        }
    }

    assert_eq!(total_checked, 49);
    assert_eq!(m1_checked, 19);
}

#[test]
fn ka3_synthetic_fixtures_accepted_and_unknown_rejected_by_oracle_scanner() {
    use std::time::{SystemTime, UNIX_EPOCH};

    let root = workspace_root();
    let reg = OracleRegister::load(&root).expect("load live oracles.toml");
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock after epoch")
        .as_nanos();
    let base = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("ka3-oracle-scan-{}-{nanos}", std::process::id()));

    // Clean scratch workspace holding only oracles.toml + the 19 live ka3_controls fixtures.
    let clean_ws = base.join("clean");
    let clean_reg = clean_ws.join(ORACLES_PATH);
    fs::create_dir_all(clean_reg.parent().unwrap()).unwrap();
    fs::copy(root.join(ORACLES_PATH), &clean_reg).unwrap();
    let live_dir = root.join("crates/frob-conformance/fixtures/ka3_controls");
    let scratch_dir = clean_ws.join("crates/frob-conformance/fixtures/ka3_controls");
    fs::create_dir_all(&scratch_dir).unwrap();
    let mut count = 0usize;
    for entry in fs::read_dir(&live_dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_file() {
            fs::copy(&path, scratch_dir.join(path.file_name().unwrap())).unwrap();
            count += 1;
        }
    }
    assert_eq!(
        count, 19,
        "expected exactly 19 ka3_controls synthetic fixtures"
    );

    let scanned = scan_and_verify_fixtures(&clean_ws, &reg).unwrap_or_else(|errs| {
        let rendered: Vec<String> = errs.iter().map(ToString::to_string).collect();
        panic!(
            "all 19 live ka3_controls fixtures must be accepted as synthetic non-oracle fixtures:\n{}",
            rendered.join("\n")
        );
    });
    assert!(
        scanned.is_empty(),
        "synthetic ka3_controls fixtures must not be admitted as oracle fixtures"
    );

    // Negative 1: an unregistered file in ka3_controls must still fail the oracle scanner.
    let unknown_ws = base.join("unknown");
    let unknown_reg = unknown_ws.join(ORACLES_PATH);
    fs::create_dir_all(unknown_reg.parent().unwrap()).unwrap();
    fs::copy(root.join(ORACLES_PATH), &unknown_reg).unwrap();
    let unknown_dir = unknown_ws.join("crates/frob-conformance/fixtures/ka3_controls");
    fs::create_dir_all(&unknown_dir).unwrap();
    fs::write(
        unknown_dir.join("ka_999.toml"),
        "# synthetic\nfixture_kind = \"synthetic\"\nka = \"KA-999\"\nmode = \"planted\"\n",
    )
    .unwrap();
    let errs = scan_and_verify_fixtures(&unknown_ws, &reg).expect_err(
        "unregistered file under fixtures/ka3_controls/ must fail scan_and_verify_fixtures",
    );
    assert!(
        errs.iter().any(|e| e.to_string().contains("ka_999.toml")),
        "expected error naming ka_999.toml, got {errs:?}"
    );

    // Negative 2: counterfeit `kind = "synthetic"` on a registered path must fail the scanner.
    let counterfeit_ws = base.join("counterfeit");
    let counterfeit_reg = counterfeit_ws.join(ORACLES_PATH);
    fs::create_dir_all(counterfeit_reg.parent().unwrap()).unwrap();
    fs::copy(root.join(ORACLES_PATH), &counterfeit_reg).unwrap();
    let counterfeit_dir = counterfeit_ws.join("crates/frob-conformance/fixtures/ka3_controls");
    fs::create_dir_all(&counterfeit_dir).unwrap();
    fs::write(
        counterfeit_dir.join("ka_149.toml"),
        "# synthetic\nkind = \"synthetic\"\nka = \"KA-149\"\nmode = \"planted\"\n",
    )
    .unwrap();
    let errs = scan_and_verify_fixtures(&counterfeit_ws, &reg).expect_err(
        "registered ka3_controls path declaring `kind` must fail scan_and_verify_fixtures",
    );
    assert!(
        errs.iter().any(|e| e.to_string().contains("ka_149.toml")),
        "expected error naming ka_149.toml, got {errs:?}"
    );
}
