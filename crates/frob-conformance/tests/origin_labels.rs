#![deny(unsafe_code)]

//! Integration, recorder, lint, and negative-control tests for origin labels
//! (`synthetic` and `development-oracle`) (`N38b-07`, `INV-GAUNT-04`, `GATE-GAUNT-01`,
//! `GATE-GAUNT-05`).
//!
//! Every recorder test builds a real scratch Git repository with real files under the OS temp dir
//! (never touches the checkout of record and never deletes files).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

use frob_conformance::control_runner::CONTROL_HISTORY_PATH;
use frob_conformance::controls::CONTROLS_PATH;
use frob_conformance::origin::{
    FixtureError, FixtureKind, ORIGIN_HOOK_NAME, development_oracle_leaf, lint_fixture_headers,
    lint_report_template_text, lint_report_templates, lint_synthetic_evidence_lines,
    lint_synthetic_evidence_source, load_fixture, load_fixture_from_bytes, stand_in_leaf,
};
use frob_conformance::parity::{Comparison, ParityStatus};
use frob_conformance::reasons::HarnessReason;
use frob_conformance::register::Status;
use frob_conformance::register::record::{CHECKS, RecordOptions, record_gate, snapshot_checks};
use frob_conformance::tiers::{
    ControlRunOutcome, GauntletReceipt, Measured, Outcome, ReceiptControl, ReceiptCounts,
    ReceiptEntry, ReceiptGate, ReceiptMeasured, Site, Tier, format_text_summary, write_receipt,
};
use frob_core::evidence::{ClaimKind, ClaimProduct, ConditionFlag, DetClass};
use frob_core::id::hash_blob;
use frob_core::json::{self, Limits};
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::registry;

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const CLAIM_A: &str = "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

fn workspace_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_ORIGIN_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    registry::root().expect("locate workspace root")
}

struct ScratchRepo {
    root: PathBuf,
    head: String,
}

impl ScratchRepo {
    fn new(name: &str, impl_sessions: &[&str]) -> Self {
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = env::temp_dir().join(format!("frob-n38b07-{name}-{}-{seq}", std::process::id()));
        fs::create_dir_all(root.join("registries")).expect("mkdir registries");
        fs::create_dir_all(root.join("crates/frob-conformance/registry")).expect("mkdir reg");
        fs::create_dir_all(root.join("target/gauntlet/receipts")).expect("mkdir receipts");
        fs::create_dir_all(root.join("receipts/gates")).expect("mkdir committed receipts");
        fs::create_dir_all(root.join("docs/delivery/logs")).expect("mkdir logs");
        fs::create_dir_all(root.join("fixtures")).expect("mkdir fixtures");
        fs::create_dir_all(root.join("evidence")).expect("mkdir evidence");

        git(&root, &["init", "-q"]);
        git(&root, &["config", "user.email", "test@franken.invalid"]);
        git(&root, &["config", "user.name", "Franken Test"]);
        git(&root, &["config", "commit.gpgsign", "false"]);

        for (idx, sess) in impl_sessions.iter().enumerate() {
            let f = root.join(format!("capability_{idx}.txt"));
            fs::write(&f, format!("impl {sess} {idx}\n")).expect("write impl file");
            git(&root, &["add", "."]);
            let msg = format!("implement capability {idx}\n\nFrob-Session: {sess}");
            git(&root, &["commit", "-q", "-m", &msg]);
        }
        let head = git_stdout(&root, &["rev-parse", "HEAD"]);
        Self { root, head }
    }

    fn write_gates(&self, toml: &str) -> PathBuf {
        let p = self.root.join("registries/gates.toml");
        fs::write(&p, toml).expect("write gates.toml");
        p
    }

    fn write_controls(&self, toml: &str) -> PathBuf {
        let p = self.root.join(CONTROLS_PATH);
        fs::write(&p, toml).expect("write controls.toml");
        p
    }

    fn write_receipt(&self, receipt: &GauntletReceipt) -> (PathBuf, String) {
        write_receipt(&self.root.join("target/gauntlet/receipts"), receipt)
            .expect("write canonical receipt")
    }

    /// Write a receipt copy with its top-level `"origin"` array stripped and re-hashed under the
    /// stripped bytes' BLAKE3 digest so Step 1 hash verification passes and Step 7
    /// `origin_labels_admissible` is the sole enforcing check.
    fn write_stripped_origin_receipt(&self, receipt: &GauntletReceipt) -> (PathBuf, String) {
        let canonical = receipt.to_canonical_bytes().expect("canonical receipt");
        let original = String::from_utf8(canonical.as_bytes().to_vec()).expect("utf8 json");
        let stripped = strip_origin_member_json(&original);
        assert_ne!(
            stripped, original,
            "strip_origin_member_json must actually remove the origin member"
        );
        // Verify the stripped JSON is still strictly canonical JSON.
        let admitted = json::admit(stripped.as_bytes(), &Limits::default()).expect("valid json");
        let recanon = admitted.into_canonical().expect("recanon");
        assert_eq!(recanon.as_bytes(), stripped.as_bytes());
        let hash = hash_blob(stripped.as_bytes()).to_hex();
        let path = self
            .root
            .join("target/gauntlet/receipts")
            .join(format!("{hash}.json"));
        fs::write(&path, stripped.as_bytes()).expect("write stripped receipt");
        (path, hash)
    }
}

fn strip_origin_member_json(canonical_json: &str) -> String {
    for pattern in [
        r#","origin":["development-oracle","synthetic"]"#,
        r#","origin":["synthetic"]"#,
        r#","origin":["development-oracle"]"#,
    ] {
        if canonical_json.contains(pattern) {
            return canonical_json.replacen(pattern, "", 1);
        }
    }
    canonical_json.to_owned()
}

fn git(root: &Path, args: &[&str]) {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&out.stderr)
    );
}

fn git_stdout(root: &Path, args: &[&str]) -> String {
    let out = Command::new("git")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .expect("run git");
    assert!(out.status.success(), "git {args:?} failed");
    String::from_utf8_lossy(&out.stdout).trim().to_owned()
}

fn std_controls() -> &'static str {
    r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0001"
seed = "GATE-TEST-01"
gate = ["GATE-TEST-01"]
kind = "planted-input"
target = "frob-conformance::origin::test"
defect = "planted defect"
expect = "fails with code 1"
fixture = "fixtures/gauntlet/v0_empty_controls.toml"
due = "M0"
state = "runnable"
"#
}

fn gate_toml(id: &str, claim: &str, tier: &str) -> String {
    format!(
        r#"schema = "frob.gates/1"

[[gate]]
id = "{id}"
kind = "convergence"
claim = "{claim}"
claim_id = "{CLAIM_A}"
section = "38.14"
threshold = "origin labels preserved"
milestone = "M0"
tier = ["{tier}"]
controls = ["NC-0001"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
    )
}

fn make_receipt(commit: &str, tier: Tier, gate_id: &str, entry: ReceiptEntry) -> GauntletReceipt {
    GauntletReceipt {
        schema: "frob.gauntlet.receipt/1".to_owned(),
        tier,
        filter: format!("gate:{gate_id}"),
        commit: commit.to_owned(),
        dirty: false,
        toolchain: "rustc-nightly-2026-07-06".to_owned(),
        fingerprint: "host-cpu-fp".to_owned(),
        seed: 0,
        profile: "dev".to_owned(),
        started: "2026-11-25T12:00:00Z".to_owned(),
        wall_ms: 8,
        entries: vec![entry],
        controls: vec![ReceiptControl {
            id: "NC-0001".to_owned(),
            gate: gate_id.to_owned(),
            outcome: ControlRunOutcome::Caught,
        }],
        gates: vec![ReceiptGate {
            id: gate_id.to_owned(),
            line: "pass".to_owned(),
            reduced: None,
        }],
        counts: ReceiptCounts {
            known_answers: None,
            pass: 1,
            fail: 0,
            refused: 0,
            skipped: 0,
            obligations: 0,
        },
        session: "session:runner".to_owned(),
        stack_receipt: BUILT_UNDER.receipt.to_string(),
        stack_dev: false,
        build_identity: "depgraph-receipt".to_owned(),
        planted: None,
    }
}

fn synthetic_entry(id: &str) -> ReceiptEntry {
    ReceiptEntry {
        id: id.to_owned(),
        site: Site::Host,
        outcome: "pass".to_owned(),
        measured: Some(ReceiptMeasured {
            class: None,
            parity: None,
            name: "wheel_loop_radii_measured_and_target".to_owned(),
            value: "0.9207/1.4820".to_owned(),
            unit: "ratio".to_owned(),
            threshold: "== 0.9207/1.4820 at four decimals".to_owned(),
        }),
        first_diff: None,
        determinism: Some(DetClass::D3Tolerance),
        synthetic: true,
        reduced: None,
    }
}

fn dev_oracle_entry(id: &str) -> ReceiptEntry {
    let comp = Comparison::new(
        ParityStatus::DevelopmentOracle,
        "development-oracle",
        "v3.2.1",
        "pilot-sill",
    )
    .expect("dev oracle comparison");
    ReceiptEntry {
        id: id.to_owned(),
        site: Site::Host,
        outcome: "pass".to_owned(),
        measured: Some(ReceiptMeasured {
            class: None,
            parity: Some(comp),
            name: "pilot_margin".to_owned(),
            value: "0.02".to_owned(),
            unit: "m".to_owned(),
            threshold: "<= 0.05 m".to_owned(),
        }),
        first_diff: None,
        determinism: Some(DetClass::D3Tolerance),
        synthetic: false,
        reduced: None,
    }
}

fn real_entry(id: &str) -> ReceiptEntry {
    ReceiptEntry {
        id: id.to_owned(),
        site: Site::Referee,
        outcome: "pass".to_owned(),
        measured: Some(ReceiptMeasured {
            class: None,
            parity: None,
            name: "bench_residual".to_owned(),
            value: "0.004".to_owned(),
            unit: "m".to_owned(),
            threshold: "<= 0.010 m".to_owned(),
        }),
        first_diff: None,
        determinism: Some(DetClass::D0Exact),
        synthetic: false,
        reduced: None,
    }
}

fn default_opts(repo: &ScratchRepo, gate_id: &str, hash: String) -> RecordOptions {
    let mut opts = RecordOptions::new(&repo.root, gate_id, vec![hash]);
    opts.session = Some("session:recorder".to_owned());
    opts.date = Some("2026-11-25".to_owned());
    opts.bead_id = Some("BD-N38B07".to_owned());
    // `skip_global_checks` stays `false` so global CHECKS (including `origin_labels_admissible`) run.
    opts
}

#[test]
fn synthetic_leaf_from_fixture() {
    let root = registry::root().expect("workspace root");
    let loaded = load_fixture(&root.join("fixtures/gauntlet/v0_empty_controls.toml"))
        .expect("synthetic fixture loads");
    assert_eq!(loaded.header.kind, FixtureKind::Synthetic);
    assert!(loaded.is_synthetic());
    assert!(
        loaded
            .product
            .conditions()
            .contains(ConditionFlag::OriginSynthetic)
    );
    assert_eq!(loaded.product.origin_labels(), vec!["synthetic"]);

    // Verify pass_outcome preserves `synthetic: true`.
    let out = loaded.pass_outcome(
        Measured::exact("rows", "1", "count", "== 1"),
        Some(DetClass::D0Exact),
    );
    let Outcome::Pass { synthetic, .. } = out else {
        panic!("expected Outcome::Pass");
    };
    assert!(synthetic);

    // A synthetic fixture derived from a private scene inherits both privacy and origin flags.
    let priv_fixture = load_fixture_from_bytes(
        Path::new("fixtures/private_scene_case.toml"),
        b"# synthetic\n# private: true\nvalue = \"1\"\n".to_vec(),
        ClaimKind::KnownAnswer,
    )
    .expect("private synthetic fixture loads");
    assert!(priv_fixture.is_synthetic());
    assert!(priv_fixture.is_private());

    // Oracle and recorded fixtures load without OriginSynthetic.
    let oracle = load_fixture(&root.join("crates/frob-conformance/fixtures/pendulum_period.toml"))
        .expect("oracle fixture loads");
    assert!(matches!(oracle.header.kind, FixtureKind::Oracle { .. }));
    assert!(!oracle.is_synthetic());

    let recorded =
        load_fixture(&root.join("crates/frob-conformance/fixtures/thesis/published_ledger.json"))
            .expect("recorded fixture loads");
    assert_eq!(recorded.header.kind, FixtureKind::Recorded);
    assert!(!recorded.has_origin_or_private_mismatch());

    // Stand-in and development-oracle helpers set the expected flags.
    let si = stand_in_leaf("daemon-sim", ClaimKind::KnownAnswer, b"standin");
    assert!(si.is_synthetic());
    let dev = development_oracle_leaf("incumbent", "v1.0.0", ClaimKind::DesignComparison, b"dev");
    assert!(dev.is_development_oracle());
    assert_eq!(dev.origin_labels(), vec!["development-oracle"]);
}

trait LoadedFixtureExt {
    fn has_origin_or_private_mismatch(&self) -> bool;
}
impl LoadedFixtureExt for frob_conformance::origin::LoadedFixture {
    fn has_origin_or_private_mismatch(&self) -> bool {
        self.product.has_origin_label()
    }
}

#[test]
fn headerless_fixture_does_not_load() {
    let err = load_fixture_from_bytes(
        Path::new("fixtures/headerless.toml"),
        b"schema = \"frob.test/1\"\nvalue = \"42\"\n".to_vec(),
        ClaimKind::KnownAnswer,
    )
    .expect_err("headerless fixture must fail to load");
    assert!(
        matches!(err, FixtureError::MissingHeader { .. }),
        "got: {err}"
    );

    let json_err = load_fixture_from_bytes(
        Path::new("fixtures/headerless.json"),
        br#"{"value": 42}"#.to_vec(),
        ClaimKind::KnownAnswer,
    )
    .expect_err("headerless JSON fixture must fail to load");
    assert!(
        matches!(json_err, FixtureError::MissingHeader { .. }),
        "got: {json_err}"
    );

    // An oracle fixture missing pin/date/capture must also fail to load.
    let bad_oracle = load_fixture_from_bytes(
        Path::new("fixtures/incomplete_oracle.toml"),
        b"# oracle\nkind = \"oracle\"\noracle = \"analytic\"\n".to_vec(),
        ClaimKind::Parity,
    )
    .expect_err("oracle fixture without pin/date/capture must fail to load");
    match bad_oracle {
        FixtureError::InvalidOracleHeader { missing, .. } => {
            assert!(missing.contains(&"pin"));
            assert!(missing.contains(&"date"));
            assert!(missing.contains(&"capture"));
        }
        other => panic!("expected InvalidOracleHeader, got: {other}"),
    }
}

#[test]
fn json_kind_key_names_the_fixture_kind() {
    let root = registry::root().expect("workspace root");
    let synthetic = load_fixture(&root.join("fixtures/reflex/synthetic_trot.json"))
        .expect("JSON kind marks a synthetic input");
    assert_eq!(synthetic.header.kind, FixtureKind::Synthetic);
    assert!(synthetic.is_synthetic());

    let oracle = load_fixture(&root.join("tests/fixtures/oracle/characters/D4.json"))
        .expect("analytic fixture with a nested script path");
    assert!(!oracle.is_synthetic());
    let FixtureKind::Oracle { pin, date, capture } = oracle.header.kind else {
        panic!("D4 must be a pinned oracle");
    };
    assert!(!pin.is_empty() && !date.is_empty());
    assert_eq!(capture, "tools/oracle/characters.py");

    let recorded = load_fixture_from_bytes(
        Path::new("fixtures/private_recording.json"),
        br#"{"kind":"recorded","private_scene":true}"#.to_vec(),
        ClaimKind::KnownAnswer,
    )
    .expect("recorded kind retains the privacy mark");
    assert_eq!(recorded.header.kind, FixtureKind::Recorded);
    assert!(recorded.is_private());
    assert!(!recorded.is_synthetic());
}

#[test]
fn json_kind_alias_preserves_header_checks() {
    let load = |input: &[u8]| {
        load_fixture_from_bytes(
            Path::new("fixtures/alias.json"),
            input.to_vec(),
            ClaimKind::Parity,
        )
    };
    for body in [
        r#"{"kind":"envelope"}"#,
        r#"{"kind":null}"#,
        r#"{"payload":{"kind":"recorded"}}"#,
    ] {
        assert!(matches!(
            load(body.as_bytes()),
            Err(FixtureError::MissingHeader { .. })
        ));
    }
    for body in [
        r#"{"fixture_kind":"unknown","kind":"recorded"}"#,
        r#"{"fixture_kind":null,"kind":"recorded"}"#,
    ] {
        assert!(matches!(
            load(body.as_bytes()),
            Err(FixtureError::InvalidHeader { .. })
        ));
    }
    assert!(matches!(
        load(br#"{"kind":"oracle","oracle":"analytic"}"#),
        Err(FixtureError::InvalidOracleHeader { missing, .. })
            if missing == ["pin", "date", "capture"]
    ));
    assert!(
        load(br#"{"synthetic":true,"kind":"recorded"}"#)
            .expect("the synthetic marker still applies")
            .is_synthetic()
    );
}

#[test]
fn unlabeled_record_refused() {
    // Case A: Stripped-origin Gauntlet receipt on a scratch Git repository (steps 1..=6 pass;
    // Step 7 `origin_labels_admissible` refuses with `reason=origin-label-mismatch`).
    let repo = ScratchRepo::new("unlabeled_receipt", &["session:impl"]);
    let gates_path = repo.write_gates(&gate_toml("GATE-TEST-01", "known-answer", "G1:host"));
    let orig_gates = fs::read(&gates_path).expect("read original gates.toml");
    repo.write_controls(std_controls());

    let rec = make_receipt(
        &repo.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        synthetic_entry("ka:KA-610@host"),
    );
    let (_, stripped_hash) = repo.write_stripped_origin_receipt(&rec);
    let opts = default_opts(&repo, "GATE-TEST-01", stripped_hash);
    let err = record_gate(&opts).expect_err("stripped-origin receipt must be refused");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::OriginLabelMismatch),
        "unexpected refusal: {err:?}"
    );
    assert!(
        err.first_line().starts_with("reason=origin-label-mismatch"),
        "first_line: {}",
        err.first_line()
    );
    assert_eq!(
        fs::read(&gates_path).expect("read gates.toml"),
        orig_gates,
        "gates.toml must remain byte-identical on refusal"
    );
    assert!(!repo.root.join(CONTROL_HISTORY_PATH).exists());
    assert!(
        !repo
            .root
            .join("docs/delivery/logs/BD-N38B07.ndjson")
            .exists()
    );

    // Case B: Evidence envelope JSON whose inputs include a synthetic fixture while its presented
    // `evidence.origin` omits `"synthetic"` -> refused with `reason=origin-label-mismatch`.
    let repo_ev = ScratchRepo::new("unlabeled_envelope", &["session:impl"]);
    let gates_ev = repo_ev.write_gates(&gate_toml("GATE-TEST-01", "known-answer", "G1:referee"));
    let orig_ev_gates = fs::read(&gates_ev).expect("read original gates.toml");
    repo_ev.write_controls(std_controls());
    fs::write(
        repo_ev.root.join("fixtures/planted_synth.toml"),
        "# synthetic\nvalue = \"1\"\n",
    )
    .expect("write synth fixture");
    fs::write(
        repo_ev.root.join("evidence/stripped_envelope.json"),
        r#"{"inputs":[{"fixture":"fixtures/planted_synth.toml"},{"kind":"real"}],"evidence":{"class":"Estimated","origin":[]}}"#,
    )
    .expect("write stripped envelope");

    let clean_rec = make_receipt(
        &repo_ev.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        real_entry("ka:KA-501@referee"),
    );
    let (_, clean_hash) = repo_ev.write_receipt(&clean_rec);
    let mut opts_ev = default_opts(&repo_ev, "GATE-TEST-01", clean_hash);
    opts_ev.evidence = vec!["evidence/stripped_envelope.json".to_owned()];
    let err_ev = record_gate(&opts_ev).expect_err("envelope stripping fixture origin must refuse");
    assert_eq!(
        err_ev.harness_reason,
        Some(HarnessReason::OriginLabelMismatch)
    );
    assert_eq!(fs::read(&gates_ev).unwrap(), orig_ev_gates);
}

#[test]
fn dev_oracle_supports_no_gate() {
    // A properly labeled development-oracle result supports NO gate — even a known-answer gate.
    let repo = ScratchRepo::new("dev_oracle_ka", &["session:impl"]);
    let gates_path = repo.write_gates(&gate_toml("GATE-TEST-01", "known-answer", "G1:host"));
    let orig_gates = fs::read(&gates_path).expect("read original gates.toml");
    repo.write_controls(std_controls());

    let rec = make_receipt(
        &repo.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        dev_oracle_entry("pilot:sill@host"),
    );
    assert_eq!(rec.origin_labels(), vec!["development-oracle"]);
    let (_, hash) = repo.write_receipt(&rec);

    let opts = default_opts(&repo, "GATE-TEST-01", hash);
    let err = record_gate(&opts).expect_err("development-oracle result must support no gate");
    assert_eq!(
        err.harness_reason,
        Some(HarnessReason::OriginNotAdmissible),
        "unexpected refusal: {err:?}"
    );
    assert!(
        err.first_line().starts_with("reason=origin-not-admissible"),
        "first_line: {}",
        err.first_line()
    );
    assert_eq!(
        fs::read(&gates_path).expect("read gates.toml"),
        orig_gates,
        "gates.toml must remain byte-identical on refusal"
    );
}

#[test]
fn synthetic_refused_for_reality_gate() {
    // 1. Properly labeled synthetic receipt is REFUSED for a `reality` gate.
    let repo_real = ScratchRepo::new("synthetic_reality", &["session:impl"]);
    let gates_real = repo_real.write_gates(&gate_toml("GATE-TEST-01", "reality", "G1:host"));
    let orig_real = fs::read(&gates_real).expect("read original gates.toml");
    repo_real.write_controls(std_controls());

    let syn_rec = make_receipt(
        &repo_real.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        synthetic_entry("ka:KA-610@host"),
    );
    assert_eq!(syn_rec.origin_labels(), vec!["synthetic"]);
    let (_, syn_hash) = repo_real.write_receipt(&syn_rec);
    let err = record_gate(&default_opts(&repo_real, "GATE-TEST-01", syn_hash))
        .expect_err("synthetic evidence must be refused for a reality gate");
    assert_eq!(err.harness_reason, Some(HarnessReason::OriginNotAdmissible));
    assert!(err.first_line().starts_with("reason=origin-not-admissible"));
    assert_eq!(fs::read(&gates_real).unwrap(), orig_real);

    // 2. Properly labeled synthetic receipt IS ADMITTED for a `known-answer` gate, with
    //    `synthetic` printed in the recorded measurement and gates.toml!
    let repo_ka = ScratchRepo::new("synthetic_ka_ok", &["session:impl"]);
    let gates_ka = repo_ka.write_gates(&gate_toml("GATE-TEST-01", "known-answer", "G1:host"));
    repo_ka.write_controls(std_controls());

    let ka_rec = make_receipt(
        &repo_ka.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        synthetic_entry("ka:KA-610@host"),
    );
    let (_, ka_hash) = repo_ka.write_receipt(&ka_rec);
    let out = record_gate(&default_opts(&repo_ka, "GATE-TEST-01", ka_hash))
        .expect("synthetic known-answer gate should record pass");
    assert_eq!(out.part.status, Status::Pass);
    assert!(
        out.part.measured.contains("synthetic"),
        "recorded measured line must print `synthetic`, got: {}",
        out.part.measured
    );
    let updated_toml = fs::read_to_string(&gates_ka).expect("read updated gates.toml");
    assert!(
        updated_toml.contains("synthetic"),
        "updated gates.toml must print `synthetic`"
    );
}

#[test]
fn hook_registered() {
    // Verify `register::record::CHECKS` contains `origin_labels_admissible`.
    {
        let guard = CHECKS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        assert!(
            guard.iter().any(|(name, _)| *name == ORIGIN_HOOK_NAME),
            "register::record::CHECKS must contain `{ORIGIN_HOOK_NAME}`"
        );
    }

    // With `origin_labels_admissible` removed from a scratch copy of the hook list, the exact
    // stripped-label case records `pass` — proving the refusal is the hook's and nothing earlier.
    let repo = ScratchRepo::new("hook_removed_scratch", &["session:impl"]);
    repo.write_gates(&gate_toml("GATE-TEST-01", "known-answer", "G1:host"));
    repo.write_controls(std_controls());

    let rec = make_receipt(
        &repo.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        synthetic_entry("ka:KA-610@host"),
    );
    let (_, stripped_hash) = repo.write_stripped_origin_receipt(&rec);

    let mut scratch_hooks = snapshot_checks();
    let before_len = scratch_hooks.len();
    scratch_hooks.retain(|(name, _)| *name != ORIGIN_HOOK_NAME);
    assert_eq!(
        scratch_hooks.len() + 1,
        before_len,
        "scratch hook list should remove exactly `{ORIGIN_HOOK_NAME}`"
    );

    let mut opts = default_opts(&repo, "GATE-TEST-01", stripped_hash);
    opts.skip_global_checks = true;
    opts.extra_hooks = scratch_hooks;
    let recorded = record_gate(&opts)
        .expect("without origin_labels_admissible, stripped-label case must record pass");
    assert_eq!(recorded.part.status, Status::Pass);
}

#[test]
fn report_prints_origin() {
    let rec = make_receipt(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        synthetic_entry("ka:KA-610@host"),
    );
    let summary = format_text_summary(&rec);
    assert!(
        summary.contains("synthetic"),
        "rendered tier report must contain `synthetic`, got:\n{summary}"
    );

    let dev_rec = make_receipt(
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        Tier::G2Parity,
        "GATE-TEST-01",
        dev_oracle_entry("pilot:sill@host"),
    );
    let dev_summary = format_text_summary(&dev_rec);
    assert!(
        dev_summary.contains("development-oracle"),
        "rendered dev-oracle report must contain `development-oracle`, got:\n{dev_summary}"
    );

    let prod = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        frob_core::evidence::InputRef::new(hash_blob(b"fix"), "/fixture/synth"),
        frob_core::evidence::Scope::default(),
        frob_core::evidence::TierMeet::Static,
        DetClass::D0Exact,
        frob_core::evidence::FlagSet::new(),
    );
    assert!(prod.format_report_summary("row pass").contains("synthetic"));
}

#[test]
fn rerun_on_real_tier_drops_label() {
    // Live-dependency proof: replacing the synthetic receipt with a real-tier receipt drops the
    // origin flag and allows a `reality` gate to record cleanly.
    let repo = ScratchRepo::new("rerun_real_tier", &["session:impl"]);
    repo.write_gates(&gate_toml("GATE-TEST-01", "reality", "G1:referee"));
    repo.write_controls(std_controls());

    // First attempt with synthetic receipt is refused.
    let mut syn_entry = synthetic_entry("ka:KA-610@referee");
    syn_entry.site = Site::Referee;
    let syn_rec = make_receipt(&repo.head, Tier::G1KnownAnswers, "GATE-TEST-01", syn_entry);
    let (_, syn_hash) = repo.write_receipt(&syn_rec);
    assert_eq!(
        record_gate(&default_opts(&repo, "GATE-TEST-01", syn_hash))
            .unwrap_err()
            .harness_reason,
        Some(HarnessReason::OriginNotAdmissible)
    );

    // Re-running on the real referee tier produces a fresh receipt with no synthetic input.
    let real_rec = make_receipt(
        &repo.head,
        Tier::G1KnownAnswers,
        "GATE-TEST-01",
        real_entry("ka:KA-610@referee"),
    );
    assert!(real_rec.origin_labels().is_empty());
    let (_, real_hash) = repo.write_receipt(&real_rec);
    let out = record_gate(&default_opts(&repo, "GATE-TEST-01", real_hash))
        .expect("real-tier rerun must record pass on reality gate");
    assert_eq!(out.part.status, Status::Pass);
    assert!(!out.part.measured.contains("synthetic"));
}

#[test]
fn workspace_fixture_headers_lint() {
    let root = workspace_root();

    // 1. Every file under the workspace's strict `fixtures/` and `corpora/` trees has a valid kind header.
    let header_violations = lint_fixture_headers(&root);
    assert!(
        header_violations.is_empty(),
        "fixture header lint failed on `{}`:\n{}",
        root.display(),
        header_violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // Negative control: planting a headerless fixture in a scratch copy MUST fail the lint.
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let scratch = env::temp_dir().join(format!("frob-n38b07-lint-{}-{seq}", std::process::id()));
    fs::create_dir_all(scratch.join("fixtures/gauntlet")).expect("mkdir scratch fixtures");
    fs::write(
        scratch.join("fixtures/gauntlet/planted_headerless.toml"),
        "schema = \"frob.test/1\"\nvalue = \"1\"\n",
    )
    .expect("write planted headerless fixture");
    let planted_violations = lint_fixture_headers(&scratch);
    assert!(
        planted_violations
            .iter()
            .any(|v| v.path.ends_with("planted_headerless.toml")),
        "headerless fixture plant must be caught by lint_fixture_headers"
    );

    // 2. Every test/runner loading a synthetic fixture sets `synthetic: true` (never `synthetic: false`).
    let synth_line_violations = lint_synthetic_evidence_lines(&root);
    assert!(
        synth_line_violations.is_empty(),
        "synthetic evidence-line lint failed:\n{}",
        synth_line_violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );

    // Negative control: a planted function loading a synthetic fixture and emitting `synthetic: false`
    // MUST be caught.
    let planted_src = concat!(
        "fn bad_synthetic_test() {\n",
        "    let _f = load_fixture(Path::new(\"fixtures/gauntlet/v0_empty_controls.toml\"));\n",
        "    let _o = Outcome::Pass { measured: None, determinism: None, synthetic: false };\n", // origin-lint: negative-control
        "}\n"
    );
    let planted_src_violations = lint_synthetic_evidence_source(planted_src, "planted.rs");
    assert_eq!(
        planted_src_violations.len(),
        1,
        "planted synthetic:false evidence line must be caught"
    );

    // 3. No report/envelope template omits the origin field.
    let template_violations = lint_report_templates(&root);
    assert!(
        template_violations.is_empty(),
        "report template origin lint failed:\n{}",
        template_violations
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(
        lint_report_template_text(
            "{\"class\":\"Estimated\",\"tier\":\"static\"}",
            "stripped.json"
        )
        .is_err(),
        "report template without origin field must fail lint"
    );
}
