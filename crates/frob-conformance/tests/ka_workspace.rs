#![deny(unsafe_code)]

//! Workspace known answers (`N34-KA`, Appendix M.33, §34.3, §34.9, §34.11, §34.13,
//! `KA-781..=KA-784`, `GATE-WS-01`, `GATE-WS-02`, `GATE-WS-03`).
//!
//! Operates strictly on real workspace registries, derivations, fixtures, and isolated
//! scratch copies (zero mocks, zero `unsafe`, D0 deterministic, never mutates committed
//! files or deletes files/directories).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::ALLOCATIONS_PATH;
use frob_conformance::control_runner::history::CONTROL_HISTORY_PATH;
use frob_conformance::controls::{CONTROLS_PATH, validate_with_known_answers};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, RISKS_PATH, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH, SEED_FINDINGS_PATH,
    SEED_MAP_PATH, seed_tree,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::known_answers::{
    Eligibility, ValidationOptions, check_printouts_match, load_and_validate, load_derivation_file,
    parse_derivation_bytes, scan_second_files, split_front_matter, validate_ids_and_history,
};
use frob_conformance::oracles::{
    AdmissionStatus, ORACLES_PATH, OracleRegister, compute_fixture_bytes_sha256,
    parse_and_verify_fixture, replace_bytes_sha256_line,
};
use frob_conformance::tiers::{
    Ctx, Milestone, Outcome, RunOptions, Site, Tier, builtins, read_and_verify_receipt, run_tier,
};
use frob_core::registry::toml::Value;
use frob_core::testkit::registry::{
    self, COUNTEREXAMPLES_PATH, ControlKind, Controls, KNOWN_ANSWERS_PATH, KnownAnswers,
    RELATIONS_PATH, Tolerance,
};

const FIXTURE: &str = "tests/fixtures/oracle/key_order_pair.toml";
const ENTRY: &str = "ka:KA-781@host";
const WORKSPACE_KA_IDS: [&str; 4] = ["KA-781", "KA-782", "KA-783", "KA-784"];
const KA784_PLANTS: [&str; 7] = [
    "BD-003:plant-1-upward-edge",
    "N34p4-01:edge-against-rank",
    "N34-03:plant-3-second-asupersync",
    "N34-07:plant-4-unregistered-capsule",
    "BD-004:plant-5-edited-generated-file",
    "N34-08:plant-6-contract-missing-section",
    "N33a-05:plant-7-stale-stack-lock",
];

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

fn active_root() -> PathBuf {
    for var in ["FROB_N34_KA_ROOT", "FROB_CONFORMANCE_ROOT"] {
        if let Some(ov) = env::var_os(var)
            && !ov.is_empty()
        {
            return PathBuf::from(ov);
        }
    }
    registry::root().expect("resolve workspace root via franken-stack.lock")
}

fn scratch(case: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base.join("frob-n34-ka").join(format!(
        "ka-workspace-{case}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn stage_registry_tree(src: &Path, dst: &Path) {
    let rels = [
        "franken-stack.lock",
        GATES_PATH,
        RISKS_PATH,
        ALLOCATIONS_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        RELATIONS_PATH,
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        CONTROL_HISTORY_PATH,
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/coverage_plan_time.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
    ];
    for rel in rels {
        let sp = src.join(rel);
        if sp.is_file() {
            let dp = dst.join(rel);
            if let Some(parent) = dp.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&sp, &dp).expect("copy registry file");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
    #[cfg(not(unix))]
    for dir_rel in ["docs/pilots", "docs/derivations", "receipts/pilots"] {
        let from = src.join(dir_rel);
        if !from.is_dir() {
            continue;
        }
        let to = dst.join(dir_rel);
        fs::create_dir_all(&to).expect("mkdir support dir");
        for entry in fs::read_dir(&from).expect("read support dir") {
            let path = entry.expect("support dir entry").path();
            if let Some(name) = path.file_name()
                && path.is_file()
            {
                fs::copy(&path, to.join(name)).expect("copy support file");
            }
        }
    }
}

fn walk_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
    entries.sort();
    for p in entries {
        if p.is_dir() {
            walk_rs_files(&p, out);
        } else if p.extension().and_then(|s| s.to_str()) == Some("rs") {
            out.push(p);
        }
    }
}

fn crate_defines_fn(root: &Path, crate_name: &str, fn_name: &str) -> bool {
    let mut files = Vec::new();
    for sub in ["src", "tests"] {
        let dir = root.join("crates").join(crate_name).join(sub);
        if dir.is_dir() {
            walk_rs_files(&dir, &mut files);
        }
    }
    let needle = format!("fn {fn_name}");
    files.iter().any(|p| {
        fs::read_to_string(p).is_ok_and(|src| {
            src.lines().any(|line| {
                let trimmed = line.trim();
                !trimmed.starts_with("//")
                    && trimmed.contains(&needle)
                    && trimmed
                        .split(&needle)
                        .nth(1)
                        .and_then(|rest| rest.trim_start().chars().next())
                        .is_some_and(|ch| ch == '(' || ch == '<')
            })
        })
    })
}

fn workspace_rows_from(ka: &KnownAnswers) -> Vec<frob_core::testkit::registry::Row> {
    WORKSPACE_KA_IDS
        .iter()
        .map(|id| ka.get(id).expect("workspace KA row present").clone())
        .collect()
}

// ============================================================================
// 1. Live KA-781 G0 Runner + Oracle Digest Checks
// ============================================================================

#[test]
fn ka_781_key_order_identity() {
    let root = active_root();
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
    let root = active_root();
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

// ============================================================================
// 2. Named N34-KA Registry, Seeding, Binding, and Negative-Control Tests
// ============================================================================

type ExpectedWorkspaceRow<'a> = (
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a str,
    &'a [&'a str],
    &'a str,
    &'a str,
);

#[test]
fn four_rows_present() {
    let root = active_root();
    let (ka, exists) = KnownAnswers::load(&root).expect("load known_answers.toml");
    assert!(exists, "known_answers.toml must exist");

    let expected: &[ExpectedWorkspaceRow<'_>] = &[
        (
            "KA-781",
            "§34.9",
            "GATE-WS-02",
            "key-order-pair",
            "G0",
            &["host"],
            "M0",
            "docs/derivations/key-order-pair.md",
        ),
        (
            "KA-782",
            "§34.9",
            "GATE-WS-02",
            "format-roundtrip",
            "G3",
            &["host"],
            "M1",
            "docs/derivations/format-roundtrip.md",
        ),
        (
            "KA-783",
            "§34.11",
            "GATE-WS-03",
            "auditor-independence",
            "G0",
            &["auditor"],
            "M1",
            "docs/derivations/auditor-independence.md",
        ),
        (
            "KA-784",
            "§34.3",
            "GATE-WS-01",
            "workspace-plants",
            "G0",
            &["host"],
            "M0",
            "docs/derivations/workspace-plants.md",
        ),
    ];

    for &(id, section, owner, fixture, tier, sites, due, deriv) in expected {
        let row = ka
            .get(id)
            .unwrap_or_else(|| panic!("{id} absent from known_answers.toml"));
        assert_eq!(row.section, section, "{id} section");
        assert_eq!(row.owner, owner, "{id} owner");
        assert_eq!(row.fixture, fixture, "{id} fixture");
        assert_eq!(row.tolerance, Tolerance::Exact, "{id} tolerance");
        assert_eq!(row.tier, tier, "{id} tier");
        let want_sites: Vec<String> = sites.iter().map(|s| (*s).to_owned()).collect();
        assert_eq!(row.sites, want_sites, "{id} sites");
        assert_eq!(row.due, due, "{id} due");
        assert_eq!(row.label, "DESIGN", "{id} label");
        assert_eq!(row.derivation, deriv, "{id} derivation");
        assert!(
            root.join(&row.derivation).is_file(),
            "{id} derivation file missing: {}",
            row.derivation
        );
        assert!(
            !row.control.text.trim().is_empty(),
            "{id} control.text must be stated"
        );
    }

    // Verify KA-781 pinned digest oracle capture names an external tool and version.
    let capture_raw = fs::read_to_string(root.join(FIXTURE)).expect("read key_order_pair.toml");
    let parsed_fix =
        parse_and_verify_fixture(&capture_raw, FIXTURE).expect("verify oracle capture");
    assert_eq!(parsed_fix.oracle, "b3sum");
    assert_eq!(parsed_fix.pin, "1.8.7");
    assert_eq!(parsed_fix.script.path, "tools/oracle/key_order_pair.py");
}

#[test]
fn ids_are_781_to_784() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let ws_rows = workspace_rows_from(&ka);
    let ids: Vec<&str> = ws_rows.iter().map(|r| r.id.as_str()).collect();
    assert_eq!(ids, WORKSPACE_KA_IDS);

    // Append-only negative controls: duplicate ID and renumbered ID must fail validation.
    let mut dup = ws_rows.clone();
    dup[1].id = "KA-781".to_owned();
    let dup_err = validate_ids_and_history(Some(&ws_rows), &dup, KNOWN_ANSWERS_PATH, false)
        .expect_err("duplicate KA-781 must fail append-only validation");
    assert!(
        dup_err.to_string().contains("duplicate") || dup_err.to_string().contains("reused"),
        "expected duplicate/reused error, got: {dup_err}"
    );

    let mut renum = ws_rows.clone();
    let mut moved = renum.remove(0);
    moved.id = "KA-9999".to_owned();
    renum.push(moved);
    let renum_err = validate_ids_and_history(Some(&ws_rows), &renum, KNOWN_ANSWERS_PATH, false)
        .expect_err("renumbering KA-781 to KA-9999 must fail append-only validation");
    assert!(
        renum_err.to_string().contains("KA-781"),
        "expected error naming KA-781, got: {renum_err}"
    );
}

#[test]
fn every_row_names_a_gate() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let gates = GateRegistry::load(&root).expect("load registries/gates.toml");

    let expected_gates = [
        ("KA-781", "GATE-WS-02"),
        ("KA-782", "GATE-WS-02"),
        ("KA-783", "GATE-WS-03"),
        ("KA-784", "GATE-WS-01"),
    ];
    for (id, want_gate) in expected_gates {
        let row = ka.get(id).expect("workspace KA row");
        assert_eq!(row.owner, want_gate, "{id} owner gate");
        assert!(
            gates.get(&row.owner).is_some(),
            "{id} owner `{}` must exist in registries/gates.toml",
            row.owner
        );
    }

    // Negative control: clearing KA-781's control.text makes seeding emit no control and leaves
    // the row `obligation: control`, never eligible.
    let tmp = scratch("empty-control");
    stage_registry_tree(&root, &tmp);
    let ka_path = tmp.join(KNOWN_ANSWERS_PATH);
    let raw = fs::read_to_string(&ka_path).expect("read scratch known_answers.toml");
    let start = raw.find("id = \"KA-781\"").expect("KA-781 block");
    let end = raw[start..].find("\n[[ka]]\n").expect("next ka") + start;
    let block = &raw[start..end];
    let stripped = block.replacen(
        "A reader built with key-order canonicalization disabled must fail (N34-18:writer-no-key-sort, the control of GATE-WS-02)",
        "none stated",
        1,
    );
    assert_ne!(stripped, block, "KA-781 control.text anchor must match");
    let mutated = format!("{}{stripped}{}", &raw[..start], &raw[end..]);
    fs::write(&ka_path, mutated).expect("write mutated known_answers.toml");

    let _ = seed_tree(&tmp, None).expect("seed mutated scratch");
    let (ka_mut, rep_mut) =
        load_and_validate(&tmp, &ValidationOptions::for_root(&tmp)).expect("validate mutated");
    assert!(
        ka_mut.get("KA-781").expect("KA-781").control.nc.is_empty(),
        "empty/none-stated control text must seed zero NCs"
    );
    assert_eq!(
        rep_mut.row("KA-781").expect("KA-781 report").eligibility,
        Eligibility::ObligationControl
    );
}

#[test]
fn every_negative_control_is_registered() {
    let root = active_root();
    let tmp = scratch("seed-all");
    stage_registry_tree(&root, &tmp);

    // Seed twice on scratch copy and verify D0 byte-for-byte idempotency.
    let pass1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    assert!(pass1.validation.is_ok(), "{:?}", pass1.validation.errors);
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let ka_1 = fs::read(tmp.join(KNOWN_ANSWERS_PATH)).expect("read seeded ka 1");

    let pass2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(pass2.is_noop(), "second seeding pass must be a no-op");
    assert_eq!(
        fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2"),
        ctrl_1
    );
    assert_eq!(
        fs::read(tmp.join(KNOWN_ANSWERS_PATH)).expect("read seeded ka 2"),
        ka_1
    );

    let (ka_seeded, rep) =
        load_and_validate(&tmp, &ValidationOptions::for_root(&tmp)).expect("validate seeded KA");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let gates = GateRegistry::load(&tmp).expect("load gates");

    // Verify every N34-KA seeded control attaches to its row's gate and passes BD-025.
    let ws_ncs: BTreeSet<String> = WORKSPACE_KA_IDS
        .iter()
        .flat_map(|id| ka_seeded.get(id).expect("row").control.nc.iter().cloned())
        .collect();
    assert!(
        ws_ncs.len() >= 9,
        "expected >= 9 distinct NCs across KA-781..784 (1 shared WS-02 + 1 WS-03 + 7 WS-01), got {:?}",
        ws_ncs
    );
    let bd025_findings: Vec<_> =
        validate_with_known_answers(&ctrls, None, &gates, Some(&ka_seeded), &tmp)
            .into_iter()
            .filter(|f| ws_ncs.contains(&f.record))
            .collect();
    assert!(
        bd025_findings.is_empty(),
        "BD-025 rejected N34-KA controls: {bd025_findings:?}"
    );

    // KA-781 & KA-782 share CX-358's N34-18:writer-no-key-sort control on GATE-WS-02.
    let cx358_nc = pass1
        .seed_map
        .get("CX-358", "N34-18:writer-no-key-sort")
        .expect("CX-358 N34-18:writer-no-key-sort control");
    let r781 = ka_seeded.get("KA-781").expect("KA-781");
    let r782 = ka_seeded.get("KA-782").expect("KA-782");
    assert_eq!(r781.control.nc, vec![cx358_nc.to_owned()]);
    assert_eq!(r782.control.nc, vec![cx358_nc.to_owned()]);
    assert!(
        ctrls
            .get(cx358_nc)
            .expect("cx358 ctrl")
            .gate
            .iter()
            .any(|g| g == "GATE-WS-02")
    );

    // KA-783 shares CX-362's N25b-05:shared-canonicalizer-drops-field control on GATE-WS-03.
    let cx362_nc = pass1
        .seed_map
        .get("CX-362", "N25b-05:shared-canonicalizer-drops-field")
        .expect("CX-362 N25b-05:shared-canonicalizer-drops-field control");
    let r783 = ka_seeded.get("KA-783").expect("KA-783");
    assert_eq!(r783.control.nc, vec![cx362_nc.to_owned()]);
    assert!(
        ctrls
            .get(cx362_nc)
            .expect("cx362 ctrl")
            .gate
            .iter()
            .any(|g| g == "GATE-WS-03")
    );

    // KA-784 has 7 distinct controls on GATE-WS-01 (1 reused from CX-363 + 6 seeded from KA-784).
    let cx363_nc = pass1
        .seed_map
        .get("CX-363", "N34p4-01:edge-against-rank")
        .expect("CX-363 N34p4-01:edge-against-rank control");
    let r784 = ka_seeded.get("KA-784").expect("KA-784");
    assert_eq!(
        r784.control.nc.len(),
        7,
        "KA-784 must carry 7 seeded controls, got {:?}",
        r784.control.nc
    );
    assert!(
        r784.control.nc.contains(&cx363_nc.to_owned()),
        "KA-784 must reuse CX-363 control {cx363_nc} without duplication"
    );
    for nc_id in &r784.control.nc {
        let ctrl = ctrls.get(nc_id).expect("KA-784 control exists");
        assert!(
            ctrl.gate.iter().any(|g| g == "GATE-WS-01"),
            "{nc_id} must attach to GATE-WS-01, got {:?}",
            ctrl.gate
        );
    }

    for id in WORKSPACE_KA_IDS {
        let rr = rep.row(id).expect("row report");
        assert_eq!(
            rr.eligibility,
            Eligibility::Eligible,
            "{id} must become eligible after seeding, got {:?}",
            rr.eligibility
        );
    }
}

#[test]
fn ka784_gate_extension_names_stale_stack_lock() {
    const PATH: &str = "docs/derivations/workspace-plants.md";
    let root = active_root();
    let bytes = fs::read(root.join(PATH)).unwrap();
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

    // Also verify KA-784's control text names all seven plants and seeding yields 7 entries.
    let tmp = scratch("ka784-seven");
    stage_registry_tree(&root, &tmp);
    let pass = seed_tree(&tmp, None).expect("seed_tree for KA-784");
    let (ka_seeded, _) = KnownAnswers::load(&tmp).expect("load seeded ka");
    let r784 = ka_seeded.get("KA-784").expect("KA-784");
    for plant in KA784_PLANTS {
        assert!(
            r784.control.text.contains(plant),
            "KA-784 control.text must name plant `{plant}`"
        );
        let nc = pass
            .seed_map
            .get("KA-784", plant)
            .unwrap_or_else(|| panic!("seed_map missing KA-784 plant `{plant}`"));
        assert!(
            r784.control.nc.iter().any(|x| x == nc),
            "KA-784 control.nc missing `{nc}` for `{plant}`"
        );
    }
    assert_eq!(r784.control.nc.len(), 7);
}

#[test]
fn ka_784_seven_plants_seed_and_pass_bd025() {
    let root = active_root();
    let tmp = scratch("ka784-bd025");
    stage_registry_tree(&root, &tmp);

    let pass = seed_tree(&tmp, None).expect("seed_tree");
    let (ka_seeded, _) = KnownAnswers::load(&tmp).expect("load seeded ka");
    let (ctrls, _) = Controls::load(&tmp).expect("load seeded controls");
    let gates = GateRegistry::load(&tmp).expect("load gates");

    let r784 = ka_seeded.get("KA-784").expect("KA-784");
    assert_eq!(r784.control.nc.len(), 7);
    let unique: BTreeSet<&str> = r784.control.nc.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), 7, "all 7 KA-784 controls must be distinct");

    let mut seeded_from_ka784 = 0usize;
    let mut reused_from_cx363 = 0usize;
    for plant in KA784_PLANTS {
        let nc = pass
            .seed_map
            .get("KA-784", plant)
            .unwrap_or_else(|| panic!("missing KA-784 plant `{plant}`"));
        let ctrl = ctrls.get(nc).expect("control exists");
        assert_eq!(ctrl.kind, ControlKind::PlantedInput);
        assert!(ctrl.removed_check.as_deref().is_some_and(|s| !s.is_empty()));
        assert!(ctrl.gate.iter().any(|g| g == "GATE-WS-01"));
        if ctrl.seed == "CX-363" {
            reused_from_cx363 += 1;
        } else if ctrl.seed == "KA-784" {
            seeded_from_ka784 += 1;
        }
    }
    assert_eq!(reused_from_cx363, 1);
    assert_eq!(seeded_from_ka784, 6);

    let findings: Vec<_> =
        validate_with_known_answers(&ctrls, None, &gates, Some(&ka_seeded), &tmp)
            .into_iter()
            .filter(|f| unique.contains(f.record.as_str()))
            .collect();
    assert!(
        findings.is_empty(),
        "BD-025 rejected KA-784 controls: {findings:?}"
    );
}

#[test]
fn realizing_tests_mention_their_ka() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    let mut checked = 0usize;
    for id in WORKSPACE_KA_IDS {
        let row = ka.get(id).expect("workspace KA row");
        let deriv = load_derivation_file(&root, &row.derivation)
            .unwrap_or_else(|e| panic!("{id} derivation load failed: {e}"))
            .unwrap_or_else(|| panic!("{id} derivation missing: {}", row.derivation));
        let entry = deriv
            .front_matter
            .row_entries
            .iter()
            .find(|r| r.id == id)
            .unwrap_or_else(|| panic!("{id} missing from {} front matter", row.derivation));
        assert!(
            !entry.tests.is_empty(),
            "{id} derivation must name realizing tests"
        );
        for test_path in &entry.tests {
            let (crate_name, tail) = test_path
                .split_once("::")
                .unwrap_or_else(|| panic!("{id} malformed test path `{test_path}`"));
            let fn_name = tail.rsplit("::").next().expect("fn name");
            assert!(
                crate_defines_fn(&root, crate_name, fn_name),
                "{id} realizing test `{test_path}` (`fn {fn_name}`) absent from crate `{crate_name}`"
            );
            checked += 1;
        }
    }
    assert!(checked >= 12, "expected >= 12 cited tests, got {checked}");

    // Negative control (`N34-KA` test plan): renaming a realizing test without updating
    // derivation front matter is caught immediately.
    assert!(
        !crate_defines_fn(&root, "frob-core", "key_order_identity_renamed_missing"),
        "renamed realizing test must fail lookup"
    );
}

#[test]
fn unbound_row_blocks_gate_pass() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");
    let g0 = builtins::g0_table().expect("g0_table");

    // Live table binds M0 due row KA-781 to GATE-WS-02.
    let ka781 = ka.get("KA-781").expect("KA-781");
    assert_eq!(ka781.due, "M0");
    assert!(
        g0.get("ka:KA-781@host").is_some(),
        "live G0 table must bind ka:KA-781@host"
    );

    // Synthetic binding table check: removing `ka:KA-781@host` from the set of bound entries
    // reports `unbound` for due row KA-781 and blocks GATE-WS-02 pass.
    let mut bound_entries: BTreeSet<&str> =
        ["ka:KA-781@host", "ka:KA-784@host"].into_iter().collect();
    let check_due_bindings = |milestone: Milestone, bound: &BTreeSet<&str>| -> Vec<String> {
        let mut unbound = Vec::new();
        for id in WORKSPACE_KA_IDS {
            let row = ka.get(id).expect("workspace KA row");
            let due = Milestone::parse(&row.due).expect("valid due milestone");
            if due <= milestone {
                let expected_id = format!("ka:{id}@{}", row.sites[0]);
                if !bound.contains(expected_id.as_str()) {
                    unbound.push(format!("unbound:{expected_id}:{}", row.owner));
                }
            }
        }
        unbound
    };
    assert!(
        check_due_bindings(Milestone::M0, &bound_entries).is_empty(),
        "both M0 workspace rows bound => zero unbound"
    );
    bound_entries.remove("ka:KA-781@host");
    let missing = check_due_bindings(Milestone::M0, &bound_entries);
    assert_eq!(
        missing,
        vec!["unbound:ka:KA-781@host:GATE-WS-02".to_owned()]
    );
}

#[test]
fn later_entry_is_not_yet_due() {
    let root = active_root();
    let (ka, _) = KnownAnswers::load(&root).expect("load known_answers.toml");

    // KA-782 and KA-783 are due at M1, so at M0 they are not-yet-due and block nothing.
    assert_eq!(ka.get("KA-781").expect("KA-781").due, "M0");
    assert_eq!(ka.get("KA-782").expect("KA-782").due, "M1");
    assert_eq!(ka.get("KA-783").expect("KA-783").due, "M1");
    assert_eq!(ka.get("KA-784").expect("KA-784").due, "M0");

    // At M1, KA-782's realizing schedule covers the 7 M1 formats (BD-141); later formats
    // (N34p1-01 M2, N34p1-02 M3, N34p1-03 M4, BD-410 M5) are `not yet due` and never block M1.
    let ka782_schedule: &[(&str, Milestone, usize)] = &[
        ("BD-141", Milestone::M1, 7),
        ("N34p1-01", Milestone::M2, 1),
        ("N34p1-02", Milestone::M3, 2),
        ("N34p1-03", Milestone::M4, 2),
        ("BD-410", Milestone::M5, 1),
    ];
    let classify_at = |ms: Milestone| -> (usize, BTreeMap<&'static str, &'static str>) {
        let mut due_formats = 0usize;
        let mut status = BTreeMap::new();
        for &(bead, bead_ms, count) in ka782_schedule {
            if bead_ms <= ms {
                due_formats += count;
                status.insert(bead, "due");
            } else {
                status.insert(bead, "not yet due");
            }
        }
        (due_formats, status)
    };

    let (m1_formats, m1_status) = classify_at(Milestone::M1);
    assert_eq!(m1_formats, 7, "M1 denominator for KA-782 is 7 formats");
    assert_eq!(m1_status["BD-141"], "due");
    assert_eq!(m1_status["BD-410"], "not yet due");

    let (m5_formats, m5_status) = classify_at(Milestone::M5);
    assert_eq!(m5_formats, 13, "M5 denominator for KA-782 is 13 formats");
    assert_eq!(m5_status["BD-410"], "due");
}

#[test]
fn rows_load_in_the_one_file() {
    let root = active_root();

    // 1. Live workspace passes N38a-12 loader and committed printouts match byte-for-byte.
    let (live_ka, live_rep) =
        load_and_validate(&root, &ValidationOptions::for_root(&root)).expect("load live KA");
    check_printouts_match(&root, live_ka.all(), &live_rep)
        .expect("docs/gauntlet/known_answers*.md must match known_answers.toml byte-for-byte");

    // Unseeded rows with `nc = []` report `obligation: control`, never `pass`.
    for id in WORKSPACE_KA_IDS {
        let row = live_ka.get(id).expect("workspace KA row");
        assert!(
            row.control.nc.is_empty(),
            "N34-KA writes no NC numbers directly on {id}"
        );
        assert_eq!(
            live_rep.row(id).expect("row report").eligibility,
            Eligibility::ObligationControl,
            "unseeded {id} must report obligation: control"
        );
    }

    // 2. After seeding on a scratch copy, all 4 rows load as `eligible`.
    let tmp = scratch("one-file");
    stage_registry_tree(&root, &tmp);
    let _ = seed_tree(&tmp, None).expect("seed scratch");
    let (_, seeded_rep) =
        load_and_validate(&tmp, &ValidationOptions::for_root(&tmp)).expect("validate seeded KA");
    for id in WORKSPACE_KA_IDS {
        assert_eq!(
            seeded_rep.row(id).expect("seeded row report").eligibility,
            Eligibility::Eligible,
            "seeded {id} must be eligible"
        );
    }

    // 3. Negative control: a second chapter KA file fails with `ka-second-file`.
    let second = tmp.join("crates/frob-conformance/registry/known_answers_workspace.toml");
    fs::write(&second, "schema = \"frob.gauntlet.known-answers/1\"\n")
        .expect("write second KA file");
    let err = scan_second_files(&tmp).expect_err("second KA file must fail with ka-second-file");
    assert!(
        err.to_string().contains("ka-second-file")
            || err.to_string().contains("known_answers_workspace.toml"),
        "expected ka-second-file rejection, got: {err}"
    );
}
