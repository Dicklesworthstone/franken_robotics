#![deny(unsafe_code)]

//! The twelve principles and the exit check `principles` (`N00-21`).
//!
//! The scratch trees hold synthetic registers and one small crate whose tests the enforcers name.
//! They stay under `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-principles/` (nothing is deleted).

use std::collections::BTreeMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::exit::open::Milestone;
use frob_conformance::exit::review::{
    AttachedCheckEntry, AttachedCheckPayload, AttachedCheckRun, AttachedCheckStatus, ChecksTable,
    EXIT_RECORD_SCHEMA, ExitRecord, execute_attached_check,
};
use frob_conformance::principles::register::{
    CONTROLS_PATH, GATES_PATH, HISTORY_PATH, PRINCIPLE_COUNT, PRINCIPLES_PATH, page_from_bytes,
    parse_principles,
};
use frob_conformance::principles::{CHECK_ID, check};

fn workspace_root() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .nth(2)
        .expect("workspace root")
        .to_path_buf()
}

/// A gate of the scratch register: its first milestone and its controls.
type Gate = (&'static str, u8, Vec<&'static str>);

/// A scratch repository in the state of the M0 exit: the enforcers of principles 4, 10, 11 and 12 are
/// due and each has a control that a recorded run caught; the other eight come later.
struct Scratch {
    root: PathBuf,
    enforcers: BTreeMap<u8, Vec<&'static str>>,
    gates: Vec<Gate>,
    controls: Vec<&'static str>,
    caught: Vec<&'static str>,
}

impl Scratch {
    fn new(label: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let base = env::var_os("BIG_SCRATCH").map_or_else(env::temp_dir, PathBuf::from);
        let root = base.join("frob-principles").join(format!(
            "{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let (at_m1, at_m2, at_m3) = (
            r#"by = "gate:GATE-A-01""#,
            r#"by = "gate:GATE-A-02""#,
            r#"by = "gate:GATE-A-03""#,
        );
        let enforcers = BTreeMap::from([
            (1, vec![at_m1, at_m2]),
            (2, vec![at_m2, at_m3]),
            (3, vec![at_m2, at_m3]),
            (
                4,
                vec![
                    r#"by = "check:check-layers", from = "M0", control = "NC-0900""#,
                    r#"by = "gate:INT-A-01""#,
                ],
            ),
            (5, vec![at_m1, at_m3]),
            (6, vec![at_m1, r#"by = "control:NC-0905", from = "M1""#]),
            (7, vec![at_m1, at_m3]),
            (8, vec![at_m1, at_m3]),
            (
                9,
                vec![at_m3, r#"by = "refusal:FROB-REF-552", from = "M3""#],
            ),
            (
                10,
                vec![
                    r#"by = "gate:GATE-B-10""#,
                    r#"by = "test:demo::laws::forged_proof_is_refused", from = "M0""#,
                ],
            ),
            (
                11,
                vec![
                    r#"by = "gate:GATE-B-11""#,
                    r#"by = "test:demo::laws::not_written_yet", from = "M2""#,
                ],
            ),
            (
                12,
                vec![
                    r#"by = "refusal:FROB-REF-866", from = "M0", control = "CX-901""#,
                    at_m1,
                ],
            ),
        ]);
        Self {
            root,
            enforcers,
            gates: vec![
                ("GATE-A-01", 1, vec!["NC-0901"]),
                ("GATE-A-02", 2, vec!["NC-0902"]),
                ("GATE-A-03", 3, vec!["NC-0903"]),
                ("INT-A-01", 0, vec!["NC-0904"]),
                ("GATE-B-10", 0, vec!["NC-0910"]),
                ("GATE-B-11", 0, vec!["NC-0911"]),
            ],
            controls: vec![
                "NC-0900", "NC-0901", "NC-0902", "NC-0903", "NC-0904", "NC-0905", "NC-0910",
                "NC-0911", "NC-0912",
            ],
            caught: vec!["NC-0900", "NC-0910", "NC-0911", "NC-0912"],
        }
    }

    fn enforcer(&mut self, principle: u8, at: usize, row: &'static str) {
        let rows = self.enforcers.get_mut(&principle).expect("principle");
        rows[at] = row;
    }

    fn put(&self, rel: &str, content: &str) {
        let path = self.root.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("create scratch folder");
        fs::write(path, content).expect("write scratch file");
    }

    fn register(&self) -> String {
        let mut out = "schema = \"frob.principles/1\"\n".to_owned();
        for (n, enforcers) in &self.enforcers {
            let rows: String = enforcers
                .iter()
                .map(|e| format!("  {{ {e} }},\n"))
                .collect();
            out.push_str(&format!(
                "\n[[principle]]\nn = {n}\ntitle = \"Principle {n}\"\ncommitment = \"Commitment {n}.\"\nenforcers = [\n{rows}]\n"
            ));
        }
        out
    }

    /// Write the registers as they are now and run the check.
    fn check(&self, exit: u8) -> AttachedCheckPayload {
        self.put(PRINCIPLES_PATH, &self.register());
        let mut gates = "schema = \"frob.gates/1\"\n".to_owned();
        for (id, first, controls) in &self.gates {
            gates.push_str(&format!(
                "\n[[gate]]\nid = \"{id}\"\nmilestone = \"M{first}\"\ncontrols = {controls:?}\n"
            ));
        }
        self.put(GATES_PATH, &gates);
        let mut controls = "schema = \"frob.gauntlet.controls/1\"\n".to_owned();
        for id in &self.controls {
            // NC-0912 was seeded from a counterexample.
            let seed = if *id == "NC-0912" {
                "CX-901"
            } else {
                "GATE-A-01"
            };
            controls.push_str(&format!(
                "\n[[control]]\nid = \"{id}\"\nseed = \"{seed}\"\n"
            ));
        }
        self.put(CONTROLS_PATH, &controls);
        // A missed run proves nothing: NC-0904 was run and not caught.
        let line = |id: &str, outcome: &str, day: u8| {
            format!(
                "{{\"date\":\"2026-12-{day}T00:00:00Z\",\"id\":\"{id}\",\"outcome\":\"{outcome}\",\"receipt\":\"sha256:0a\"}}\n"
            )
        };
        let mut history = line("NC-0904", "missed", 24);
        for id in &self.caught {
            history.push_str(&line(id, "caught", 23));
            history.push_str(&line(id, "caught", 24));
        }
        self.put(HISTORY_PATH, &history);
        self.put("crates/demo/src/lib.rs", "");
        self.put(
            "crates/demo/tests/laws.rs",
            "#[test]\nfn forged_proof_is_refused() {\n    assert!(demo::refuses());\n}\n",
        );
        let refusals = "registries/refusals.toml";
        self.put(
            refusals,
            &fs::read_to_string(workspace_root().join(refusals)).expect("read refusals.toml"),
        );
        check(&self.root, exit).expect("the scratch registers load")
    }
}

/// `(principle, reason)` of every block.
fn blocks(p: &AttachedCheckPayload) -> Vec<(u8, &str)> {
    p.blocks
        .iter()
        .map(|b| {
            let n = b.id.strip_prefix("principle-").expect("block id");
            (n.parse().expect("principle number"), b.reason.as_str())
        })
        .collect()
}

/// The principles that block, in order.
fn blocking(p: &AttachedCheckPayload) -> Vec<u8> {
    blocks(p).iter().map(|(n, _)| *n).collect()
}

/// The status cell of every principle, in order.
fn statuses(p: &AttachedCheckPayload) -> Vec<String> {
    p.section
        .lines()
        .filter_map(|l| l.strip_prefix("| "))
        .filter(|l| l.starts_with(|c: char| c.is_ascii_digit()))
        .map(|l| l.split(" | ").nth(2).expect("status cell").to_owned())
        .collect()
}

#[test]
fn twelve_principles_loaded() {
    let root = workspace_root();
    let raw = fs::read_to_string(root.join(PRINCIPLES_PATH)).expect("read the register");
    let principles = parse_principles(raw.as_bytes()).expect("the register loads");
    assert_eq!(principles.len(), PRINCIPLE_COUNT);
    assert!(principles.iter().all(|p| p.enforcers.len() >= 2));
    assert!(principles[0].title.starts_with("Algebra first"));
    assert!(principles[11].title.starts_with("Engine speed is parity"));

    // At the exit in progress every due enforcer exists: the only reason to block is that no
    // recorded run has seen one of them fail.
    let live = check(&root, 0).expect("the live registers load");
    assert_eq!(statuses(&live).len(), PRINCIPLE_COUNT);
    for (n, reason) in blocks(&live) {
        assert!(reason.starts_with("unproven: "), "principle {n}: {reason}");
    }

    let last = raw.rfind("\n[[principle]]\n").expect("last row");
    for (broken, expect) in [
        (raw[..last].to_owned(), "11 principles, not 12"),
        (
            raw.replacen("n = 1\n", "n = 2\n", 1),
            "principle 1 has the number 2",
        ),
        (
            raw.replacen("  { by = \"gate:GATE-SPARK-10\" },\n", "", 1),
            "principle 3 has 1 enforcer(s)",
        ),
        (
            raw.replacen("gate:GATE-PHYLUM-02", "gate:GATE-SPARK-10", 1),
            "is listed twice",
        ),
        (
            raw.replacen("check:check-layers", "check:check-everything", 1),
            "does not name a check",
        ),
        (
            raw.replacen(
                "\"gate:GATE-FID-01\" }",
                "\"gate:GATE-FID-01\", from = \"M2\" }",
                1,
            ),
            "takes its milestone from the gate register",
        ),
    ] {
        assert_ne!(broken, raw, "{expect}: the change was not made");
        let err = parse_principles(broken.as_bytes()).expect_err(expect);
        assert!(err.to_string().contains(expect), "{err}");
    }
}

#[test]
fn enforcer_test_must_exist() {
    let mut s = Scratch::new("test-exists");
    s.enforcer(
        10,
        0,
        r#"by = "test:demo::laws::deleted_test", from = "M0""#,
    );
    s.enforcer(10, 1, r#"by = "gate:GATE-A-01""#);
    let found = s.check(0);
    let found = blocks(&found);
    assert_eq!(found.len(), 2, "{found:?}");
    assert!(found.iter().all(|(n, _)| *n == 10), "{found:?}");
    assert!(found[0].1.contains("demo::laws::deleted_test"), "{found:?}");
    assert!(found[1].1.starts_with("unproven: "), "{found:?}");
}

#[test]
fn gate_enforcer_needs_control() {
    let mut s = Scratch::new("gate-control");
    s.gates.retain(|(id, ..)| *id != "GATE-B-11");
    s.gates.push(("GATE-B-11", 0, vec![]));
    // Another due check of principle 11 has a caught control, and the empty gate still blocks.
    s.enforcer(11, 1, r#"by = "control:NC-0911", from = "M0""#);
    assert_eq!(
        blocks(&s.check(0)),
        [(11, "gate GATE-B-11 is due and has no negative control")]
    );
}

#[test]
fn unenforced_before_milestone_is_reported_not_failed() {
    let found = Scratch::new("before").check(0);
    assert_eq!(blocking(&found), [0_u8; 0]);
    assert_eq!(statuses(&found)[8], "not yet enforced (first at M3)");
}

#[test]
fn unenforced_after_m3_fails() {
    let mut s = Scratch::new("after-m3");
    s.gates.push(("GATE-A-05", 5, vec!["NC-0903"]));
    s.enforcer(9, 0, r#"by = "gate:GATE-A-05""#);
    s.enforcer(9, 1, r#"by = "refusal:FROB-REF-552", from = "M5""#);
    s.enforcer(11, 1, r#"by = "gate:GATE-A-01""#);
    s.caught.clone_from(&s.controls);
    assert_eq!(blocking(&s.check(2)), [0_u8; 0]);
    let at_m3 = s.check(3);
    let found = blocks(&at_m3);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, 9);
    assert!(found[0].1.starts_with("nothing enforces it"), "{found:?}");
}

#[test]
fn unproven_principle_listed() {
    // At M1 the gate of principles 1, 5, 6, 7 and 8 is due, and no recorded run caught its control.
    let mut s = Scratch::new("unproven");
    let at_m1 = s.check(1);
    assert_eq!(blocking(&at_m1), [1, 5, 6, 7, 8]);
    assert!(statuses(&at_m1)[6].starts_with("unproven"));
    assert_eq!(
        blocks(&at_m1)[3],
        (
            7,
            "unproven: no recorded run caught a control of gate:GATE-A-01"
        )
    );
    s.caught.push("NC-0901");
    assert_eq!(blocking(&s.check(1)), [0_u8; 0]);
}

#[test]
fn m0_fixture_four_enforced() {
    let found = Scratch::new("m0").check(0);
    let expected = [
        "not yet enforced (first at M1)",
        "not yet enforced (first at M2)",
        "not yet enforced (first at M2)",
        "enforced: `check:check-layers` caught NC-0900 (2026-12-24T00:00:00Z, `sha256:0a`)",
        "not yet enforced (first at M1)",
        "not yet enforced (first at M1)",
        "not yet enforced (first at M1)",
        "not yet enforced (first at M1)",
        "not yet enforced (first at M3)",
        "enforced: `gate:GATE-B-10` caught NC-0910 (2026-12-24T00:00:00Z, `sha256:0a`)",
        "enforced: `gate:GATE-B-11` caught NC-0911 (2026-12-24T00:00:00Z, `sha256:0a`)",
        "enforced: `refusal:FROB-REF-866` caught NC-0912 (2026-12-24T00:00:00Z, `sha256:0a`)",
    ];
    assert_eq!(statuses(&found), expected);
    let head = "Principles at the exit of M0: 4 enforced, 8 not yet, 0 unproven.";
    assert!(found.section.starts_with(head), "{}", found.section);
    assert_eq!(blocking(&found), [0_u8; 0]);
}

#[test]
fn unproven_blocks_at_first_enforcement() {
    let mut s = Scratch::new("first-enforcement");
    s.caught.retain(|id| *id != "NC-0900");
    let found = s.check(0);
    assert_eq!(
        blocks(&found),
        [(
            4,
            "unproven: no recorded run caught a control of check:check-layers, gate:INT-A-01"
        )]
    );
    assert_eq!(statuses(&found)[1], "not yet enforced (first at M2)");
}

#[test]
fn not_due_enforcer_checked_for_form_only() {
    let mut s = Scratch::new("form-only");
    s.caught.clone_from(&s.controls);
    assert_eq!(blocking(&s.check(0)), [0_u8; 0]);
    let at_m2 = s.check(2);
    let found = blocks(&at_m2);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].0, 11);
    assert!(found[0].1.contains("not_written_yet"), "{found:?}");

    // A gate must be registered at once, whenever it is due.
    s.enforcer(2, 1, r#"by = "gate:GATE-NOPE-1""#);
    assert_eq!(
        blocks(&s.check(0)),
        [(2, "gate GATE-NOPE-1 is not in registries/gates.toml")]
    );

    // A due refusal and the control that a due check names must be registered too.
    s.enforcer(2, 1, r#"by = "gate:GATE-A-03""#);
    s.enforcer(
        4,
        0,
        r#"by = "check:check-layers", from = "M0", control = "NC-9999""#,
    );
    s.enforcer(12, 0, r#"by = "refusal:FROB-REF-9999", from = "M0""#);
    let at_m0 = s.check(0);
    let found = blocks(&at_m0);
    assert_eq!(blocking(&at_m0), [4, 12, 12], "{found:?}");
    assert!(found[0].1.contains("names NC-9999"), "{found:?}");
    assert!(
        found[1].1.starts_with("FROB-REF-9999 is not in"),
        "{found:?}"
    );
}

/// The compiled example `principles` next to this test program, or built by cargo.
fn principles_example() -> PathBuf {
    let exe = env::current_exe().expect("test program");
    for dir in exe.ancestors().skip(1).take(6) {
        let candidate = dir.join("examples/principles");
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
        .args(["-p", "frob-conformance", "--example", "principles"])
        .output()
        .expect("start cargo");
    let stdout = String::from_utf8_lossy(&out.stdout);
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let built = stdout.lines().find_map(|line| {
        let path = line.split("\"executable\":\"").nth(1)?.split('"').next()?;
        path.ends_with("/principles").then(|| PathBuf::from(path))
    });
    built.expect("cargo names the program it built")
}

fn record(run: AttachedCheckRun) -> ExitRecord {
    ExitRecord {
        schema: EXIT_RECORD_SCHEMA.to_owned(),
        milestone: Milestone::M0,
        commit: "0".repeat(40),
        reviewer_session: "session:reviewer".to_owned(),
        implementer_sessions: vec!["session:implementer".to_owned()],
        reality_line: "reality: no-claim".to_owned(),
        gate_report_digest: "0".repeat(64),
        due_parts: Vec::new(),
        attached_checks: vec![run],
        shared_close_reasons: Vec::new(),
        stop_rule_text: "stop rule".to_owned(),
        stop_rule_reading: "not met".to_owned(),
        beads_opened: Vec::new(),
    }
}

#[test]
fn principles_as_exit_check() {
    // The row of the live table: attached at every exit, and started through this example.
    let table = ChecksTable::load(&workspace_root().join("scripts/exit/checks.toml"))
        .expect("scripts/exit/checks.toml loads");
    let row = table
        .checks
        .iter()
        .find(|c| c.id == CHECK_ID)
        .expect("`principles` is attached");
    assert_eq!((row.owner.as_str(), row.step), ("N00-21", 6));
    assert_eq!(row.since, Milestone::M0);
    assert_eq!(
        row.command,
        "cargo run -p frob-conformance --example principles -- check --exit"
    );

    let entry = AttachedCheckEntry {
        command: format!("{} check --exit", principles_example().display()),
        ..row.clone()
    };
    let mut s = Scratch::new("runner");
    let _ = s.check(0);
    let good = record(execute_attached_check(&s.root, Milestone::M0, &entry));
    assert_eq!(good.verdict(), "exited");
    let shown = good.render_markdown();
    let row_4 = "| 4 | Principle 4 | enforced: `check:check-layers` caught NC-0900 (2026-12-24T00:00:00Z, `sha256:0a`) |";
    assert!(shown.contains(row_4), "{shown}");

    s.caught.retain(|id| *id != "NC-0911");
    let _ = s.check(0);
    let bad = record(execute_attached_check(&s.root, Milestone::M0, &entry));
    let verdict = bad.verdict();
    let expected = "not exited: principles[N00-21]/principle-11: unproven";
    assert!(verdict.starts_with(expected), "{verdict}");
    let shown = bad.render_markdown();
    assert!(shown.contains("| 11 | Principle 11 | unproven"), "{shown}");

    // A register that does not load: the check could not run, and the runner says so.
    s.put(
        PRINCIPLES_PATH,
        "schema = \"frob.principles/1\"\nprinciple = []\n",
    );
    let run = execute_attached_check(&s.root, Milestone::M0, &entry);
    assert!(matches!(run.status, AttachedCheckStatus::NotRun { .. }));
    assert!(record(run).verdict().starts_with("not exited"));
}

#[test]
fn page_shows_the_status_at_the_milestone_in_progress() {
    let s = Scratch::new("page");
    let _ = s.check(0);
    let read = |rel: &str| fs::read(s.root.join(rel)).expect("scratch register");
    let page = |m0_exited: &str| {
        let milestones = format!(
            "[[milestone]]\nid = \"M0\"\nexited = \"{m0_exited}\"\n\n[[milestone]]\nid = \"M1\"\nexited = \"\"\n"
        );
        page_from_bytes(
            &read(PRINCIPLES_PATH),
            &read(GATES_PATH),
            &read(CONTROLS_PATH),
            &read(HISTORY_PATH),
            milestones.as_bytes(),
        )
        .expect("the page prints")
    };
    let at_m0 = page("");
    assert!(at_m0.contains("exit of M0"));
    assert!(at_m0.contains("| not yet enforced (first at M1) |"));
    let at_m1 = page("2027-01-31T00:00:00Z");
    assert!(at_m1.contains("exit of M1"));
    assert!(at_m1.contains("| unproven: "));
}
