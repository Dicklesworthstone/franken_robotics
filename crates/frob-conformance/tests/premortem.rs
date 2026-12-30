#![deny(unsafe_code)]

//! The two pre-mortems and the exit check `premortem` (`N41-PM`, `KA-882`, `KA-883`, `CX-662`).
//!
//! Every scratch tree holds a copy of the committed registers. The trees stay under
//! `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-premortem/` (nothing is deleted).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::open::Milestone;
use frob_conformance::exit::premortem::{
    CHECK_ID, Cluster, PREMORTEM_PATH, Premortem, read, readings_path,
};
use frob_conformance::exit::review::{
    AttachedCheckEntry, AttachedCheckPayload, AttachedCheckStatus, ChecksTable,
    run_all_attached_checks,
};
use frob_conformance::exit::risks::{
    self, FiredOutcome, ManualReading, ReviewInput, review_exit, write_risk_review_json,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_core::testkit::registry::KnownAnswers;

fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

/// A scratch copy of the committed registers.
fn scratch(label: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let base = env::var_os("BIG_SCRATCH").map_or_else(env::temp_dir, PathBuf::from);
    let root = base.join("frob-premortem").join(format!(
        "{label}-{}-{}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(root.join("registries")).expect("create scratch");
    for name in ["premortem.toml", "risks.toml", "gates.toml"] {
        let rel = Path::new("registries").join(name);
        fs::copy(workspace_root().join(&rel), root.join(&rel)).expect("copy a register");
    }
    root
}

fn put(root: &Path, rel: &str, text: &str) {
    let path = root.join(rel);
    fs::create_dir_all(path.parent().expect("parent")).expect("create a scratch folder");
    fs::write(path, text).expect("write a scratch file");
}

/// Replace `old`, which the register has once, and load the result.
fn changed(old: &str, new: &str) -> Result<Premortem, String> {
    let root = scratch("changed");
    let text = fs::read_to_string(root.join(PREMORTEM_PATH)).expect("read the register");
    assert_eq!(text.matches(old).count(), 1, "`{old}`");
    put(&root, PREMORTEM_PATH, &text.replacen(old, new, 1));
    Premortem::load(&root).map_err(|e| e.to_string())
}

fn committed() -> Premortem {
    Premortem::load(&workspace_root()).expect("the committed register loads")
}

/// Record a result in the first part of `gate`, as a recording session would.
fn record(root: &Path, gate: &str, measured: &str) {
    let text = fs::read_to_string(root.join(GATES_PATH)).expect("read the gate register");
    let at = text.find(&format!("id = \"{gate}\"\n")).expect("the gate");
    let empty = "status = \"not-run\"\nmeasured = \"\"\n";
    let part = at + text[at..].find(empty).expect("an empty part");
    let filled = format!("status = \"no-claim\"\nmeasured = \"{measured}\"\n");
    let text = format!("{}{filled}{}", &text[..part], &text[part + empty.len()..]);
    put(root, GATES_PATH, &text);
}

fn write_readings(root: &Path, exit: Milestone, rows: &str) {
    let text = format!("schema = \"frob.premortemreadings/1\"\n{rows}");
    put(root, &readings_path(exit), &text);
}

const ANSWER: &str = "\n[[reading]]\nrank = 1\nanswer = \"The trj session is booked for week 2\"\n";
const TRAINING_SHARE: &str = "\n[[reading]]\nrank = 2\nobserved = \"training is 95% of the measured cycle\"\nartifact = \"receipts/phase-ledger.json\"\nadverse = false\n";

fn at(root: &Path, exit: Milestone) -> AttachedCheckPayload {
    read(root, exit).expect("the check runs")
}

fn blocks(p: &AttachedCheckPayload) -> Vec<&str> {
    p.blocks.iter().map(|b| b.id.as_str()).collect()
}

/// The warnings about outcome reasons; a tree without a risk review has one more, about that.
fn warnings(p: &AttachedCheckPayload) -> Vec<&str> {
    let ids = p.warnings.iter().map(|w| w.id.as_str());
    ids.filter(|id| *id != "risk-review").collect()
}

/// The first cells of the row of an outcome reason.
fn row(p: &AttachedCheckPayload, rank: usize) -> &str {
    let table = p.section.split("**Failure stories:**").next();
    let start = format!("| {rank} | ");
    table
        .expect("the first table")
        .lines()
        .find(|l| l.starts_with(&start))
        .expect("the row of the reason")
}

#[test]
fn counts_27_and_6() {
    let register = committed();
    assert_eq!((register.stories.len(), register.reasons.len()), (27, 6));
    let last = "\n[[outcome_reason]]\nrank = 6\n";
    let err = changed(last, "\n[[outcome_reason]]\nrank = 7\n").expect_err("a gap");
    assert!(err.contains("outcome reason 6 has the number 7"), "{err}");
}

#[test]
fn a_dropped_row_is_refused() {
    let text = fs::read_to_string(workspace_root().join(PREMORTEM_PATH)).expect("read");
    let reasons = text.find("\n[[outcome_reason]]\n").expect("reasons");
    let story_27 = text[..reasons].rfind("\n[[story]]\n").expect("story 27");
    let without_story = format!("{}{}", &text[..story_27], &text[reasons..]);
    let err = Premortem::parse(without_story.as_bytes()).expect_err("26 stories");
    assert!(err.to_string().contains("26 stories"), "{err}");
    let reason_6 = text.rfind("\n[[outcome_reason]]\n").expect("reason 6");
    let err = Premortem::parse(&text.as_bytes()[..reason_6]).expect_err("5 reasons");
    assert!(err.to_string().contains("5 outcome reasons"), "{err}");
}

#[test]
fn every_story_links_existing_risks() {
    // `load` resolves each row, so an unknown or a missing one is a load error.
    assert!(committed().stories.iter().all(|s| !s.risks.is_empty()));
    let err = changed("risks = [\"RISK-17\"]", "risks = []").expect_err("no row");
    assert!(err.contains("story 6 names no row"), "{err}");
    let err = changed("risks = [\"RISK-17\"]", "risks = [\"RISK-99\"]").expect_err("no such row");
    assert!(err.contains("story 6 names RISK-99"), "{err}");
}

#[test]
fn clusters_partition_stories() {
    let register = committed();
    let of = |cluster| -> Vec<usize> {
        let stories = register.stories.iter();
        stories
            .filter(|s| s.cluster == cluster)
            .map(|s| s.n)
            .collect()
    };
    assert_eq!(of(Cluster::Carried), (1..=15).collect::<Vec<_>>());
    assert_eq!(of(Cluster::Thesis), [16, 17, 18, 19, 20]);
    assert_eq!(of(Cluster::Evidence), [22, 23, 24]);
    assert_eq!(of(Cluster::Program), [21, 25, 26, 27]);

    // The three statements are printed with the stories of their cluster.
    let section = at(&scratch("clusters"), Milestone::M0).section;
    let mut rest = section.as_str();
    for (cluster, first_story) in [
        (Cluster::Thesis, "| 16 | "),
        (Cluster::Evidence, "| 22 | "),
        (Cluster::Program, "| 21 | "),
    ] {
        for part in [register.clusters[&cluster].as_str(), first_story] {
            let found = rest.find(part);
            rest = &rest[found.unwrap_or_else(|| panic!("`{part}` is missing or out of order"))..];
        }
    }
}

#[test]
fn outcome_reasons_have_rank_and_milestone() {
    let register = committed();
    let read: Vec<(usize, Milestone)> = register
        .reasons
        .iter()
        .map(|r| (r.rank, r.first_readable))
        .collect();
    assert_eq!(
        read,
        [
            (1, Milestone::M0),
            (2, Milestone::M0),
            (3, Milestone::M3),
            (4, Milestone::M2),
            (5, Milestone::M3),
            (6, Milestone::M4),
        ]
    );
    let signal = "signal = \"No incumbent phase measurement on record at the M0 exit\"";
    let err = changed(signal, "signal = \"\"").expect_err("a reason without a signal");
    assert!(err.contains("outcome reason 1: `signal` is empty"), "{err}");
    let err =
        changed("waits_for = 1", "waits_for = 2").expect_err("a reason that waits for itself");
    assert!(err.contains("can only wait for an earlier reason"), "{err}");
}

#[test]
fn outcome_reason_1_warns_without_ledger() {
    let p = at(&scratch("no-ledger"), Milestone::M0);
    assert_eq!(blocks(&p), ["reason-1"]);
    let shown = row(&p, 1);
    assert!(
        shown.contains("| adverse: no measurement on record in GATE-SPARK-21 |"),
        "{shown}"
    );
    let shown = row(&p, 2);
    assert!(shown.contains("| waits for reason 1 |"), "{shown}");
    let shown = row(&p, 3);
    assert!(shown.contains("| not readable before M3 |"), "{shown}");
}

#[test]
fn outcome_reason_1_clears_with_ledger() {
    let root = scratch("ledger");
    record(&root, "GATE-SPARK-21", "410 s to threshold on one card");
    write_readings(&root, Milestone::M0, TRAINING_SHARE);
    let p = at(&root, Milestone::M0);
    assert_eq!((blocks(&p), warnings(&p)), (vec![], vec![]));
    let shown = row(&p, 1);
    let cells = "| clear: GATE-SPARK-21: 410 s to threshold on one card | GATE-SPARK-21 in registries/gates.toml |";
    assert!(shown.contains(cells), "{shown}");
    let shown = row(&p, 2);
    let cells = "| clear: training is 95% of the measured cycle | receipts/phase-ledger.json |";
    assert!(shown.contains(cells), "{shown}");
}

#[test]
fn unanswered_warning_fails_exit() {
    let root = scratch("answer");
    let p = at(&root, Milestone::M0);
    let reason = &p.blocks[0].reason;
    assert!(
        reason.starts_with("premortem-warning-unanswered: reason 1, signal: No incumbent phase"),
        "{reason}"
    );
    write_readings(&root, Milestone::M0, ANSWER);
    let p = at(&root, Milestone::M0);
    assert_eq!((blocks(&p), warnings(&p)), (vec![], vec!["reason-1"]));
    let text = &p.warnings[0].text;
    assert!(
        text.ends_with("answered: The trj session is booked for week 2"),
        "{text}"
    );

    // A blank answer is none.
    write_readings(
        &root,
        Milestone::M0,
        "\n[[reading]]\nrank = 1\nanswer = \" \"\n",
    );
    assert_eq!(blocks(&at(&root, Milestone::M0)), ["reason-1"]);
}

#[test]
fn m0_without_incumbent_phase_rejected() {
    // CX-662: every gate row that is due at M0 has a record except the incumbent phase measurement.
    let root = scratch("cx-662");
    let gates = GateRegistry::load(&root).expect("gates");
    for gate in gates.all() {
        let first = gate.parts.first();
        let due = first.is_some_and(|p| p.milestone == "M0" && p.measured.is_empty());
        if due && gate.id != "GATE-SPARK-21" {
            record(&root, &gate.id, "measured");
        }
    }
    let p = at(&root, Milestone::M0);
    assert_eq!(blocks(&p), ["reason-1"]);
    assert!(p.blocks[0].reason.contains("premortem-warning-unanswered"));
    record(&root, "GATE-SPARK-21", "measured");
    write_readings(&root, Milestone::M0, TRAINING_SHARE);
    assert_eq!(blocks(&at(&root, Milestone::M0)), [""; 0]);
}

#[test]
fn a_readable_reason_that_nobody_read_blocks() {
    let root = scratch("unread");
    record(&root, "GATE-SPARK-21", "410 s to threshold");
    let p = at(&root, Milestone::M0);
    assert_eq!(blocks(&p), ["reason-2"]);
    assert!(
        row(&p, 2).contains("| adverse: not read; GATE-SPARK-21: 410 s to threshold |"),
        "{}",
        row(&p, 2)
    );
    // At M4 all six are readable, and an adverse reading needs an answer as well.
    write_readings(
        &root,
        Milestone::M4,
        &format!(
            "{}adverse = true\n",
            TRAINING_SHARE.replace("adverse = false\n", "")
        ),
    );
    assert_eq!(
        blocks(&at(&root, Milestone::M4)),
        ["reason-2", "reason-3", "reason-4", "reason-5", "reason-6"]
    );
}

#[test]
fn readings_that_contradict_the_register_are_refused() {
    let root = scratch("readings");
    for (rows, expect) in [
        (
            TRAINING_SHARE.replace("rank = 2", "rank = 1"),
            "only `answer` is written here",
        ),
        (
            TRAINING_SHARE.replace("rank = 2", "rank = 4"),
            "reason 4 is not read at M0",
        ),
        (
            TRAINING_SHARE.replace("rank = 2", "rank = 7"),
            "reason 7 is not read at M0",
        ),
        (
            ANSWER.replace("rank = 1", "rank = 2"),
            "needs `observed`, `artifact` and `adverse`",
        ),
        (format!("{ANSWER}{ANSWER}"), "reason 1 is read twice"),
    ] {
        write_readings(&root, Milestone::M0, &rows);
        let err = read(&root, Milestone::M0).expect_err(expect).to_string();
        assert!(err.contains(expect), "{err}");
    }
}

#[test]
fn story_rows_resolve() {
    let register = committed();
    let rows = ["RISK-02", "RISK-03", "RISK-21", "RISK-57"];
    assert_eq!(register.stories[24].risks, rows);
    let risks = risks::load_register(&workspace_root()).expect("risks");
    assert!(rows.iter().all(|id| risks.rows.iter().any(|r| r.id == *id)));
}

#[test]
fn ka_882_story_counts() {
    let register = committed();
    let count = |cluster| {
        let stories = register.stories.iter();
        stories.filter(|s| s.cluster == cluster).count()
    };
    let (carried, thesis, evidence, program) = (
        count(Cluster::Carried),
        count(Cluster::Thesis),
        count(Cluster::Evidence),
        count(Cluster::Program),
    );
    assert_eq!((carried, thesis, evidence, program), (15, 5, 3, 4));
    let truth = truth_of("KA-882");
    let total = register.stories.len();
    let counted = format!(
        "{total}: stories 1 to {carried} carried, {} to {total} new",
        carried + 1
    );
    assert!(truth.starts_with(&counted), "{truth}");
}

#[test]
fn ka_883_reason_counts() {
    let register = committed();
    let truth = truth_of("KA-883");
    assert!(
        truth.starts_with(&format!("{}, ranked", register.reasons.len())),
        "{truth}"
    );
    assert!(
        truth.ends_with("reason 1 is readable at the M0 exit"),
        "{truth}"
    );
    assert_eq!(register.reasons[0].first_readable, Milestone::M0);
}

fn truth_of(id: &str) -> String {
    let (rows, _) = KnownAnswers::load(&workspace_root()).expect("known answers");
    let row = rows.all().iter().find(|r| r.id == id).expect("the row");
    row.truth.value.as_str().expect("a text").to_owned()
}

#[test]
fn quoted_thresholds_agree_with_the_gates() {
    // A threshold that a gate owns is quoted, so the quotation and the gate must hold the same figure.
    let register = committed();
    let gates = fs::read_to_string(workspace_root().join(GATES_PATH)).expect("gates");
    let owner = |id: &str| {
        let at = gates.find(&format!("id = \"{id}\"\n")).expect("the gate");
        let end = gates[at..]
            .find("\n[[gate]]\n")
            .map_or(gates.len(), |n| at + n);
        &gates[at..end]
    };
    let story = |n: usize| {
        let s = &register.stories[n - 1];
        format!("{} {} {}", s.signal, s.countermeasure, s.residual)
    };
    let reason = |n: usize| {
        let r = &register.reasons[n - 1];
        format!("{} {}", r.signal, r.answer)
    };
    for (text, quoted, gate, owned) in [
        (
            story(2),
            "above 20% of working days in a four-week window",
            "KILL-FSIM",
            "20% of working days in any four-week window",
        ),
        (
            story(4),
            "under 0.67 of the incumbent",
            "KILL-PARITY",
            "0.67",
        ),
        (story(18), "τ under 0.5", "GATE-REFLEX-04", "below 0.5"),
        (
            story(19),
            "under 70% of specialists",
            "GATE-CORTEX-11",
            "at least 70% of a specialist's",
        ),
        (
            story(20),
            "at least 95% of the mutation corpus",
            "KILL-PHYLUM",
            "at least 95% of the mutation corpus",
        ),
        (
            story(22),
            "under 500 adaptive retries",
            "GATE-QUAL-01",
            "500 adaptive retries",
        ),
        (
            reason(6),
            "threshold of 1.5 on at least ten briefs",
            "GATE-ATEL-03",
            "at least 1.5 on at least ten briefs",
        ),
    ] {
        assert!(text.contains(quoted), "`{quoted}` is not in: {text}");
        assert!(owner(gate).contains(owned), "{gate} does not say `{owned}`");
    }
}

#[test]
fn thresholds_without_a_gate_are_the_registers_own() {
    let register = committed();
    let gates = fs::read_to_string(workspace_root().join(GATES_PATH)).expect("gates");
    for (rank, quoted, subject) in [
        (
            2,
            "about 90% of a measured incumbent cycle",
            "incumbent cycle",
        ),
        (3, "the trained fraction above about 1%", "trained fraction"),
    ] {
        let signal = &register.reasons[rank - 1].signal;
        assert!(signal.contains(quoted), "`{quoted}` is not in: {signal}");
        assert!(
            !gates.contains(subject),
            "a gate speaks of `{subject}` now: compare the figure with it"
        );
    }
}

/// The compiled example `premortem` next to this test program, or built by cargo.
fn premortem_example() -> PathBuf {
    let exe = env::current_exe().expect("test program");
    for dir in exe.ancestors().skip(1).take(6) {
        let candidate = dir.join("examples/premortem");
        if candidate.is_file() {
            return candidate;
        }
    }
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let out = Command::new("cargo")
        .args([
            "build",
            "--offline",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(&manifest)
        .args(["-p", "frob-conformance", "--example", "premortem"])
        .output()
        .expect("start cargo");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let built = stdout.lines().find_map(|line| {
        let path = line.split("\"executable\":\"").nth(1)?.split('"').next()?;
        path.ends_with("/premortem").then(|| PathBuf::from(path))
    });
    built.expect("cargo names the program it built")
}

#[test]
fn premortem_as_exit_check() {
    let live = ChecksTable::load(&workspace_root().join("scripts/exit/checks.toml"))
        .expect("scripts/exit/checks.toml loads");
    let ids: Vec<&str> = live.checks.iter().map(|c| c.id.as_str()).collect();
    let place = |id: &str| ids.iter().position(|x| *x == id).expect(id);
    assert!(place("risk-review") < place(CHECK_ID), "{ids:?}");
    let entry = &live.checks[place(CHECK_ID)];
    assert_eq!((entry.owner.as_str(), entry.step), ("N41-PM", 9));
    assert_eq!(entry.since, Milestone::M0);
    assert_eq!(entry.command, "scripts/exit/premortem.sh");

    // The review of the scratch exit is written only when its check runs, so the pre-mortem can read
    // it only after that.
    let root = scratch("runner");
    let mut input = ReviewInput::default();
    input.readings.insert(
        "RISK-02".to_owned(),
        ManualReading {
            fired: "yes".to_owned(),
            observed: "one failing cell".to_owned(),
            artifact: "receipts/matrix".to_owned(),
            outcome: Some(FiredOutcome::Reason {
                text: "the cell is not needed at M0".to_owned(),
                evidence: "INT-TOOLCHAIN-01".to_owned(),
            }),
        },
    );
    let register = risks::load_register(&root).expect("risks");
    let review = review_exit(&root, &register, Milestone::M0, &input).expect("the review");
    let written = write_risk_review_json(&root.join("prepared"), &review).expect("write it");
    let rel = written.strip_prefix(root.join("prepared")).expect("inside");
    let folder = rel.parent().expect("folder").display();
    put(
        &root,
        "review.sh",
        &format!(
            "#!/bin/sh\nmkdir -p '{folder}' && cp 'prepared/{rel}' '{rel}'\nprintf '%s\\n' '{{\"blocks\":[],\"check\":\"risk-review\",\"milestone\":\"M0\",\"section\":\"\",\"warnings\":[]}}'\n",
            rel = rel.display()
        ),
    );
    let table = ChecksTable {
        schema: live.schema.clone(),
        checks: vec![
            AttachedCheckEntry {
                command: "/bin/sh review.sh".to_owned(),
                ..live.checks[place("risk-review")].clone()
            },
            AttachedCheckEntry {
                command: format!("{} read", premortem_example().display()),
                ..entry.clone()
            },
        ],
    };
    let run = || -> AttachedCheckPayload {
        let runs = run_all_attached_checks(&root, Milestone::M0, &table);
        let run = runs.into_iter().find(|r| r.id == CHECK_ID).expect("it ran");
        match run.status {
            AttachedCheckStatus::Ran(payload) => payload,
            other => panic!("{other:?}"),
        }
    };
    let p = run();
    assert_eq!(blocks(&p), ["reason-1"]);
    assert_eq!(p.warnings, []);
    let story_25 = p.section.lines().find(|l| l.starts_with("| 25 | "));
    let story_25 = story_25.expect("story 25");
    assert!(story_25.ends_with("| fired: RISK-02 |"), "{story_25}");
    assert!(
        p.section
            .contains("**Failure stories:** 1 of 27 have a register row that fired.")
    );

    write_readings(&root, Milestone::M0, ANSWER);
    let p = run();
    assert_eq!((blocks(&p), warnings(&p)), (vec![], vec!["reason-1"]));
}
