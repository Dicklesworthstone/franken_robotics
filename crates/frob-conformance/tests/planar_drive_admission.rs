#![forbid(unsafe_code)]

//! `INT-FSIM-05` and the registries (`BD-033`): what an admission record does to the counterexample
//! catalogue, and the ban on citing FrankenSim's planar drive while it is held out.
//!
//! The measurement itself is `cargo test -p frob-fsim --test admission int_fsim_05`. It cannot use
//! this crate, which sits above `frob-fsim`, so the catalogue tests live here.

use std::fs;
use std::path::{Path, PathBuf};

use frob_conformance::admission::planar_drive::{
    DISPLACEMENT_FACT, ENTRIES, EntryState, GATE, REPRODUCED_FLAG, apply, apply_stored,
};
use frob_conformance::admission::{
    ADMISSION_SCHEMA, AdmissionCovers, AdmissionRecord, AdmissionStatus, FactReread, HostInfo,
    MeasureNum, MeasureRelation, MeasuredEntry, RecordedBy,
};
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::counterexamples::{SEED_MAP_PATH, seed_tree};
use frob_conformance::oracles::citations::held_out_citations;
use frob_conformance::oracles::{ORACLES_PATH, OracleErrorKind, OracleRegister};
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlState, Controls, KNOWN_ANSWERS_PATH, KnownAnswers,
};

const REPRODUCED: &str = "(0.0, 0.0) m";
const CORRECT: &str = "(0.8342233605064275, 0.5514266812423667) m";

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("crates/frob-conformance sits two levels below the repository root")
        .to_path_buf()
}

fn read(root: &Path, rel: &str) -> String {
    fs::read_to_string(root.join(rel)).unwrap_or_else(|e| panic!("{rel}: {e}"))
}

/// A record as the recorder writes it, with the given flag and displacement.
fn record(flag: i64, displacement: &str) -> AdmissionRecord {
    AdmissionRecord {
        schema: ADMISSION_SCHEMA.to_owned(),
        gate: GATE.to_owned(),
        foundation: "FD-FSIM".to_owned(),
        covers: AdmissionCovers {
            crates: vec!["fs-mbd".to_owned()],
            groups: Vec::new(),
            tool: None,
        },
        repo_rev: "1".repeat(40),
        workspace: "core".to_owned(),
        stack_receipt: format!("sr:{}", "2".repeat(64)),
        sibling_rev: Some("3".repeat(40)),
        toolchain: "nightly-2026-08-31".to_owned(),
        harness_receipt: None,
        command: vec!["cargo".to_owned(), "test".to_owned()],
        exit: 0,
        output_hash: "4".repeat(64),
        output_excerpt: "synthetic".to_owned(),
        measured: vec![MeasuredEntry {
            name: REPRODUCED_FLAG.to_owned(),
            value: Some(MeasureNum::Int(flag)),
            unit: "bool".to_owned(),
            threshold: MeasureNum::Int(0),
            relation: MeasureRelation::Eq,
        }],
        controls: Vec::new(),
        facts_reread: vec![FactReread {
            fact: DISPLACEMENT_FACT.to_owned(),
            path: "../frankensim/crates/fs-mbd/src/planar_drive.rs:93".to_owned(),
            value: displacement.to_owned(),
        }],
        status: if flag == 0 {
            AdmissionStatus::Pass
        } else {
            AdmissionStatus::Fail
        },
        host: HostInfo {
            class: "m5-ultra".to_owned(),
            fingerprint: None,
        },
        recorded: RecordedBy {
            date: "2026-12-23T00:00:00Z".to_owned(),
            session: "synthetic-recorder".to_owned(),
            implemented_by: "synthetic-author".to_owned(),
        },
    }
}

fn hash(record: &AdmissionRecord) -> String {
    let bytes = record.to_canonical_bytes().expect("canonical record");
    hash_blob(bytes.as_bytes()).to_hex()
}

/// Two entries as the catalogue writes them; `CX-352` has no `rerun_receipt` line there either.
fn synthetic_catalogue(label_352: &str, rerun_352: &str) -> String {
    let entry = |id: &str, label: &str, rerun: &str| {
        format!(
            r#"
[[cx]]
id = "{id}"
shortcut = "synthetic shortcut"
case = "synthetic case with 0 m where 1 m is correct"
numeric = true
plan_case = "numbers"
case_supplied_by = ""
rule = "INT-FSIM-05"
rule_ids = ["INT-FSIM-05"]
defined_in = "§33.11"
same_as = ""
label = "{label}"
{rerun}control_kind = "mutation"
plant = "BD-033:synthetic-{id}"
"#
        )
    };
    format!(
        "# synthetic\nschema = \"frob.gauntlet.counterexamples/1\"\n{}{}{}",
        entry("CX-181", "DESIGN", ""),
        entry(
            "CX-182",
            "FACT sibling routine at the pin",
            "rerun = false\nrerun_receipt = \"\"\n"
        ),
        entry("CX-352", label_352, rerun_352),
    )
}

/// Copy the registries that seeding reads. Every run writes over the same copy.
fn scratch_tree(name: &str) -> PathBuf {
    let from = root();
    let to = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    for dir in [
        "crates/frob-conformance/registry",
        "registries",
        "receipts/pilots",
    ] {
        fs::create_dir_all(to.join(dir)).expect("scratch folder");
        for entry in fs::read_dir(from.join(dir)).unwrap_or_else(|e| panic!("{dir}: {e}")) {
            let path = entry.expect("folder entry").path();
            if path.is_file() {
                let name = path.file_name().expect("file name");
                fs::copy(&path, to.join(dir).join(name)).expect("copy registry file");
            }
        }
    }
    to
}

#[test]
fn cx_182_rerun_sets_flag_on_scratch_catalogue() {
    let fact = "FACT: branch of the sibling routine";
    let catalogue = synthetic_catalogue(fact, "rerun = false\n");

    // The reported vector sets both entries to the record's hash and changes no other line.
    let reproducing = record(1, REPRODUCED);
    let (updated, states) = apply(&catalogue, &reproducing).expect("a reproducing record");
    assert_eq!(states, ENTRIES.map(|id| (id, EntryState::Set)));
    let set = format!(
        "rerun = true\nrerun_receipt = \"blake3:{}\"\n",
        hash(&reproducing)
    );
    assert_eq!(updated.matches(&set).count(), 2);
    let restored = updated
        .replacen(&set, "rerun = false\nrerun_receipt = \"\"\n", 1)
        .replacen(&set, "rerun = false\n", 1);
    assert_eq!(restored, catalogue);
    let (again, _) = apply(&updated, &reproducing).expect("a second application");
    assert_eq!(again, updated);

    // The independent value leaves the file as it is.
    let (unchanged, states) = apply(&catalogue, &record(0, CORRECT)).expect("another vector");
    assert_eq!(unchanged, catalogue);
    assert_eq!(states, ENTRIES.map(|id| (id, EntryState::NotReproduced)));

    // An entry that quotes no reported number is left alone.
    let design = synthetic_catalogue("DESIGN", "");
    let (updated, states) = apply(&design, &reproducing).expect("a DESIGN entry");
    assert_eq!(states[1], ("CX-352", EntryState::NotFact));
    assert_eq!(updated.matches("rerun = true").count(), 1);

    // Without the entries the step says so and changes nothing.
    let empty = catalogue
        .replace("CX-182", "CX-183")
        .replace("CX-352", "CX-353");
    let (unchanged, states) = apply(&empty, &reproducing).expect("no entry");
    assert_eq!(unchanged, empty);
    assert_eq!(states[0].1.to_string(), "cx-entry-absent");
}

#[test]
fn a_record_that_contradicts_itself_changes_nothing() {
    let catalogue = synthetic_catalogue("FACT", "rerun = false\n");
    let refused = |record: &AdmissionRecord| {
        apply(&catalogue, record)
            .expect_err("this record must be refused")
            .to_string()
    };
    assert!(refused(&record(1, CORRECT)).contains(REPRODUCED_FLAG));
    assert!(refused(&record(0, REPRODUCED)).contains(REPRODUCED_FLAG));
    assert!(refused(&record(1, "(0, nan) m")).contains("not a displacement"));
    let mut other_gate = record(1, REPRODUCED);
    other_gate.gate = "INT-FSIM-06".to_owned();
    assert!(refused(&other_gate).contains(GATE));
    let mut not_run = record(1, REPRODUCED);
    not_run.status = AdmissionStatus::NotRun;
    assert!(refused(&not_run).contains("nothing was measured"));
}

#[test]
fn a_reproducing_record_makes_the_seeded_controls_runnable() {
    let tree = scratch_tree("planar-drive-admission-seed");
    let state = |tree: &Path| {
        let (controls, _) = Controls::load(tree).expect("seeded controls");
        ENTRIES.map(|id| {
            let control = controls.all().iter().find(|c| c.seed == id);
            let control = control.unwrap_or_else(|| panic!("no control seeded from {id}"));
            (control.id.clone(), control.state)
        })
    };
    seed_tree(&tree, None).expect("seed the copy");
    let before = state(&tree);
    assert!(before.iter().all(|(_, s)| *s == ControlState::Obligation));

    let reproducing = record(1, REPRODUCED);
    let rel = format!("receipts/admissions/{GATE}/{}.json", hash(&reproducing));
    fs::create_dir_all(tree.join(&rel).parent().expect("record folder")).expect("record folder");
    let bytes = reproducing.to_canonical_bytes().expect("canonical record");
    fs::write(tree.join(&rel), bytes.as_bytes()).expect("store the record");
    let states = apply_stored(&tree, Path::new(&rel)).expect("apply the stored record");
    assert_eq!(states, ENTRIES.map(|id| (id, EntryState::Set)));

    seed_tree(&tree, None).expect("seed again");
    let after = state(&tree);
    for ((old, _), (new, state)) in before.iter().zip(&after) {
        assert_eq!(old, new, "a control keeps its number");
        assert_eq!(*state, ControlState::Runnable, "{new}");
    }
    let files = [COUNTEREXAMPLES_PATH, CONTROLS_PATH, SEED_MAP_PATH];
    let first = files.map(|rel| read(&tree, rel));
    seed_tree(&tree, None).expect("seed a third time");
    assert_eq!(first, files.map(|rel| read(&tree, rel)));

    // A record edited after it was stored no longer has the hash in its file name.
    fs::write(
        tree.join(&rel),
        record(0, CORRECT)
            .to_canonical_bytes()
            .expect("bytes")
            .as_bytes(),
    )
    .expect("edit the record");
    let err = apply_stored(&tree, Path::new(&rel)).expect_err("an edited record");
    assert_eq!(err.kind, "record-edited");
}

#[test]
fn no_known_answer_cites_a_held_out_oracle() {
    let root = root();
    let register = OracleRegister::load(&root).expect("oracles.toml");
    let answers = KnownAnswers::parse_str(&read(&root, KNOWN_ANSWERS_PATH), KNOWN_ANSWERS_PATH)
        .expect("known_answers.toml");
    let findings = held_out_citations(&register, &answers);
    assert!(findings.is_empty(), "{findings:?}");
}

/// The planted defect of `CX-182`: a known answer that takes its value from the sibling's routine.
#[test]
fn cx_182_planar_drive_as_oracle_refused() {
    let register = |held_out: &str| {
        let text = format!(
            r#"schema = "frob.gauntlet.oracles/1"

[[oracle]]
id = "fs-mbd-planar-drive"
posture = "oracle"
pin = {{ kind = "commit", repo = "frankensim", value = "{}" }}
admission = {{ test = "g2:int-fsim-05-planar-drive", control = "NC-0002", status = "not-admitted", date = "" }}
roles = []
family = ""
held_out = "{held_out}"
"#,
            "3".repeat(40)
        );
        OracleRegister::parse_str(&text, ORACLES_PATH).expect("synthetic register")
    };
    let held_out = register("INT-FSIM-05 (BD-033, FD-FSIM-11): planar_drive is held out");
    let row = |truth: &str, control: &str| {
        let text = format!(
            r#"schema = "frob.gauntlet.known-answers/1"

[[ka]]
id = "KA-9001"
section = "§33.11"
owner = "INT-FSIM-05"
fixture = "synthetic-rolling-base"
same_as = ""
case = "`fs-mbd` `planar_drive` at heading 32 rad"
truth = {{ kind = "text", value = "{truth}" }}
tolerance = {{ kind = "abs", value = "1e-12" }}
tier = "G1"
sites = ["host"]
control = {{ text = "{control}", nc = [] }}
derivation = "docs/derivations/planar-drive-admission.md"
label = "DESIGN"
due = "M0"
printed = ""
slug = ""
"#
        );
        KnownAnswers::parse_str(&text, KNOWN_ANSWERS_PATH).expect("synthetic known answer")
    };
    for name in [
        "planar_drive",
        "`fs-mbd::planar_drive`",
        "fs_mbd::planar_drive:",
        "fs-mbd-planar-drive",
    ] {
        let planted = row(&format!("the displacement returned by {name}"), "none");
        let findings = held_out_citations(&held_out, &planted);
        assert_eq!(findings.len(), 1, "{name}");
        assert_eq!(findings[0].kind, OracleErrorKind::HeldOut);
        assert_eq!(findings[0].subject, "KA-9001");
        assert!(
            findings[0].message.contains("INT-FSIM-05"),
            "{}",
            findings[0].message
        );
        // Once the row is no longer held out, the same known answer raises nothing.
        assert!(
            held_out_citations(&register(""), &planted).is_empty(),
            "{name}"
        );
    }
    // The routine may be the subject of a case, or the defect a control plants.
    let subject = row(
        "one metre along the heading",
        "fs-mbd::planar_drive as oracle",
    );
    assert!(held_out_citations(&held_out, &subject).is_empty());
}
