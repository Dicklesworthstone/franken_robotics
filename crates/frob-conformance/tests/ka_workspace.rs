#![deny(unsafe_code)]

//! Workspace known answers (N34-KA).

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::known_answers::{parse_derivation_bytes, split_front_matter};
use frob_conformance::oracles::{
    AdmissionStatus, ORACLES_PATH, OracleRegister, compute_fixture_bytes_sha256,
    parse_and_verify_fixture, replace_bytes_sha256_line,
};
use frob_conformance::tiers::{
    Ctx, Milestone, Outcome, RunOptions, Site, Tier, builtins, read_and_verify_receipt, run_tier,
};
use frob_core::registry::toml::Value;
use frob_core::testkit::registry;

const FIXTURE: &str = "tests/fixtures/oracle/key_order_pair.toml";
const ENTRY: &str = "ka:KA-781@host";

fn scratch(case: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "ka-workspace-{case}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn ka_781_key_order_identity() {
    let root = registry::root().unwrap();
    let table = builtins::g0_table().unwrap();
    let binding = table.get(ENTRY).expect("unbound KA-781");
    assert_eq!(binding.milestone, Milestone::M0);
    assert_eq!(binding.gates, ["GATE-WS-02"]);
    let mut opts = RunOptions::for_scratch(root.clone(), scratch("receipt"));
    opts.milestone = Milestone::M0;
    opts.filter = Some(ENTRY.to_owned());
    let run = run_tier(&table, &opts).unwrap();
    assert!(!run.has_failure, "{}", run.text_summary);
    let (receipt, hash) = read_and_verify_receipt(&run.receipt_path).unwrap();
    assert_eq!(hash, run.receipt_hash);
    assert_eq!(receipt.entries.len(), 1);
    let entry = &receipt.entries[0];
    assert_eq!(entry.id, ENTRY);
    assert_eq!(receipt.gates.len(), 1);
    assert_eq!(receipt.gates[0].id, "GATE-WS-02");
    let oracles = OracleRegister::load(&root).unwrap();
    let admission = &oracles.get("b3sum").unwrap().admission;
    if admission.status == AdmissionStatus::NotAdmitted {
        // The comparison runs before admission but cannot earn gate credit.
        assert_eq!(entry.outcome, "obligation");
        let reason = entry.first_diff.as_deref().unwrap();
        assert!(
            reason.contains("13 schemas matched both spellings"),
            "{reason}"
        );
        assert_eq!(receipt.gates[0].line, "not-eligible");
    } else {
        assert_eq!(entry.outcome, "pass");
        assert_eq!(entry.measured.as_ref().unwrap().value, "13");
    }
}

#[test]
fn ka_781_wrong_digest_fails_even_before_admission() {
    let root = registry::root().unwrap();
    let copy = scratch("wrong-digest");
    let capture = fs::read_to_string(root.join(FIXTURE)).unwrap();
    let fixture = parse_and_verify_fixture(&capture, FIXTURE).unwrap();
    // A path from the capture must never select a scratch write destination.
    for path in [
        ORACLES_PATH,
        "tools/oracle/key_order_pair.py",
        "registries/formats.toml",
    ] {
        let dest = copy.join(path);
        fs::create_dir_all(dest.parent().unwrap()).unwrap();
        fs::copy(root.join(path), dest).unwrap();
    }
    let Some(Value::Table(digests)) = fixture.payload.get("digests") else {
        panic!("KA-781 capture has no digest table");
    };
    // Repair the scratch checksum so only the actual domain comparison can catch this.
    let digest = digests.get("frob.cert/1").unwrap().as_str().unwrap();
    let bad = capture.replacen(digest, &"0".repeat(64), 1);
    let bad = replace_bytes_sha256_line(&bad, &compute_fixture_bytes_sha256(&bad));
    parse_and_verify_fixture(&bad, FIXTURE).unwrap();
    fs::create_dir_all(copy.join(FIXTURE).parent().unwrap()).unwrap();
    fs::write(copy.join(FIXTURE), bad).unwrap();
    let table = builtins::g0_table().unwrap();
    let outcome = (table.get(ENTRY).unwrap().run)(&mut Ctx {
        seed: 0,
        tier: Tier::G0Laws,
        site: Site::Host,
        milestone: Milestone::M0,
        workspace_root: copy,
        requested_count: None,
        target_count: None,
    });
    let Outcome::Fail { first_diff, .. } = outcome else {
        panic!("a forged digest must fail: {outcome:?}");
    };
    assert!(
        first_diff.contains("frob.cert/1") && first_diff.contains(&"0".repeat(64)),
        "{first_diff}"
    );
}

#[test]
fn ka784_gate_extension_names_stale_stack_lock() {
    const PATH: &str = "docs/derivations/workspace-plants.md";
    let bytes = fs::read(registry::root().unwrap().join(PATH)).unwrap();
    let derivation = parse_derivation_bytes(&bytes, PATH).unwrap();
    let rows = &derivation.front_matter.row_entries;
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].id, "KA-784");
    assert!(
        rows[0]
            .tests
            .iter()
            .any(|t| t == "xtask::plants::plant_matrix_diagonal")
    );

    // Check the extension itself. The table also names the finding, so a
    // whole-document substring search would miss deletion of the note.
    let (_, body) = split_front_matter(&bytes, PATH).unwrap();
    let body = std::str::from_utf8(body).unwrap();
    let has_extension = |text: &str| {
        text.split("\n\n").any(|paragraph| {
            [
                "Gate extends",
                "stale stack lock",
                "stack.pin",
                "check-stack",
                "N33a-05",
            ]
            .iter()
            .all(|term| paragraph.contains(term))
        })
    };
    assert!(has_extension(body));
    let missing = body
        .split("\n\n")
        .filter(|p| !p.contains("Gate extends"))
        .collect::<Vec<_>>()
        .join("\n\n");
    assert!(missing.contains("stack.pin"));
    assert!(!has_extension(&missing));
}
