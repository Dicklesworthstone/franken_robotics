#![deny(unsafe_code)]
//! N13-KA. Check the actual chapter, including what the allocator and seeder
//! would bind. No private preview is evidence of a passed mechanism test.

#[path = "support/cx_marrow.rs"]
pub mod marrow;

use frob_conformance::{
    alloc::{
        ALLOCATIONS_PATH, AllocationLedger, RegistryKind, issue_pending, validate_ledger,
        validate_provisional_tags,
    },
    compendium::{
        d1,
        rat::{r, ri},
    },
    counterexamples::{
        RuleGates, SeedFindings, SeedInput, SeedMap, SeedOutput, extract_plant_ids, seed_in_memory,
    },
    gates_v0::{GATES_PATH, GatePartStatus, GateRegistry},
    known_answers::{
        CoveragePlanTime, Eligibility, KNOWN_ANSWERS_PATH, ValidationOptions,
        check_changes_are_dated, check_printouts_match, check_row_eligible_for_gate,
        format_registry_toml, is_no_stated_control, load_and_validate, load_derivation_file,
        load_plan_time_seed, row_key, validate_rows,
    },
    pilots::load_register,
    reasons::HarnessReason,
};
use frob_core::{
    json::{self, Limits},
    testkit::registry::{
        Control, ControlKind, Controls, Counterexamples, KnownAnswers, Row, Tolerance,
    },
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{self, Write as _},
    path::{Path, PathBuf},
    sync::OnceLock,
};

const TURN: [&str; 4] = ["turn-A", "turn-B", "turn-C", "turn-D"];
const PARITY: [&str; 4] = ["N13-18:M2", "N13-18:M5", "N13-18:M6", "BD-010:ad-inverse"];
const DERIVATION: &str = "docs/derivations/marrow.md";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .unwrap()
}

fn log(message: impl std::fmt::Display) {
    writeln!(io::stdout().lock(), "{message}").unwrap();
}

fn scratch(plant: &str, rel: &'static str, contents: &str) -> PathBuf {
    assert!(matches!(rel, GATES_PATH | KNOWN_ANSWERS_PATH | DERIVATION));
    let base = std::env::var_os("FROB_KA_SCRATCH")
        .map_or_else(|| PathBuf::from(env!("CARGO_TARGET_TMPDIR")), PathBuf::from);
    fs::create_dir_all(&base).unwrap();
    let dir = base.join(format!(
        "{plant}-{}-{}",
        std::process::id(),
        std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos()
    ));
    fs::create_dir(&dir).unwrap();
    let path = dir.join(rel);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::File::create_new(&path)
        .unwrap()
        .write_all(contents.as_bytes())
        .unwrap();
    log(format_args!("KA_SCRATCH {plant} {}", path.display()));
    dir
}

fn chapter(ka: &KnownAnswers) -> impl Iterator<Item = &Row> {
    ka.all().iter().filter(|r| r.section.starts_with("§13."))
}

fn at_exit() -> bool {
    std::env::var("FROB_MILESTONE_EXIT").is_ok_and(|s| s == "1" || s == "true")
        || std::env::var("FROB_ALLOCATIONS_MILESTONE").is_ok_and(|s| s != "M0")
}

#[test]
fn ka_registry_marrow_complete() {
    let ws = root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    let plan = load_plan_time_seed(&ws).unwrap();
    check_changes_are_dated(&CoveragePlanTime::load(&ws).unwrap(), plan.all(), ka.all()).unwrap();
    check_printouts_match(&ws, ka.all(), &report).unwrap();
    let mut numbered = Vec::new();
    let mut supplied = Vec::new();
    let mut unset = Vec::new();
    let mut late = Vec::new();
    for row in chapter(&ka) {
        let id = row_key(row);
        assert!(
            !row.case.is_empty() && !row.fixture.is_empty() && !row.owner.is_empty(),
            "{id}"
        );
        let expected = row.truth.value.as_str().unwrap();
        assert!(!expected.is_empty() && !row.control.text.is_empty(), "{id}");
        assert_eq!(row.label, "DESIGN", "{id}");
        let status = report.row(id).unwrap();
        assert!(
            !status.has_state(&Eligibility::ObligationDerivation),
            "{id}"
        );
        if row.section == "§13.11" {
            late.push((row.tier.as_str(), row.owner.as_str()));
            assert_eq!(row.due, "M1");
            assert_ne!(row.tolerance, Tolerance::ToSet);
        } else {
            numbered.push(id);
            let original = plan.get(id).unwrap();
            assert_eq!(
                (&row.section, &row.tier, &row.sites),
                (&original.section, &original.tier, &original.sites),
                "{id}"
            );
            assert_eq!(
                row.due,
                match id {
                    "KA-256" => "M0",
                    "KA-260" => "M2",
                    "KA-259" => "M3",
                    "KA-251" => "M4",
                    _ => "M1",
                },
                "{id}"
            );
            if is_no_stated_control(&original.control) {
                assert!(
                    row.control.text.contains("supplied by the test bead"),
                    "{id}"
                );
                supplied.push(id);
            }
            assert!(!is_no_stated_control(&row.control));
            if original.tolerance == Tolerance::ToSet {
                unset.push(id);
            } else {
                assert_eq!(row.tolerance, original.tolerance, "{id}");
            }
        }
        log(format_args!(
            "KA_MARROW\t{id}\t{}\t{}\t{:?}\t{}\t{}\t{expected}",
            row.tier,
            row.sites.join(","),
            row.tolerance,
            row.owner,
            status.eligibility.label()
        ));
    }
    assert_eq!(
        numbered,
        (228..=260).map(|n| format!("KA-{n}")).collect::<Vec<_>>()
    );
    assert_eq!(
        supplied,
        ["KA-240", "KA-241", "KA-246", "KA-250", "KA-255", "KA-257"]
    );
    assert_eq!(unset, ["KA-228", "KA-237", "KA-254"]);
    assert_eq!(
        late,
        ["G1", "G5", "G5", "G1"].map(|tier| (tier, "GATE-MARROW-06"))
    );
}

fn bindings(ka: &KnownAnswers, id: &str) -> Vec<String> {
    let file = load_derivation_file(&root(), &ka.get(id).unwrap().derivation)
        .unwrap()
        .unwrap();
    let mut entries = file
        .front_matter
        .row_entries
        .into_iter()
        .filter(|e| e.id == id);
    let entry = entries.next().expect("missing derivation test binding");
    assert!(entries.next().is_none(), "duplicate binding for {id}");
    entry.tests
}

#[test]
fn ka_shared_fixtures() {
    let ka = KnownAnswers::load(&root()).unwrap().0;
    for (a, b) in [
        ("KA-228", "KA-049"),
        ("KA-230", "KA-070"),
        ("KA-238", "KA-044"),
    ] {
        let (x, y) = (ka.get(a).unwrap(), ka.get(b).unwrap());
        assert_eq!(x.fixture, y.fixture, "{a} {b}");
        assert_eq!(x.derivation, y.derivation, "{a} {b}");
        assert_eq!(x.same_as, if a == "KA-238" { b } else { "" });
    }
}

#[test]
fn ka_238_is_alias_of_044() {
    let ka = KnownAnswers::load(&root()).unwrap().0;
    let row = ka.get("KA-238").unwrap();
    assert_eq!(row.same_as, "KA-044");
    let target = ka.get(&row.same_as).unwrap();
    assert_eq!(row.truth, target.truth);
    assert_eq!(row.tolerance, target.tolerance);
    let canonical = bindings(&ka, &target.id);
    assert_eq!(canonical.len(), 1);
    let witnesses = bindings(&ka, &row.id);
    let common = witnesses
        .iter()
        .filter(|s| s.split_once(" (").unwrap().0 == canonical[0])
        .count();
    assert_eq!(common, 1);
}

// Read the tracked issue export even if the carrier's crate has not landed.
// Missing owners are errors and an open owner is always reported as pending.
fn owner_statuses(ws: &Path, owners: &BTreeSet<String>) -> BTreeMap<String, String> {
    let map =
        fs::read(ws.join("planning/fable/beads/integration/load_state/main/idmap.json")).unwrap();
    let limits = Limits::default();
    let ids = json::admit(&map, &limits).unwrap();
    let by_id: BTreeMap<_, _> = owners
        .iter()
        .map(|key| (ids.root().get(key).unwrap().as_str().unwrap(), key))
        .collect();
    let mut states = BTreeMap::new();
    for line in fs::read_to_string(ws.join(".beads/issues.jsonl"))
        .unwrap()
        .lines()
    {
        if !by_id.keys().any(|id| line.contains(id)) {
            continue;
        }
        let item = json::admit(line.as_bytes(), &limits).unwrap();
        let id = item.root().get("id").unwrap().as_str().unwrap();
        if let Some(&key) = by_id.get(id) {
            let status = item.root().get("status").unwrap().as_str().unwrap();
            assert!(
                states.insert(key.clone(), status.to_owned()).is_none(),
                "{id}"
            );
        }
    }
    assert_eq!(states.len(), owners.len(), "missing owner in Beads export");
    states
}

fn collect_tests(dir: &Path, krate: &str, ka: &KnownAnswers, tests: &mut BTreeSet<String>) {
    if !dir.is_dir() {
        return;
    }
    for entry in fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let path = entry.path();
        if entry.file_type().unwrap().is_dir() {
            collect_tests(&path, krate, ka, tests);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let src = fs::read_to_string(&path).unwrap();
            for reference in src.split("KA-").skip(1) {
                let n = reference
                    .split(|c: char| !c.is_ascii_digit())
                    .next()
                    .unwrap();
                if n.len() == 3 && ("228"..="260").contains(&n) {
                    assert!(
                        ka.get(&format!("KA-{n}")).is_some(),
                        "{} KA-{n}",
                        path.display()
                    );
                }
            }
            let mut annotated = false;
            for line in src.lines().map(str::trim) {
                if line == "#[test]" {
                    annotated = true;
                    continue;
                }
                if line.starts_with("#[ignore") {
                    annotated = false;
                }
                if line.is_empty() || line.starts_with("//") || line.starts_with("#[") {
                    continue;
                }
                if annotated
                    && let Some((name, _)) =
                        line.strip_prefix("fn ").and_then(|s| s.split_once('('))
                {
                    tests.insert(format!("{krate}::{name}"));
                    tests.insert(format!(
                        "{krate}::{}::{name}",
                        path.file_stem().unwrap().to_str().unwrap()
                    ));
                }
                annotated = false;
            }
        }
    }
}

#[test]
fn ka_registry_tests_exist() {
    let ws = root();
    let ka = KnownAnswers::load(&ws).unwrap().0;
    let mut targets = BTreeMap::new();
    let mut owners = BTreeSet::new();
    let mut crates = BTreeSet::new();
    for row in chapter(&ka) {
        let id = row_key(row);
        let doc = load_derivation_file(&ws, &row.derivation).unwrap().unwrap();
        let entries = doc.front_matter.row_entries;
        for e in &entries {
            assert!(ka.get(&e.id).is_some(), "unregistered derivation {}", e.id);
        }
        let entry = entries.iter().find(|e| e.id == id).unwrap();
        let mut named = BTreeSet::new();
        let mut here = Vec::new();
        for spec in &entry.tests {
            let (target, owner) = spec.strip_suffix(')').unwrap().split_once(" (").unwrap();
            if let Some((krate, _)) = target.split_once("::") {
                assert!(krate.starts_with("frob-") && !krate.contains('/'));
                crates.insert(krate.to_owned());
            } else {
                assert!(
                    target.starts_with("scripts/e2e/")
                        && target.ends_with(".sh")
                        && !target.contains("..")
                );
            }
            owners.insert(owner.to_owned());
            named.insert(owner);
            here.push((owner.to_owned(), target.to_owned()));
        }
        assert!(!named.is_empty());
        assert_eq!(
            named,
            entry.carrier.as_deref().unwrap().split(", ").collect(),
            "{id}"
        );
        assert!(targets.insert(id, here).is_none());
    }
    let states = owner_statuses(&ws, &owners);
    let mut tests = BTreeSet::new();
    for krate in crates {
        for dir in ["src", "tests"] {
            collect_tests(
                &ws.join("crates").join(&krate).join(dir),
                &krate,
                &ka,
                &mut tests,
            );
        }
    }
    for (id, specs) in targets {
        for (owner, target) in specs {
            if states[&owner] != "closed" {
                log(format_args!("KA_PENDING {id} {owner} {target}"));
            } else if target.ends_with(".sh") {
                assert!(
                    ws.join(&target).is_file(),
                    "{id} missing {target} for {owner}"
                );
            } else {
                assert!(tests.contains(&target), "{id} missing {target} for {owner}");
            }
        }
    }
}

fn unsettled(rows: &[Row], gates: &GateRegistry) -> Vec<String> {
    let mut failures = Vec::new();
    for row in rows
        .iter()
        .filter(|r| r.section.starts_with("§13.") && r.tolerance == Tolerance::ToSet)
    {
        let gate = gates.get(&row.owner).unwrap();
        for part in &gate.parts {
            if part.status == GatePartStatus::Pass && part.milestone >= row.due {
                failures.push(format!("{} {} {}", gate.id, part.milestone, row_key(row)));
            }
        }
    }
    failures
}

#[test]
fn ka_registry_no_unset_tolerance_at_gate() {
    let ws = root();
    let ka = KnownAnswers::load(&ws).unwrap().0;
    let gates = GateRegistry::load(&ws).unwrap();
    let failures = unsettled(ka.all(), &gates);
    assert!(
        failures.is_empty(),
        "recorded without tolerance {failures:?}"
    );
    if at_exit() {
        for row in chapter(&ka) {
            assert_ne!(
                row.tolerance,
                Tolerance::ToSet,
                "{} {}",
                row_key(row),
                row.owner
            );
        }
    }
    // Plant a pass in the actual M1 gate part. The registry reader must first
    // accept the record, then the eligibility check must reject its claim.
    let raw = fs::read_to_string(ws.join(GATES_PATH)).unwrap();
    let index = raw.find("id = \"GATE-MARROW-01\"").unwrap();
    let part = index
        + raw[index..]
            .find("[[gate.part]]\nmilestone = \"M1\"")
            .unwrap();
    let status = part + raw[part..].find("status = ").unwrap();
    let end = status + raw[status..].find('\n').unwrap();
    let planted = format!("{}status = \"pass\"{}", &raw[..status], &raw[end..]);
    let dir = scratch("unset-tolerance-at-gate", GATES_PATH, &planted);
    let bad = GateRegistry::load(&dir).unwrap();
    let mut copy = ka.all().to_vec();
    copy.iter_mut()
        .find(|r| r.id == "KA-237")
        .unwrap()
        .tolerance = Tolerance::ToSet;
    let report = validate_rows(&copy, &ValidationOptions::for_root(&ws)).unwrap();
    let row = copy.iter().find(|r| r.id == "KA-237").unwrap();
    assert!(
        unsettled(&copy, &bad)
            .iter()
            .any(|s| s == "GATE-MARROW-01 M1 KA-237")
    );
    let reason = check_row_eligible_for_gate(row, report.row(&row.id).unwrap()).unwrap_err();
    assert!(
        reason.contains("KA-237") && reason.contains("tolerance"),
        "{reason}"
    );
    log(format_args!(
        "KA_REJECT unset-tolerance-at-gate KA-237 {}",
        dir.display()
    ));
}

// Exercise the allocator on a private copy. Never type an assumed first
// number, and keep unallocated tags visible to the real tier runners.
fn allocation(ws: &Path) -> (AllocationLedger, [String; 4], bool) {
    let mut ledger = AllocationLedger::load(ws).unwrap();
    validate_ledger(&ledger, ALLOCATIONS_PATH).unwrap();
    let requests: Vec<_> = ledger
        .blocks
        .iter()
        .filter(|b| b.registry == RegistryKind::Ka && b.owner == "N13-KA")
        .collect();
    assert_eq!(requests.len(), 1, "expected one N13-KA block");
    let block = requests[0];
    assert_eq!(block.section, "§13.11");
    assert_eq!(block.count, 4);
    assert_eq!(block.milestone.as_deref(), Some("M1"));
    assert_eq!(block.tags, TURN);
    let pending = block.is_pending();
    if pending {
        issue_pending(&mut ledger, ALLOCATIONS_PATH).unwrap();
    }
    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Ka, "N13-KA");
    assert_eq!(blocks.len(), 1, "ambiguous N13-KA allocation");
    let block = blocks[0];
    let first = block.first.unwrap();
    assert_eq!(block.last, Some(first + 3));
    let ids = std::array::from_fn(|i| RegistryKind::Ka.format_id(first + i as u64));
    (ledger, ids, pending)
}

#[test]
fn ka_late_tags_mapped() {
    let ws = root();
    let ka = KnownAnswers::load(&ws).unwrap().0;
    let (ledger, ids, pending) = allocation(&ws);
    let late: Vec<_> = chapter(&ka).filter(|r| r.section == "§13.11").collect();
    assert_eq!(late.len(), 4);
    for (i, row) in late.iter().enumerate() {
        assert_eq!(row_key(row), if pending { TURN[i] } else { &ids[i] });
        assert_eq!(row.id.is_empty(), pending);
    }
    if at_exit() {
        assert!(!pending, "provisional-tag-past-due: N13-KA");
        if let Err(errs) = validate_provisional_tags(&ws, &ledger, "M1", &[]) {
            assert!(!errs.iter().any(|v| v.owner == "N13-KA"), "{errs:?}");
        }
    }
    assert_eq!(late[0].derivation, DERIVATION);
    let mut doc = fs::read_to_string(ws.join(DERIVATION)).unwrap();
    doc.push_str("\nturn-A\n");
    let dir = scratch("tag-past-due", DERIVATION, &doc);
    validate_provisional_tags(&dir, &ledger, "M0", &[]).unwrap();
    let errs = validate_provisional_tags(&dir, &ledger, "M1", &[]).unwrap_err();
    assert!(
        errs.iter()
            .any(|v| v.reason == HarnessReason::ProvisionalTagPastDue
                && v.tag == TURN[0]
                && v.owner == "N13-KA"
                && v.file == DERIVATION
                && v.field == "body"),
        "{errs:?}"
    );
    log(format_args!(
        "KA_REJECT tag-past-due provisional-tag-past-due {}",
        dir.display()
    ));
}

fn preview() -> &'static SeedOutput {
    static RESULT: OnceLock<SeedOutput> = OnceLock::new();
    RESULT.get_or_init(|| {
        let ws = root();
        let mut ka = KnownAnswers::load(&ws).unwrap().0;
        let (_, ids, pending) = allocation(&ws);
        if pending {
            let mut rows = ka.all().to_vec();
            for (tag, id) in TURN.iter().zip(ids) {
                let row = rows.iter_mut().find(|r| r.slug == *tag).unwrap();
                assert!(row.id.is_empty());
                row.id = id;
                row.slug.clear();
            }
            ka = KnownAnswers::parse_str(&format_registry_toml(&rows), KNOWN_ANSWERS_PATH).unwrap();
        }
        let pilots = load_register(&ws).unwrap();
        let gates = GateRegistry::load(&ws).unwrap();
        let (mut rule_gates, exists) = RuleGates::load(&ws).unwrap();
        if !exists {
            rule_gates = RuleGates::derive_from_workspace(&ws, &gates);
        }
        seed_in_memory(SeedInput {
            root: &ws,
            counterexamples: Counterexamples::load(&ws).unwrap().0,
            known_answers: ka,
            controls: Controls::load(&ws).unwrap().0,
            gates,
            rule_gates,
            seed_map: SeedMap::load(&ws).unwrap().0,
            existing_findings: SeedFindings::load(&ws).unwrap().0,
            pilots: Some(&pilots),
        })
        .unwrap()
    })
}

fn seeded(id: &str) -> &'static Row {
    preview().known_answers.iter().find(|r| r.id == id).unwrap()
}

fn linked<'a>(row: &Row, controls: &'a [Control]) -> Vec<&'a Control> {
    row.control
        .nc
        .iter()
        .map(|id| {
            controls
                .iter()
                .find(|c| c.id == *id)
                .expect("dangling control reference in Marrow row")
        })
        .collect()
}

#[test]
fn ka_registry_controls_registered() {
    let ws = root();
    let (ka, report) = load_and_validate(&ws, &ValidationOptions::for_root(&ws)).unwrap();
    let controls = Controls::load(&ws).unwrap().0;
    let out = preview();
    let mut count = 0;
    for row in out
        .known_answers
        .iter()
        .filter(|r| r.section.starts_with("§13."))
    {
        let records = linked(row, &out.controls);
        assert!(
            !records.is_empty(),
            "{} has no control in seed preview",
            row.id
        );
        for plant in extract_plant_ids(&row.control.text) {
            let nc = out
                .seed_map
                .get(&row.id, &plant)
                .expect("missing plant in seed map");
            assert!(records.iter().any(|c| c.id == nc), "{} {plant}", row.id);
        }
        count += 1;
    }
    assert_eq!(count, 37);
    for row in chapter(&ka) {
        let id = row_key(row);
        if row.control.nc.is_empty() {
            assert!(
                report
                    .row(id)
                    .unwrap()
                    .has_state(&Eligibility::ObligationControl),
                "{id}"
            );
            log(format_args!("KA_PENDING {id} control"));
        } else {
            for nc in &row.control.nc {
                assert!(controls.get(nc).is_some(), "{id} missing {nc}");
            }
            if !row.id.is_empty() {
                assert_eq!(row.control.nc, seeded(id).control.nc, "{id} seeding drift");
            }
        }
    }
}

#[test]
fn ka_control_texts_name_plants() {
    let out = preview();
    for (n, expected) in [
        (229, vec![1]),
        (239, vec![]),
        (242, vec![2]),
        (243, vec![1, 3]),
        (244, vec![3, 5]),
        (245, vec![1]),
        (247, vec![6]),
        (248, vec![4]),
        (249, vec![8]),
        (254, vec![7]),
        (256, vec![2, 5, 6]),
        (258, vec![8]),
    ] {
        let row = seeded(&format!("KA-{n}"));
        let ids: Vec<_> = extract_plant_ids(&row.control.text)
            .into_iter()
            .filter(|s| s.starts_with("N13-18:"))
            .collect();
        assert_eq!(
            ids,
            expected
                .iter()
                .map(|i| format!("N13-18:M{i}"))
                .collect::<Vec<_>>(),
            "{}",
            row.id
        );
    }
    for m in 1..=8 {
        let plant = format!("N13-18:M{m}");
        let mapped_ncs: BTreeSet<String> = out
            .seed_map
            .all()
            .into_iter()
            .filter(|e| e.plant == plant)
            .map(|e| e.nc)
            .collect();
        let found: Vec<_> = out
            .controls
            .iter()
            .filter(|c| mapped_ncs.contains(&c.id))
            .collect();
        // The conventions and Marrow chapters have independent free-body
        // counterexamples. Both plant M1, so count one switch, two CX seeds.
        if m == 1 {
            let seeds: BTreeSet<_> = found.iter().map(|c| c.seed.as_str()).collect();
            assert_eq!(seeds, BTreeSet::from(["CX-098", "CX-116"]));
            assert_eq!(found.len(), 2);
        } else {
            assert_eq!(found.len(), 1, "{plant} must have one record");
        }
        for record in found {
            assert_eq!(record.kind, ControlKind::Mutation);
            for gate in [
                "GATE-MARROW-04",
                if m == 8 {
                    "GATE-MARROW-02"
                } else {
                    "GATE-MARROW-01"
                },
            ] {
                assert!(
                    record.gate.iter().any(|g| g == gate),
                    "{plant} missing {gate}"
                );
            }
        }
    }
    for (plant, seed) in [
        ("M3", "KA-243"),
        ("M5", "KA-244"),
        ("M6", "KA-247"),
        ("M8", "KA-249"),
    ] {
        let target = format!("N13-18:{plant}");
        let record = out.controls.iter().find(|c| c.target == target).unwrap();
        assert_eq!(record.seed, seed);
        assert!(seeded(seed).control.nc.contains(&record.id));
    }
    let plant = "BD-047:cx-117";
    let row = seeded("KA-228");
    assert_eq!(extract_plant_ids(&row.control.text), [plant]);
    assert_eq!(out.controls.iter().filter(|c| c.target == plant).count(), 1);
    let cx = out.seed_map.get("CX-117", plant).unwrap();
    assert_eq!(row.control.nc, [cx]);
    assert_eq!(out.seed_map.get(&row.id, plant), Some(cx));
}

fn plant_for_nc(seed_map: &SeedMap, controls: &[Control], nc_id: &str) -> String {
    if let Some(entry) = seed_map
        .all()
        .into_iter()
        .find(|e| e.nc == nc_id && !e.plant.is_empty() && !e.plant.starts_with("ka:"))
    {
        return entry.plant;
    }
    controls
        .iter()
        .find(|c| c.id == nc_id)
        .map_or_else(|| nc_id.to_owned(), |c| c.target.clone())
}

fn check_parity(row: &Row, seed_map: &SeedMap, controls: &[Control]) -> Result<(), String> {
    let plants: Vec<String> = linked(row, controls)
        .into_iter()
        .map(|c| plant_for_nc(seed_map, controls, &c.id))
        .collect();
    if let Some(bad) = plants.iter().find(|p| !PARITY.contains(&p.as_str())) {
        return Err(format!("{} uncaught-control {bad}", row.id));
    }
    if plants.len() != PARITY.len() || PARITY.iter().any(|p| !plants.iter().any(|q| q == p)) {
        return Err(format!(
            "{} missing or repeated parity control {plants:?}",
            row.id
        ));
    }
    Ok(())
}

#[test]
fn ka_256_controls_are_caught_by_parity() {
    let out = preview();
    let row = seeded("KA-256");
    check_parity(row, &out.seed_map, &out.controls).unwrap();
    let inverse = linked(row, &out.controls)
        .into_iter()
        .find(|c| c.target == "BD-010:ad-inverse")
        .unwrap();
    assert_eq!(inverse.seed, "KA-256");
    assert!(inverse.gate.iter().any(|g| g == "GATE-MARROW-01"));
    assert_eq!(inverse.feature.as_deref(), Some("ad-inverse"));
    assert_eq!(inverse.due.as_deref(), Some("M0"));
    let group = seeded("KA-239");
    assert_eq!(
        linked(group, &out.controls)
            .iter()
            .map(|c| c.target.as_str())
            .collect::<Vec<_>>(),
        ["N38b-30:group-inverse"]
    );
    let mut corrupt = row.clone();
    let m7 = out.seed_map.get("KA-254", "N13-18:M7").unwrap();
    corrupt.control.nc.push(m7.to_owned());
    let dir = scratch(
        "uncaught-control",
        KNOWN_ANSWERS_PATH,
        &format_registry_toml(&[corrupt]),
    );
    let copy = KnownAnswers::load(&dir).unwrap().0;
    let reason =
        check_parity(copy.get("KA-256").unwrap(), &out.seed_map, &out.controls).unwrap_err();
    assert_eq!(reason, "KA-256 uncaught-control N13-18:M7");
    log(format_args!(
        "KA_REJECT uncaught-control KA-256 {}",
        dir.display()
    ));
}

#[test]
fn turn_b_control_is_a_mutation() {
    let ws = root();
    let (_, ids, pending) = allocation(&ws);
    let b = seeded(&ids[1]);
    let out = preview();
    let controls = linked(b, &out.controls);
    assert_eq!(controls.len(), 1);
    assert_eq!(controls[0].target, "N13-35:lifted-periodic");
    assert_eq!(controls[0].kind, ControlKind::Mutation);
    assert!(b.control.text.contains("sin(n·(φ + 2π·k))") && b.control.text.contains("10⁶"));
    let live = KnownAnswers::load(&ws).unwrap().0;
    let key = if pending { TURN[1] } else { &ids[1] };
    assert!(
        bindings(&live, key)
            .iter()
            .any(|s| s.ends_with("::periodic_wheel_lifted_law_mutant_caught (N13-35)"))
    );
    let snapshot = "N13-35:turn-count-is-state";
    let a = out.seed_map.get(&ids[0], snapshot).unwrap();
    assert_eq!(out.seed_map.get(&ids[2], snapshot), Some(a));
    assert_eq!(
        out.controls.iter().filter(|c| c.target == snapshot).count(),
        1
    );
}

fn arm_and_momentum() {
    use frob_conformance::compendium::rat::{
        cross3, dot3, vec3_add, vec3_scale, vec3_sub, vec3_zero,
    };
    let wrist = [r(4, 10), r(3, 10), ri(0)];
    let elbow = [r(4, 10), ri(0), ri(0)];
    let axis = [ri(0), ri(0), ri(1)];
    let f = [ri(10), ri(0), ri(0)];
    let cols = [
        cross3(&axis, &wrist),
        cross3(&axis, &vec3_sub(&wrist, &elbow)),
    ];
    assert_eq!(cols[0], [r(-3, 10), r(4, 10), ri(0)]);
    assert_eq!(cols[1], [r(-3, 10), ri(0), ri(0)]);
    let torque = cols.each_ref().map(|col| dot3(col, &f));
    assert_eq!(torque, [ri(-3), ri(-3)]);
    let dq = [r(1, 5), r(-1, 10)];
    let velocity = vec3_add(&vec3_scale(&dq[0], &cols[0]), &vec3_scale(&dq[1], &cols[1]));
    assert_eq!(velocity, [r(-3, 100), r(2, 25), ri(0)]);
    assert_eq!(dot3(&velocity, &f), r(-3, 10));
    assert_eq!(&torque[0] * &dq[0] + &torque[1] * &dq[1], r(-3, 10));

    let xi = d1::Twist::new([ri(1), ri(1), ri(0)], vec3_zero());
    let mu = d1::Momentum::new([ri(1), ri(2), ri(0)], vec3_zero());
    let rate = d1::ad_star(&xi, &mu).pi;
    let transport = cross3(&xi.omega, &mu.pi);
    assert_eq!(rate, [ri(0), ri(0), ri(-1)]);
    assert_eq!(vec3_add(&transport, &rate), vec3_zero());
    assert_eq!(vec3_sub(&transport, &rate), [ri(0), ri(0), ri(2)]);
}

fn orbit_counts() {
    // Count cycles from the actual permutations of vertices, indexed modulo six.
    let fixed = |flip: bool, shift: usize| {
        let mut seen = [false; 6];
        let mut count = 1;
        for i in 0..6 {
            if seen[i] {
                continue;
            }
            count *= 10;
            let mut j = i;
            while !seen[j] {
                seen[j] = true;
                j = (shift + if flip { 6 - j } else { j }) % 6;
            }
        }
        count
    };
    let sum: u32 = (0..6).map(|s| fixed(false, s) + fixed(true, s)).sum();
    assert_eq!(sum, 1_034_220);
    assert_eq!(sum / 12, 86_185);
    assert_eq!((fixed(false, 0) + fixed(true, 1)) / 2, 500_500);
    // Dihedral reflections do not all have the same number of fixed vertices.
    assert_ne!(fixed(true, 0), fixed(true, 1));

    // Index a foot by (front/back bit, left/right bit). A fore-facing lidar
    // removes exactly those translations of C2 × C2 that flip the first bit.
    let group = [0usize, 1, 2, 3];
    let retained: Vec<_> = group.into_iter().filter(|g| g & 2 == 0).collect();
    assert_eq!(retained, [0, 1]);
    type Feet = [u8; 4];
    let act = |x: Feet, g: usize| -> Feet { std::array::from_fn(|i| x[i ^ g]) };
    let hamming =
        |a: Feet, b: Feet| -> usize { a.into_iter().zip(b).filter(|(u, v)| u != v).count() };
    for (sym, expected_states, expected_moves, expected_indep_bad_raw, expected_indep_bad_reps) in [
        (&group[..], 27, 162, 176, 44),
        (&retained[..], 45, 324, 120, 60),
    ] {
        let mut states = BTreeSet::new();
        let mut moves = BTreeSet::new();
        let mut indep_moves = BTreeSet::new();
        let mut raw = 0;
        let mut indep_bad_raw = 0;
        let mut fixed_sum = 0;
        for mut i in 0..81 {
            let x: Feet = std::array::from_fn(|_| {
                let digit = i % 3;
                i /= 3;
                digit
            });
            fixed_sum += sym.iter().filter(|&&g| act(x, g) == x).count();
            let x_rep = sym.iter().map(|&g| act(x, g)).min().unwrap();
            states.insert(x_rep);
            for foot in 0..4 {
                for new in 0..3 {
                    if new == x[foot] {
                        continue;
                    }
                    let mut y = x;
                    y[foot] = new;
                    raw += 1;
                    // A single change of labelling acts on the *whole edge*.
                    let orbit: BTreeSet<_> = sym.iter().map(|&g| (act(x, g), act(y, g))).collect();
                    assert_eq!(orbit.len(), sym.len());
                    let rep = *orbit.first().unwrap();
                    assert_eq!(
                        hamming(rep.0, rep.1),
                        1,
                        "simultaneous orbit representative must preserve one-foot transition"
                    );
                    moves.insert(rep);

                    // Negative control: canonicalizing source and target independently
                    // yields the same orbit count (162 / 324) while violating the one-foot
                    // transition rule on 176/648 (44 reps) under C2 x C2 and 120/648
                    // (60 reps) under its forward-sensor subgroup.
                    let y_rep = sym.iter().map(|&g| act(y, g)).min().unwrap();
                    if hamming(x_rep, y_rep) != 1 {
                        indep_bad_raw += 1;
                    }
                    indep_moves.insert((x_rep, y_rep));
                }
            }
        }
        assert_eq!(raw, 648);
        assert_eq!(fixed_sum, if sym.len() == 4 { 108 } else { 90 });
        assert_eq!(fixed_sum, states.len() * sym.len());
        assert_eq!(
            (states.len(), moves.len()),
            (expected_states, expected_moves)
        );
        assert_eq!(moves.len() * sym.len(), raw);
        assert!(moves.iter().all(|&(a, b)| hamming(a, b) == 1));
        assert_eq!(indep_moves.len(), expected_moves);
        assert_eq!(indep_bad_raw, expected_indep_bad_raw);
        let indep_bad_reps = indep_moves
            .iter()
            .filter(|&&(a, b)| hamming(a, b) != 1)
            .count();
        assert_eq!(indep_bad_reps, expected_indep_bad_reps);

        // Concrete witness: (0,0,0,1) -> (0,0,2,1) stays one-foot under simultaneous action
        // but collapses to a two-foot jump (0,0,0,1) -> (0,0,1,2) under independent relabelling.
        let wx: Feet = [0, 0, 0, 1];
        let wy: Feet = [0, 0, 2, 1];
        let sim_witness = sym.iter().map(|&g| (act(wx, g), act(wy, g))).min().unwrap();
        assert_eq!(sim_witness, ([0, 0, 0, 1], [0, 0, 2, 1]));
        assert_eq!(hamming(sim_witness.0, sim_witness.1), 1);
        let ind_witness = (
            sym.iter().map(|&g| act(wx, g)).min().unwrap(),
            sym.iter().map(|&g| act(wy, g)).min().unwrap(),
        );
        assert_eq!(ind_witness, ([0, 0, 0, 1], [0, 0, 1, 2]));
        assert_eq!(hamming(ind_witness.0, ind_witness.1), 2);
    }
}

#[test]
fn ka_marrow_arithmetic() {
    // Cross-check with the production coadjoint and point maps, C3/D3
    // Reynolds ranks, stored f32 residual, axial signs and lifted spring.
    marrow::numbers(&root()).unwrap();
    arm_and_momentum();
    orbit_counts();
    // Four independent ±1 characters. Squared character averages give
    // the multiplicities, without assuming a block dimension.
    let characters: [[i32; 4]; 4] = std::array::from_fn(|a| {
        std::array::from_fn(|b| if (a & b).count_ones() % 2 == 0 { 1 } else { -1 })
    });
    let mut free = 0;
    for (i, c) in characters.iter().enumerate() {
        for (j, d) in characters.iter().enumerate() {
            let inner: i32 = c.iter().zip(d).map(|(x, y)| x * y).sum();
            assert_eq!(inner, if i == j { 4 } else { 0 });
        }
        let multiplicity = c[0] * 256 / 4;
        free += multiplicity * multiplicity;
    }
    assert_eq!(free, 16_384);
    let radius_sq = r(1, 10).powu(2);
    let required = ri(3) * r(8, 1000) / ri(2);
    assert_eq!(required, r(12, 1000));
    assert!(required > radius_sq);
    assert_eq!(ri(3) * r(1, 150), ri(2) * radius_sq);

    use frob_lie::{LieGroup, So3, So3Tangent, Vec3};
    for (theta, shortfall) in [(0.04_f64, 1.3330e-4), (0.2, 3.3135e-3)] {
        let rotation = So3::cay(So3Tangent::new(Vec3::new(0., 0., theta))).unwrap();
        let q = rotation.as_quat();
        let angle = 2.0 * q.z.atan2(q.w);
        let exact = 2.0 * (theta / 2.0).atan();
        assert!(angle.to_bits().abs_diff(exact.to_bits()) <= 4);
        // Half a unit in the last displayed digit, not a law-gate bound.
        let half_digit = if theta < 0.1 { 5e-9 } else { 5e-8 };
        assert!((1.0 - angle / theta - shortfall).abs() < half_digit);
    }
}
