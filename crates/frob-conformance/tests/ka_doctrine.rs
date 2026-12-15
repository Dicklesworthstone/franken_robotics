#![deny(unsafe_code)]
//! N09-KA. Verify the registry, recompute the host quantities, then exercise
//! the eligibility transitions on private copies without appending a receipt.
#[path = "support/ka_doctrine.rs"]
pub mod doctrine;

use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use doctrine::{CASES, Case};
use frob_conformance::counterexamples::{
    RuleGates, SeedFindings, SeedInput, SeedMap, seed_in_memory,
};
use frob_conformance::gates_v0::GateRegistry;
use frob_conformance::known_answers::{
    Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions, check_printouts_match,
    format_registry_toml, load_and_validate, load_derivation_file, validate_rows,
};
use frob_conformance::pilots::{
    self, PILOTS_PATH, PilotRegister, PilotStatus, RerunStatus, ResultValue, load_register,
    rerun_status_in,
};
use frob_conformance::tiers::{Ctx, Milestone, Outcome, Site, builtins};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{Controls, Counterexamples, KnownAnswers, Row, Tolerance};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

#[test]
fn ka_records_complete() {
    let ws = root();
    let pilots = load_register(&ws).unwrap();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    check_printouts_match(&ws, ka.all(), &report).unwrap();
    let mut eligible = 0;
    let mut pending = 0;
    for case in &CASES {
        let row = ka.get(case.id).unwrap();
        assert_eq!(ka.all().iter().filter(|r| r.id == case.id).count(), 1);
        assert_eq!(row.owner, "GATE-GAUNT-08");
        assert_eq!(row.due, "M0");
        assert!(row.section.starts_with("§9 ") && !row.case.trim().is_empty());
        assert!(!row.control.text.trim().is_empty());
        assert_eq!(
            row.tolerance,
            if case.id == "KA-035" {
                Tolerance::PrintedDigits(4)
            } else {
                Tolerance::Exact
            }
        );
        case.verify_source(&ws, row).unwrap();
        let doc = load_derivation_file(&ws, &row.derivation).unwrap().unwrap();
        let entry = doc
            .front_matter
            .row_entries
            .iter()
            .find(|e| e.id == case.id)
            .unwrap();
        assert!(entry.tests.iter().any(|t| t.starts_with("ka_doctrine::")));
        let binding = if case.id == "KA-036" {
            "N10b-08"
        } else {
            "N09-KA"
        };
        assert!(entry.carrier.as_deref().unwrap().contains(binding));
        assert_eq!(pilots.get(case.pilot).unwrap().bead, case.owner);
        let status = rerun_status_in(&pilots, case.pilot, Some(&ws), None).unwrap();
        let result = report.row(case.id).unwrap();
        assert!(!result.has_state(&Eligibility::ObligationDerivation));
        let needs_rerun = status != RerunStatus::Reproduced;
        assert_eq!(result.has_state(&Eligibility::ObligationRerun), needs_rerun);
        assert!(!needs_rerun || !result.is_eligible());
        eligible += usize::from(result.is_eligible());
        pending += usize::from(needs_rerun);
        let states = result
            .states
            .iter()
            .map(Eligibility::label)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(io::stdout().lock(),
            "DOCTRINE {} tier={} sites={} eligibility={} states=[{}] pilot={} status={} tolerance={} truth={}",
            case.id, row.tier, row.sites.join(","), result.eligibility.label(), states, case.pilot, status, row.tolerance, case.truth).unwrap();
    }
    writeln!(
        io::stdout().lock(),
        "DOCTRINE_TOTAL eligible={eligible} pending_rerun={pending}"
    )
    .unwrap();
}

fn recompute(case: &Case) {
    let ws = root();
    let pilots = load_register(&ws).unwrap();
    let (rows, _) = KnownAnswers::load(&ws).unwrap();
    case.verify_source(&ws, rows.get(case.id).unwrap()).unwrap();
    let measured = (case.check)(pilots.get(case.pilot).unwrap()).unwrap();
    writeln!(io::stdout().lock(), "HOST {} {measured}", case.id).unwrap();
}

#[test]
fn ka033_hand_optimum() {
    recompute(&CASES[0]);
}

#[test]
fn ka034_counts_recorded() {
    recompute(&CASES[1]);
}

#[test]
fn ka035_values_recorded() {
    recompute(&CASES[2]);
}

#[test]
fn ka036_hand_bound() {
    recompute(&CASES[3]);
}

#[test]
fn fixture_names_shared() {
    let (rows, _) = KnownAnswers::load(&root()).unwrap();
    for (case, (target, fixture)) in CASES.iter().zip([
        ("KA-019", "stance-family"),
        ("KA-018", "boundary-screen-65536"),
        ("", "wheel-loop"),
        ("KA-026", "docking-fixture"),
    ]) {
        let row = rows.get(case.id).unwrap();
        assert_eq!(row.fixture, fixture);
        assert_eq!(row.same_as, target);
        assert_eq!(row.derivation, format!("docs/derivations/{fixture}.md"));
        if !target.is_empty() {
            let original = rows.get(target).unwrap();
            assert!(original.id < row.id);
            assert_eq!(row.fixture, original.fixture);
            assert_eq!(row.derivation, original.derivation);
        }
    }
}

#[test]
fn numbered_selectors() {
    let ws = root();
    let (rows, _) = KnownAnswers::load(&ws).unwrap();
    let g1 = doctrine::extend(builtins::g1_table().unwrap()).unwrap();
    let g2 = doctrine::extend(builtins::g2_table().unwrap()).unwrap();
    for case in &CASES {
        let row = rows.get(case.id).unwrap();
        let (table, tier) = if case.id == "KA-033" {
            (&g2, "G2")
        } else {
            (&g1, "G1")
        };
        assert_eq!(row.tier, tier);
        let prefix = format!("ka:{}@", case.id);
        let entries = table
            .entries()
            .iter()
            .filter(|entry| entry.id.starts_with(&prefix));
        let mut sites = Vec::new();
        for entry in entries {
            assert!(!entry.gates.contains(&"GATE-GAUNT-08"));
            sites.push(entry.site.as_str());
            let mut ctx = Ctx {
                seed: 0,
                tier: table.tier(),
                site: entry.site,
                milestone: Milestone::M0,
                workspace_root: ws.clone(),
                requested_count: None,
                target_count: None,
            };
            let outcome = (entry.run)(&mut ctx);
            match outcome {
                Outcome::Obligation { reason }
                    if !matches!(entry.site, Site::Cuda | Site::Metal) =>
                {
                    assert!(reason.contains(case.pilot), "{reason}");
                    if entry.site != Site::Host {
                        assert!(reason.contains("unbound"), "{reason}");
                    }
                }
                Outcome::Skipped { why } if matches!(entry.site, Site::Cuda | Site::Metal) => {
                    assert!(why.contains("unavailable"))
                }
                other => panic!("{} unexpected result {other:?}", entry.id),
            }
        }
        assert_eq!(sites, row.sites);
    }
}

// Use the real N38b-05 allocation and gate resolution. The test owns no NC identifiers.
fn seeded(ws: &Path, pilots: &PilotRegister) -> Vec<Row> {
    let gates = GateRegistry::load(ws).unwrap();
    let (mut rule_gates, exists) = RuleGates::load(ws).unwrap();
    if !exists {
        rule_gates = RuleGates::derive_from_workspace(ws, &gates);
    }
    let output = seed_in_memory(SeedInput {
        root: ws,
        counterexamples: Counterexamples::load(ws).unwrap().0,
        known_answers: KnownAnswers::load(ws).unwrap().0,
        controls: Controls::load(ws).unwrap().0,
        gates,
        rule_gates,
        seed_map: SeedMap::load(ws).unwrap().0,
        existing_findings: SeedFindings::load(ws).unwrap().0,
        pilots: Some(pilots),
    })
    .unwrap();
    for case in &CASES {
        let row = output
            .known_answers
            .iter()
            .find(|r| r.id == case.id)
            .unwrap();
        assert!(!row.control.nc.is_empty(), "{}", case.id);
        for nc in &row.control.nc {
            let control = output.controls.iter().find(|c| c.id == *nc).unwrap();
            assert!(control.gate.contains(&row.owner), "{} {nc}", case.id);
        }
    }
    output.known_answers
}

fn scratch(tag: &str) -> (PathBuf, Vec<Row>, PilotRegister) {
    let ws = root();
    let base = std::env::var_os("FROB_DOCTRINE_SCRATCH").map_or_else(
        || PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("ka_doctrine"),
        PathBuf::from,
    );
    fs::create_dir_all(&base).unwrap();
    let now = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
    let dir = base.join(format!("{tag}-{}-{now}", std::process::id()));
    fs::create_dir(&dir).unwrap();
    let path = dir.join(PILOTS_PATH);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    writeln!(io::stdout().lock(), "SCRATCH {tag} {}", dir.display()).unwrap();
    fs::copy(ws.join(PILOTS_PATH), &path).unwrap();
    let pilots = load_register(&ws).unwrap();
    fs::create_dir_all(dir.join(pilots::RECEIPTS_PILOTS_DIR)).unwrap();
    for result in pilots.pilots.iter().flat_map(|p| &p.results) {
        let digest = result.receipt_hash().unwrap();
        let rel = format!("receipts/pilots/{digest}.json");
        fs::copy(ws.join(&rel), dir.join(&rel)).unwrap();
    }
    fs::copy(ws.join(KNOWN_ANSWERS_PATH), dir.join(KNOWN_ANSWERS_PATH)).unwrap();
    let (rows, _) = KnownAnswers::load(&dir).unwrap();
    let copy = load_register(&dir).unwrap();
    (dir, rows.all().to_vec(), copy)
}

// Synthetic transition inputs only. No scratch result is appended to the live
// register or used as evidence. The status function checks each measured field.
fn plant_result(
    dir: &Path,
    original: &PilotRegister,
    case: &Case,
    status: PilotStatus,
) -> PilotRegister {
    let mut pilots = original.clone();
    let template = pilots
        .get("PILOT-PT-01")
        .unwrap()
        .results
        .iter()
        .find(|r| pilots::result_is_cited_revision(r))
        .unwrap()
        .clone();
    let rec = pilots.get_mut(case.pilot).unwrap();
    rec.status = status;
    rec.results.clear();
    if status != PilotStatus::Registered {
        let mut result = template;
        result.synthetic = true;
        result.bead = Some(case.owner.to_owned());
        result.environment = "N09-KA synthetic transition only".into();
        result.commands = vec!["ka_doctrine synthetic transition".to_owned()];
        result.protocol_blake3 = rec.protocol.blake3.clone();
        result.ledger_seq = None;
        let input = format!(
            r#"{{"synthetic":true,"test":"N09-KA","pilot":"{}","verdict":"{}"}}"#,
            case.pilot,
            status.as_str()
        );
        let digest = hash_blob(input.as_bytes()).to_hex();
        fs::write(dir.join(format!("receipts/pilots/{digest}.json")), input).unwrap();
        result.receipt = format!("blake3:{digest}");
        result.verdict = status;
        result.values = rec
            .expected
            .iter()
            .map(|v| ResultValue {
                name: v.name.clone(),
                observed: v.value.clone(),
                expected: v.value.clone(),
                kind: v.kind.clone(),
            })
            .collect();
        if status == PilotStatus::Differs {
            result.values[0].observed = "99999".into();
        }
        rec.results.push(result);
    }
    fs::write(dir.join(PILOTS_PATH), pilots.to_canonical_toml()).unwrap();
    load_register(dir).unwrap()
}

#[test]
fn rerun_gate() {
    let ws = root();
    let (dir, _, original) = scratch("rerun-gate");
    let rows = seeded(&ws, &original);
    fs::write(dir.join(KNOWN_ANSWERS_PATH), format_registry_toml(&rows)).unwrap();
    let (seeded_registry, _) = KnownAnswers::load(&dir).unwrap();
    let rows = seeded_registry.all();
    for case in &CASES {
        for (status, expected) in [
            (PilotStatus::Registered, RerunStatus::NotRun),
            (PilotStatus::Differs, RerunStatus::Differs),
            (PilotStatus::Reproduced, RerunStatus::Reproduced),
        ] {
            let pilots = plant_result(&dir, &original, case, status);
            assert_eq!(
                rerun_status_in(&pilots, case.pilot, Some(&ws), None),
                Some(expected)
            );
            let mut opts = ValidationOptions::for_root(&ws);
            opts.pilots = Some(&pilots);
            let report = validate_rows(rows, &opts).unwrap();
            let row = report.row(case.id).unwrap();
            assert_eq!(
                row.is_eligible(),
                status == PilotStatus::Reproduced,
                "{row:?}"
            );
            assert_eq!(
                row.has_state(&Eligibility::ObligationRerun),
                !row.is_eligible()
            );
            assert_eq!(row.is_unreconciled(), status == PilotStatus::Differs);
        }
    }
}

#[test]
fn id_control_and_fixture_mutations() {
    let ws = root();
    let (ka, _) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    let opts = ValidationOptions::for_root(&ws);
    let mut rows = ka.all().to_vec();
    let pos = rows.iter().position(|r| r.id == "KA-033").unwrap();
    rows[pos].id = "KA-032".into();
    assert!(validate_rows(&rows, &opts).is_err());
    rows[pos] = ka.all()[pos].clone();
    rows[pos].same_as = "KA-018".into();
    assert!(validate_rows(&rows, &opts).is_err());
    let mut rows = seeded(&ws, &load_register(&ws).unwrap());
    let pos = rows.iter().position(|r| r.id == "KA-033").unwrap();
    assert!(
        !validate_rows(&rows, &opts)
            .unwrap()
            .row("KA-033")
            .unwrap()
            .has_state(&Eligibility::ObligationControl)
    );
    rows[pos].control.text.clear();
    let report = validate_rows(&rows, &opts).unwrap();
    assert!(
        report
            .row("KA-033")
            .unwrap()
            .has_state(&Eligibility::ObligationControl)
    );
}

#[test]
fn no_pilot_record() {
    let (dir, rows, _) = scratch("no-pilot-record");
    let case = &CASES[0];
    let row = rows.iter().find(|r| r.id == case.id).unwrap();
    let file = dir.join(&row.derivation);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    let clean = fs::read_to_string(root().join(&row.derivation)).unwrap();
    fs::write(&file, &clean).unwrap();
    case.verify_source(&dir, row).unwrap();
    fs::write(
        file,
        clean.replacen(&format!("pilot = \"{}\"", case.pilot), "", 1),
    )
    .unwrap();
    let error = case.verify_source(&dir, row).unwrap_err();
    assert!(error.contains("requires pilot"), "{error}");
    writeln!(io::stdout().lock(), "CAUGHT no-pilot-record {error}").unwrap();
}

#[test]
fn to_set_back() {
    let ws = root();
    let (dir, mut rows, _) = scratch("to-set-back");
    rows.iter_mut()
        .find(|r| r.id == "KA-035")
        .unwrap()
        .tolerance = Tolerance::ToSet;
    fs::write(dir.join(KNOWN_ANSWERS_PATH), format_registry_toml(&rows)).unwrap();
    let (mutated, _) = KnownAnswers::load(&dir).unwrap();
    let report = validate_rows(mutated.all(), &ValidationOptions::for_root(&ws)).unwrap();
    let row = report.row("KA-035").unwrap();
    assert_eq!(row.eligibility, Eligibility::ObligationTolerance);
    writeln!(
        io::stdout().lock(),
        "CAUGHT to-set-back KA-035 {}",
        row.eligibility.label()
    )
    .unwrap();
}

#[test]
fn pilot_not_reproduced() {
    let ws = root();
    let (dir, rows, original) = scratch("pilot-not-reproduced");
    let pilots = plant_result(&dir, &original, &CASES[1], PilotStatus::Differs);
    let mut opts = ValidationOptions::for_root(&ws);
    opts.pilots = Some(&pilots);
    let report = validate_rows(&rows, &opts).unwrap();
    let row = report.row("KA-034").unwrap();
    assert!(!row.is_eligible() && row.has_state(&Eligibility::ObligationRerun));
    assert!(row.has_state(&Eligibility::FlaggedUnreconciled));
    writeln!(
        io::stdout().lock(),
        "CAUGHT pilot-not-reproduced KA-034 obligation: rerun, flagged: unreconciled"
    )
    .unwrap();
}
