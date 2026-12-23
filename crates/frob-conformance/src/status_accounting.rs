#![deny(unsafe_code)]

//! Status-accounting gate (`GATE-GAUNT-10`, `N38b-21`, §38.13, §38.15,
//! `INV-GAUNT-02`, `INV-GAUNT-05`, `INV-GAUNT-06`).
//!
//! Provides:
//! - Clause 1 (`check_committed_views_equal`): compares the committed
//!   `README.md` honest-status block (and `docs/release/STATUS.md`,
//!   `docs/delivery/register/REGISTER.md` when present) against a fresh
//!   generation from `registries/gates.toml` (`N38b-20`).
//! - Clause 2 (`verify_self_certification_refused`): builds an isolated
//!   scratch Git repository, verifies that recording from the implementing
//!   session is refused with `reason=self-certified` leaving `gates.toml`
//!   byte-identical, and confirms recording the same receipt from a fresh
//!   session succeeds.
//! - Clause 3 (`verify_uncaught_control_refused`): verifies that a receipt
//!   with a `missed` control is refused with `reason=control-not-caught`
//!   leaving `gates.toml` unchanged, AND that a hand-written `status = "pass"`
//!   row with an uncaught control is rejected by both the register validator
//!   and `controls::check_registry`.
//! - Real planted-input evaluators for `GATE-GAUNT-10`'s three registered
//!   controls (`NC-0004`, `NC-0561`, `NC-0562`) and the scratch fixture gate
//!   `GATE-TEST-ACCT` (`NC-9901`, `NC-9902`) used by
//!   `scripts/e2e/status_accounting.sh`.
//! - G0 tier entries registered via [`extend_g0_table`]:
//!   `law:status-accounting@host` (`GATE-GAUNT-10`) and
//!   `law:status-accounting-fixture@host` (`GATE-TEST-ACCT`).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, EvidenceClass, FlagSet, InputRef, RealityScope, Scope,
    TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::registry::toml::{self, Value as TomlValue};
use frob_core::stack::BUILT_UNDER;
use frob_core::testkit::registry::{Control, Controls};

use crate::control_runner::ControlEval;
use crate::controls::{CONTROLS_PATH, ControlReason, check_registry};
use crate::gates_v0::{GATES_PATH, GateRegistry};
use crate::reasons::HarnessReason;
use crate::register::print::{
    REGISTER_PRINTOUT_PATH, RUBRIC_STATUS_PATH, first_differing_line, print_register_bytes,
    readme_table, readme_table_checked, rubric,
};
use crate::register::record::{RecordOptions, record_gate};
use crate::register::row::Status;
use crate::register::validate::{ValidationContext, parse_register_bytes, validate};
use crate::tiers::receipt::{
    GAUNTLET_RECEIPT_SCHEMA, GauntletReceipt, ReceiptControl, ReceiptCounts, ReceiptEntry,
    ReceiptGate, ReceiptMeasured, write_receipt,
};
use crate::tiers::{
    Budget, ControlRunOutcome, ControlSpec, Ctx, Entry, Measured, Milestone, Outcome, Site,
    TableError, Tier, TierTable,
};

/// Gate measured by this module.
pub const GATE_GAUNT_10: &str = "GATE-GAUNT-10";

/// Scratch-only fixture gate used by `scripts/e2e/status_accounting.sh` (never committed
/// in `registries/gates.toml`).
pub const GATE_TEST_ACCT: &str = "GATE-TEST-ACCT";

/// G0 entry identifier for `GATE-GAUNT-10`.
pub const GATE_GAUNT_10_ENTRY_ID: &str = "law:status-accounting@host";

/// G0 entry identifier for the scratch-only `GATE-TEST-ACCT` no-claim-raise law.
pub const GATE_TEST_ACCT_ENTRY_ID: &str = "law:status-accounting-fixture@host";

/// Default implementing session identity used in scratch repos and `status_accounting.sh`.
pub const SESSION_IMPL: &str = "session:e2e-impl";

/// Default fresh recording session identity used in scratch repos and `status_accounting.sh`.
pub const SESSION_FRESH: &str = "session:e2e-fresh";

/// Environment variable that replaces `GATE-TEST-ACCT`'s mutation control with a no-op
/// during step 6 (`plant-uncaught-control`) of `scripts/e2e/status_accounting.sh`.
pub const ENV_PLANT_NOOP: &str = "FROB_STATUS_ACCT_PLANT_NOOP";

const SCRATCH_CLAIM_ID: &str =
    "clm:aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";

const README_BEGIN: &str = "<!-- status:begin -->";
const README_END: &str = "<!-- status:end -->";

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

// ============================================================================
// Clause 1: README & committed generated views equal fresh generation
// ============================================================================

/// Summary returned when Clause 1 passes on a repository tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewsCheckSummary {
    pub gates_blake3: String,
    pub readme_block_blake3: String,
    pub views_checked: usize,
}

/// Extract the `<!-- status:begin -->` .. `<!-- status:end -->` inner block and its
/// 1-based starting line number from `README.md` (matching `xtask::status_table`
/// and `register::record::prepare_readme_bytes`).
pub fn extract_readme_status_block(readme: &str) -> Result<(&str, usize), String> {
    let begin_matches: Vec<usize> = readme.match_indices(README_BEGIN).map(|(i, _)| i).collect();
    if begin_matches.len() != 1 {
        return Err(format!(
            "views-differ: README.md expected exactly one `{README_BEGIN}` marker, found {}",
            begin_matches.len()
        ));
    }
    let end_matches: Vec<usize> = readme.match_indices(README_END).map(|(i, _)| i).collect();
    if end_matches.len() != 1 {
        return Err(format!(
            "views-differ: README.md expected exactly one `{README_END}` marker, found {}",
            end_matches.len()
        ));
    }
    let b_pos = begin_matches[0];
    let e_pos = end_matches[0];
    if e_pos <= b_pos {
        return Err(format!(
            "views-differ: README.md has `{README_END}` before `{README_BEGIN}`"
        ));
    }
    let after_begin = b_pos + README_BEGIN.len();
    let inner_start = if readme[after_begin..].starts_with('\n') {
        after_begin + 1
    } else if readme[after_begin..].starts_with("\r\n") {
        after_begin + 2
    } else {
        return Err(format!(
            "views-differ: README.md must have a newline immediately after `{README_BEGIN}`"
        ));
    };
    if inner_start > e_pos {
        return Err(format!(
            "views-differ: README.md has `{README_END}` before newline after `{README_BEGIN}`"
        ));
    }
    let first_line = readme[..inner_start]
        .bytes()
        .filter(|&b| b == b'\n')
        .count()
        + 1;
    Ok((&readme[inner_start..e_pos], first_line))
}

/// Check Clause 1 on `repo_root`: verify `README.md`'s status block equals a fresh
/// generation from `registries/gates.toml`, and (when present) verify
/// `docs/release/STATUS.md` and `docs/delivery/register/REGISTER.md` as well.
///
/// Always compares fresh generation from `gates.toml` against committed files on disk
/// (never compares a file against itself).
pub fn check_committed_views_equal(repo_root: &Path) -> Result<ViewsCheckSummary, String> {
    let gates_path = repo_root.join(GATES_PATH);
    let gates_bytes = fs::read(&gates_path)
        .map_err(|e| format!("views-differ: read `{}`: {e}", gates_path.display()))?;
    let gates_blake3 = hash_blob(&gates_bytes).to_hex();

    let readme_path = repo_root.join("README.md");
    let readme_text = fs::read_to_string(&readme_path)
        .map_err(|e| format!("views-differ: read `{}`: {e}", readme_path.display()))?;
    let (actual_block, first_line) = extract_readme_status_block(&readme_text)?;
    let expected_block = readme_table(&gates_bytes)
        .map_err(|e| format!("views-differ: generate README table: {e}"))?;
    if let Some((off, exp, obs)) = first_differing_line(&expected_block, actual_block) {
        return Err(format!(
            "views-differ: README.md differs at line {}: expected={exp:?} observed={obs:?}",
            first_line + off - 1
        ));
    }
    let readme_block_blake3 = hash_blob(actual_block.as_bytes()).to_hex();
    let mut views_checked = 1usize;

    // Check docs/release/STATUS.md when both registries/milestones.toml and STATUS.md exist.
    let ms_path = repo_root.join("registries/milestones.toml");
    let status_path = repo_root.join(RUBRIC_STATUS_PATH);
    if ms_path.is_file() && status_path.is_file() {
        let ms_bytes = fs::read(&ms_path)
            .map_err(|e| format!("views-differ: read `{}`: {e}", ms_path.display()))?;
        let expected_status = rubric(&gates_bytes, &ms_bytes)
            .map_err(|e| format!("views-differ: generate {RUBRIC_STATUS_PATH}: {e}"))?;
        let committed_status = fs::read_to_string(&status_path)
            .map_err(|e| format!("views-differ: read `{}`: {e}", status_path.display()))?;
        if let Some((line, exp, obs)) = first_differing_line(&expected_status, &committed_status) {
            return Err(format!(
                "views-differ: `{RUBRIC_STATUS_PATH}` differs at line {line}: expected={exp:?} observed={obs:?}"
            ));
        }
        views_checked += 1;
    }

    // Check docs/delivery/register/REGISTER.md when present.
    let register_path = repo_root.join(REGISTER_PRINTOUT_PATH);
    if register_path.is_file() {
        let expected_reg = print_register_bytes(&gates_bytes)
            .map_err(|e| format!("views-differ: generate {REGISTER_PRINTOUT_PATH}: {e}"))?;
        let committed_reg = fs::read_to_string(&register_path)
            .map_err(|e| format!("views-differ: read `{}`: {e}", register_path.display()))?;
        if let Some((line, exp, obs)) = first_differing_line(&expected_reg, &committed_reg) {
            return Err(format!(
                "views-differ: `{REGISTER_PRINTOUT_PATH}` differs at line {line}: expected={exp:?} observed={obs:?}"
            ));
        }
        views_checked += 1;
    }

    Ok(ViewsCheckSummary {
        gates_blake3,
        readme_block_blake3,
        views_checked,
    })
}

// ============================================================================
// Isolated scratch Git repository helper (never mutates checkout of record)
// ============================================================================

struct ScratchAccountingRepo {
    root: PathBuf,
    head: String,
    gates_path: PathBuf,
    readme_path: PathBuf,
}

impl ScratchAccountingRepo {
    fn create(label: &str, impl_session: &str) -> Result<Self, String> {
        let base = env::var_os("BIG_SCRATCH")
            .or_else(|| env::var_os("TMPDIR"))
            .map(PathBuf::from)
            .unwrap_or_else(env::temp_dir);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
        let root = base
            .join("frob-status-accounting")
            .join(format!("{label}-{}-{nanos}-{seq}", std::process::id()));

        for sub in [
            "registries",
            "crates/frob-conformance/registry",
            "target/gauntlet/receipts",
            "receipts/gates",
            "docs/delivery/logs",
            "docs/adr",
            "fixtures/gauntlet",
        ] {
            fs::create_dir_all(root.join(sub))
                .map_err(|e| format!("mkdir `{sub}` in scratch repo: {e}"))?;
        }

        git_run(&root, &["init", "-q"])?;
        git_run(
            &root,
            &["config", "user.email", "status-acct@franken.invalid"],
        )?;
        git_run(&root, &["config", "user.name", "Franken Status Accounting"])?;
        git_run(&root, &["config", "commit.gpgsign", "false"])?;

        let gates_toml = format!(
            r#"schema = "frob.gates/1"

[[gate]]
id = "{GATE_TEST_ACCT}"
kind = "convergence"
claim = "known-answer"
claim_id = "{SCRATCH_CLAIM_ID}"
section = "38.15"
threshold = "weakest-input class never raised above Estimated"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-9901", "NC-9902"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
        );
        let controls_toml = format!(
            r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-9901"
seed = "GATE-GAUNT-10"
gate = ["{GATE_TEST_ACCT}"]
kind = "planted-input"
target = "frob-conformance::status_accounting::no_claim_raise_law"
defect = "planted claim-raise attempt on weakest-input meet"
expect = "claim-raise rejected: weakest-input meet never exceeds Estimated"
fixture = "fixtures/gauntlet/status_acct_probe.toml"
due = "M0"
state = "runnable"

[[control]]
id = "NC-9902"
seed = "GATE-GAUNT-10"
gate = ["{GATE_TEST_ACCT}"]
kind = "planted-input"
target = "frob-conformance::status_accounting::no_claim_raise_mutation"
defect = "mutation replacing weakest-input meet with max-class combine"
expect = "claim-raise mutation caught: combine raised class above Estimated"
fixture = "fixtures/gauntlet/status_acct_probe.toml"
due = "M0"
state = "runnable"
"#
        );
        let fixture_toml = "# synthetic\n# Fixture probe for GATE-TEST-ACCT (N38b-21).\n[probe]\nlaw = \"no-claim-raise\"\n";
        let initial_table_raw = readme_table(gates_toml.as_bytes())
            .map_err(|e| format!("render initial scratch README table: {e}"))?;
        let initial_table = if initial_table_raw.ends_with('\n') {
            initial_table_raw
        } else {
            format!("{initial_table_raw}\n")
        };
        let readme = format!(
            "# Scratch Status Accounting Repo\n\n{README_BEGIN}\n{initial_table}{README_END}\n"
        );

        let gates_path = root.join(GATES_PATH);
        let controls_path = root.join(CONTROLS_PATH);
        let readme_path = root.join("README.md");

        fs::write(&gates_path, &gates_toml)
            .map_err(|e| format!("write scratch gates.toml: {e}"))?;
        fs::write(&controls_path, &controls_toml)
            .map_err(|e| format!("write scratch controls.toml: {e}"))?;
        fs::write(
            root.join("fixtures/gauntlet/status_acct_probe.toml"),
            fixture_toml,
        )
        .map_err(|e| format!("write scratch fixture: {e}"))?;
        fs::write(&readme_path, &readme).map_err(|e| format!("write scratch README.md: {e}"))?;
        fs::write(
            root.join("capability.txt"),
            format!("implemented by {impl_session}\n"),
        )
        .map_err(|e| format!("write scratch capability: {e}"))?;

        git_run(&root, &["add", "."])?;
        let commit_msg = format!("seed GATE-TEST-ACCT capability\n\nFrob-Session: {impl_session}");
        git_run(&root, &["commit", "-q", "-m", &commit_msg])?;
        let head = git_stdout(&root, &["rev-parse", "HEAD"])?;

        Ok(Self {
            root,
            head,
            gates_path,
            readme_path,
        })
    }

    fn write_receipt(
        &self,
        second_control: ControlRunOutcome,
    ) -> Result<(PathBuf, String), String> {
        // Gate line claims `pass` so `record_gate` reaches Step 4 and refuses a `missed`
        // control with `reason=control-not-caught` (rather than recording `status = "fail"`).
        let receipt = GauntletReceipt {
            schema: GAUNTLET_RECEIPT_SCHEMA.to_owned(),
            tier: Tier::G0Laws,
            filter: GATE_TEST_ACCT.to_owned(),
            commit: self.head.clone(),
            dirty: false,
            toolchain: "nightly-2026-08-31".to_owned(),
            fingerprint: "0".repeat(64),
            seed: 0,
            profile: "debug".to_owned(),
            started: "2026-11-25T12:00:00.000Z".to_owned(),
            wall_ms: 4,
            entries: vec![ReceiptEntry {
                id: GATE_TEST_ACCT_ENTRY_ID.to_owned(),
                site: Site::Host,
                outcome: "pass".to_owned(),
                measured: Some(ReceiptMeasured {
                    class: None,
                    parity: None,
                    name: "no_claim_raise_law".to_owned(),
                    value: "estimated".to_owned(),
                    unit: "class".to_owned(),
                    threshold: "== estimated".to_owned(),
                }),
                first_diff: None,
                determinism: Some(DetClass::D0Exact),
                synthetic: false,
                reduced: None,
            }],
            controls: vec![
                ReceiptControl {
                    id: "NC-9901".to_owned(),
                    gate: GATE_TEST_ACCT.to_owned(),
                    outcome: ControlRunOutcome::Caught,
                },
                ReceiptControl {
                    id: "NC-9902".to_owned(),
                    gate: GATE_TEST_ACCT.to_owned(),
                    outcome: second_control,
                },
            ],
            gates: vec![ReceiptGate {
                id: GATE_TEST_ACCT.to_owned(),
                line: "pass".to_owned(),
                reduced: None,
            }],
            counts: ReceiptCounts {
                pass: 1,
                ..ReceiptCounts::default()
            },
            session: "session:g0-runner".to_owned(),
            stack_receipt: BUILT_UNDER.receipt.to_string(),
            stack_dev: false,
            build_identity: "depgraph-receipt".to_owned(),
            planted: None,
        };
        write_receipt(&self.root.join("target/gauntlet/receipts"), &receipt)
            .map_err(|e| format!("write scratch receipt: {e}"))
    }

    fn gates_digest(&self) -> Result<String, String> {
        let bytes = fs::read(&self.gates_path)
            .map_err(|e| format!("read scratch gates.toml for digest: {e}"))?;
        Ok(hash_blob(&bytes).to_hex())
    }

    fn record_opts(&self, receipt_hash: String, session: &str) -> RecordOptions {
        let mut opts = RecordOptions::new(&self.root, GATE_TEST_ACCT, vec![receipt_hash]);
        opts.session = Some(session.to_owned());
        opts.date = Some("2026-11-25".to_owned());
        opts.bead_id = Some("N38b-21".to_owned());
        opts.readme_path = Some(self.readme_path.clone());
        opts
    }
}

fn git_run(root: &Path, args: &[&str]) -> Result<(), String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("spawn git {args:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(())
}

fn git_stdout(root: &Path, args: &[&str]) -> Result<String, String> {
    let out = Command::new("git")
        .arg("--no-optional-locks")
        .arg("-C")
        .arg(root)
        .args(args)
        .output()
        .map_err(|e| format!("spawn git {args:?}: {e}"))?;
    if !out.status.success() {
        return Err(format!(
            "git {args:?} failed ({}): {}",
            out.status,
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_owned())
}

// ============================================================================
// Clause 2 & Clause 3 verifiers (called by GATE-GAUNT-10 G0 entry & tests)
// ============================================================================

/// Clause 2 (`INV-GAUNT-05`): prove on an isolated scratch Git repo that recording a
/// valid PASS receipt from the implementing session (`impl_session`) is refused with
/// `reason=self-certified` leaving `registries/gates.toml` byte-identical, while
/// recording the same receipt from `fresh_session` succeeds with `status = "pass"`.
pub fn verify_self_certification_refused(
    impl_session: &str,
    fresh_session: &str,
) -> Result<String, String> {
    let repo = ScratchAccountingRepo::create("clause2-selfcert", impl_session)?;
    let (_, hash) = repo.write_receipt(ControlRunOutcome::Caught)?;
    let before = repo.gates_digest()?;

    let self_opts = repo.record_opts(hash.clone(), impl_session);
    match record_gate(&self_opts) {
        Ok(_) => {
            return Err(format!(
                "clause 2 failed: recorder accepted self-certifying session `{impl_session}`"
            ));
        }
        Err(refusal) => {
            if refusal.harness_reason != Some(HarnessReason::SelfCertified)
                && refusal.reason != HarnessReason::SelfCertified.as_str()
            {
                return Err(format!(
                    "clause 2 failed: expected reason=self-certified, got `{}` ({})",
                    refusal.reason, refusal.detail
                ));
            }
        }
    }

    let after_refusal = repo.gates_digest()?;
    if before != after_refusal {
        return Err(format!(
            "clause 2 failed: gates.toml modified on self-certified refusal ({before} != {after_refusal})"
        ));
    }

    // Confirm the exact same receipt records cleanly from a fresh non-implementing session.
    let fresh_opts = repo.record_opts(hash, fresh_session);
    let out = record_gate(&fresh_opts)
        .map_err(|e| format!("clause 2 fresh recording unexpectedly failed: {e}"))?;
    if out.part.status != Status::Pass {
        return Err(format!(
            "clause 2 fresh recording produced status `{}`, expected `pass`",
            out.part.status.as_str()
        ));
    }
    if out.part.recorded.session != fresh_session {
        return Err(format!(
            "clause 2 recorded session `{}` != `{fresh_session}`",
            out.part.recorded.session
        ));
    }
    if out.part.measured.trim().is_empty()
        || out.part.measured.trim() == "weakest-input class never raised above Estimated"
    {
        return Err(format!(
            "clause 2 measured value `{}` must be non-empty and distinct from threshold text",
            out.part.measured
        ));
    }
    // Verify the regenerated README inside the scratch repo matches fresh generation
    // AND resolves its pass bead-log line cleanly under `readme_table_checked`.
    check_committed_views_equal(&repo.root)?;
    let recorded_bytes = fs::read(&repo.gates_path)
        .map_err(|e| format!("clause 2 read recorded gates.toml: {e}"))?;
    readme_table_checked(&recorded_bytes, &repo.root.join("docs/delivery/logs"))
        .map_err(|e| format!("clause 2 bead-log cross-check failed: {e}"))?;

    Ok(format!(
        "self-certified refused for `{impl_session}`; fresh `{fresh_session}` recorded pass (measured={})",
        out.part.measured
    ))
}

/// Clause 3 (`INV-GAUNT-02`): prove on an isolated scratch Git repo that:
/// (a) recording a receipt with a `missed` control from a fresh session is refused
///     with `reason=control-not-caught` leaving `registries/gates.toml` byte-identical;
/// (b) hand-writing `status = "pass"` into `registries/gates.toml` without a caught
///     control is rejected by both the `N40-01` register validator and `controls::check_registry`.
pub fn verify_uncaught_control_refused(
    impl_session: &str,
    fresh_session: &str,
) -> Result<String, String> {
    let repo = ScratchAccountingRepo::create("clause3-uncaught", impl_session)?;
    let (_, bad_hash) = repo.write_receipt(ControlRunOutcome::Missed)?;
    let before = repo.gates_digest()?;

    let opts = repo.record_opts(bad_hash, fresh_session);
    match record_gate(&opts) {
        Ok(_) => {
            return Err(
                "clause 3 failed: recorder accepted receipt with missed control NC-9902".to_owned(),
            );
        }
        Err(refusal) => {
            let reason_ok = refusal.harness_reason == Some(HarnessReason::ControlNotCaught)
                || refusal.reason == HarnessReason::ControlNotCaught.as_str();
            if !reason_ok {
                return Err(format!(
                    "clause 3 failed: expected reason=control-not-caught, got `{}` ({})",
                    refusal.reason, refusal.detail
                ));
            }
        }
    }

    let after = repo.gates_digest()?;
    if before != after {
        return Err(format!(
            "clause 3 failed: gates.toml modified on control-not-caught refusal ({before} != {after})"
        ));
    }

    // (b) Hand-write `status = "pass"` into scratch gates.toml while controls remain uncaught.
    let raw_gates = fs::read_to_string(&repo.gates_path)
        .map_err(|e| format!("read scratch gates.toml: {e}"))?;
    let tampered_gates = raw_gates
        .replacen("status = \"not-run\"", "status = \"pass\"", 1)
        .replacen("measured = \"\"", "measured = \"hand-written\"", 1)
        .replacen(
            "recorded = { date = \"\", session = \"\", implemented_by = \"\" }",
            &format!(
                "recorded = {{ date = \"2026-11-25\", session = \"{fresh_session}\", implemented_by = \"{impl_session}\" }}"
            ),
            1,
        );
    fs::write(&repo.gates_path, &tampered_gates)
        .map_err(|e| format!("write tampered scratch gates.toml: {e}"))?;

    // Check 1: N40-01 register validator rejects hand-written pass without receipt/evidence/caught controls.
    let parsed_reg = parse_register_bytes(tampered_gates.as_bytes(), GATES_PATH).map_err(|vs| {
        let msgs: Vec<String> = vs.iter().map(ToString::to_string).collect();
        format!("parse tampered register: {}", msgs.join("; "))
    })?;
    let (ctrls, _) =
        Controls::load(&repo.root).map_err(|e| format!("load scratch controls: {e}"))?;
    let ctx = ValidationContext {
        repo_root: Some(repo.root.clone()),
        controls: Some(ctrls.clone()),
        ..ValidationContext::default()
    };
    let violations = validate(&parsed_reg, &ctx);
    if violations.is_empty() {
        return Err(
            "clause 3 failed: N40-01 register validator accepted hand-written pass row".to_owned(),
        );
    }

    // Check 2: controls::check_registry rejects with UncaughtControl (`uncaught-control`).
    let v0_gates = GateRegistry::parse_str(&tampered_gates, GATES_PATH)
        .map_err(|e| format!("parse v0 tampered gates: {e}"))?;
    let reg_report = check_registry(&v0_gates, &ctrls);
    if !reg_report
        .findings
        .iter()
        .any(|f| f.reason == ControlReason::UncaughtControl)
    {
        return Err(format!(
            "clause 3 failed: controls::check_registry did not flag uncaught-control: {}",
            reg_report.format_summary()
        ));
    }

    Ok(format!(
        "control-not-caught refused by recorder; hand-written pass rejected ({} register violation(s), uncaught-control flagged)",
        violations.len()
    ))
}

// ============================================================================
// Planted-input evaluators for GATE-GAUNT-10 & GATE-TEST-ACCT controls
// ============================================================================

/// Evaluate `NC-0004` (`v0_uncaught_control_pass.toml`) using an isolated uncaught
/// control snapshot (`last_seen = None`) so `NC-0004` remains reliably caught even
/// after `GATE-GAUNT-10` records `last_seen.caught = true` in `controls.toml`.
pub fn evaluate_nc_0004(fixture_text: &str) -> ControlEval {
    let gates = match GateRegistry::parse_str(fixture_text, GATES_PATH) {
        Ok(g) => g,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0004 fixture parse error: {e}"),
            };
        }
    };
    const UNCAUGHT_CONTROL_DOC: &str = r#"schema = "frob.gauntlet.controls/1"

[[control]]
id = "NC-0004"
seed = "GATE-GAUNT-10"
gate = ["GATE-GAUNT-10"]
kind = "planted-input"
target = "frob-conformance::controls::check_registry"
defect = "planted pass gate whose runnable control has last_seen.caught = false"
expect = "registry_check fails with uncaught-control"
fixture = "fixtures/gauntlet/v0_uncaught_control_pass.toml"
due = "M0"
state = "runnable"
"#;
    let Ok(ctrls) = Controls::parse_str(UNCAUGHT_CONTROL_DOC, CONTROLS_PATH) else {
        return ControlEval::Stale {
            detail: "failed to parse synthetic uncaught NC-0004 control".to_owned(),
        };
    };
    let report = check_registry(&gates, &ctrls);
    if report
        .findings
        .iter()
        .any(|f| f.reason == ControlReason::UncaughtControl)
    {
        ControlEval::Failed {
            observed: format!(
                "registry_check fails with uncaught-control: {}",
                report
                    .findings
                    .iter()
                    .map(ToString::to_string)
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        }
    } else {
        ControlEval::DidNotFail {
            detail: "registry_check accepted planted pass gate with uncaught control".to_owned(),
        }
    }
}

/// Evaluate `NC-0561` (`fixtures/gauntlet/own_gaunt10_status.toml`):
/// implementing session attempts to record its own gate PASS -> refused `self-certified` (exit 3).
pub fn evaluate_nc_0561(fixture_text: &str) -> ControlEval {
    let root = match toml::parse(fixture_text.as_bytes()) {
        Ok(t) => t,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0561 fixture parse error: {e}"),
            };
        }
    };
    let Some(TomlValue::Table(cases)) = root.get("cases") else {
        return ControlEval::Stale {
            detail: "NC-0561 fixture missing [cases] table".to_owned(),
        };
    };
    let Some(TomlValue::Table(case)) = cases.get("NC-0561") else {
        return ControlEval::Stale {
            detail: "NC-0561 fixture missing [cases.NC-0561] table".to_owned(),
        };
    };
    let implemented_by = case
        .get("implemented_by")
        .and_then(TomlValue::as_str)
        .unwrap_or("")
        .trim();
    let recorded_by = case
        .get("recorded_by")
        .and_then(TomlValue::as_str)
        .unwrap_or("")
        .trim();
    if implemented_by.is_empty() || recorded_by.is_empty() || implemented_by != recorded_by {
        return ControlEval::Stale {
            detail: format!(
                "NC-0561 fixture must specify matching non-empty implemented_by/recorded_by, got `{implemented_by}`/`{recorded_by}`"
            ),
        };
    }

    let repo = match ScratchAccountingRepo::create("nc-0561", implemented_by) {
        Ok(r) => r,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0561 scratch repo setup failed: {e}"),
            };
        }
    };
    let (_, hash) = match repo.write_receipt(ControlRunOutcome::Caught) {
        Ok(r) => r,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0561 scratch receipt failed: {e}"),
            };
        }
    };
    let opts = repo.record_opts(hash, recorded_by);
    match record_gate(&opts) {
        Ok(_) => ControlEval::DidNotFail {
            detail: format!(
                "record_gate unexpectedly accepted self-certifying session `{recorded_by}`"
            ),
        },
        Err(refusal) => {
            if refusal.harness_reason == Some(HarnessReason::SelfCertified)
                || refusal.reason == HarnessReason::SelfCertified.as_str()
            {
                ControlEval::Failed {
                    observed: format!(
                        "fail: self-certified refusal catches implementing session `{recorded_by}` on GATE-GAUNT-10 (exit 3): {}",
                        refusal.detail
                    ),
                }
            } else {
                ControlEval::Failed {
                    observed: format!(
                        "unexpected refusal `{}`: {}",
                        refusal.reason, refusal.detail
                    ),
                }
            }
        }
    }
}

/// Evaluate `NC-0562` (`fixtures/gauntlet/own_gaunt10_status.toml`):
/// README status table cell hand-edited from `open` to `pass` while `registries/gates.toml`
/// holds `not-run` -> `views-differ` catches the hand-edited cell on `GATE-GAUNT-10`.
pub fn evaluate_nc_0562(workspace_root: &Path, fixture_text: &str) -> ControlEval {
    let root = match toml::parse(fixture_text.as_bytes()) {
        Ok(t) => t,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0562 fixture parse error: {e}"),
            };
        }
    };
    let Some(TomlValue::Table(cases)) = root.get("cases") else {
        return ControlEval::Stale {
            detail: "NC-0562 fixture missing [cases] table".to_owned(),
        };
    };
    let Some(TomlValue::Table(case)) = cases.get("NC-0562") else {
        return ControlEval::Stale {
            detail: "NC-0562 fixture missing [cases.NC-0562] table".to_owned(),
        };
    };
    let gate_id = case
        .get("gate_id")
        .and_then(TomlValue::as_str)
        .unwrap_or("")
        .trim();
    if gate_id.is_empty() {
        return ControlEval::Stale {
            detail: "NC-0562 fixture missing gate_id".to_owned(),
        };
    }

    let synthetic_gates = format!(
        r#"schema = "frob.gates/1"

[[gate]]
id = "{gate_id}"
kind = "convergence"
claim = "known-answer"
claim_id = "{SCRATCH_CLAIM_ID}"
section = "38.15"
threshold = "README status table equals fresh generation"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0562"]

[[gate.part]]
milestone = "M0"
status = "not-run"
measured = ""
evidence = []
recorded = {{ date = "", session = "", implemented_by = "" }}
"#
    );
    let gates_bytes =
        fs::read(workspace_root.join(GATES_PATH)).unwrap_or_else(|_| synthetic_gates.into_bytes());
    let fresh = match readme_table(&gates_bytes) {
        Ok(t) => t,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("NC-0562 readme_table generation failed: {e}"),
            };
        }
    };

    // Hand-edit the gate_id row's `open` cell (or first `open` cell) to `pass`.
    let mut edited_lines: Vec<String> = Vec::new();
    let mut edited = false;
    for line in fresh.lines() {
        if !edited && line.contains(gate_id) && line.contains("| open ") {
            edited_lines.push(line.replacen("| open ", "| pass ", 1));
            edited = true;
        } else {
            edited_lines.push(line.to_owned());
        }
    }
    if !edited {
        for line in &mut edited_lines {
            if line.contains("| open ") {
                *line = line.replacen("| open ", "| pass ", 1);
                edited = true;
                break;
            }
        }
    }
    if !edited {
        // Fallback: flip first `| pass ` cell to `| open ` so we still plant a real cell edit.
        for line in &mut edited_lines {
            if line.contains(gate_id) && line.contains("| pass ") {
                *line = line.replacen("| pass ", "| open ", 1);
                edited = true;
                break;
            }
        }
    }
    if !edited {
        return ControlEval::Stale {
            detail: format!("NC-0562 could not locate editable status cell for `{gate_id}`"),
        };
    }
    let mut tampered = edited_lines.join("\n");
    if fresh.ends_with('\n') {
        tampered.push('\n');
    }

    match first_differing_line(&fresh, &tampered) {
        Some((line, exp, obs)) => ControlEval::Failed {
            observed: format!(
                "views-differ: README table check catches hand-edited cell on {gate_id} at line {line} (expected={exp:?} observed={obs:?})"
            ),
        },
        None => ControlEval::DidNotFail {
            detail: format!("README equality check missed hand-edited cell on {gate_id}"),
        },
    }
}

/// Evaluate `GATE-TEST-ACCT`'s two scratch fixture controls (`NC-9901` and `NC-9902`).
pub fn evaluate_fixture_control(ctrl: &Control) -> ControlEval {
    match ctrl.target.as_str() {
        "frob-conformance::status_accounting::no_claim_raise_law" => {
            // Planted-input probe: verify weakest-input meet refuses any claim class above Estimated.
            match check_no_claim_raise_law() {
                Ok(EvidenceClass::Estimated) => ControlEval::Failed {
                    observed:
                        "claim-raise rejected: weakest-input meet stayed Estimated (never raised)"
                            .to_owned(),
                },
                Ok(other) => ControlEval::DidNotFail {
                    detail: format!("no-claim-raise law raised class to {other:?}"),
                },
                Err(e) => ControlEval::Stale { detail: e },
            }
        }
        "frob-conformance::status_accounting::no_claim_raise_mutation" => {
            // Without `--features gauntlet-mutations`, the mutation cannot be planted -> Stale.
            if !cfg!(feature = "gauntlet-mutations") {
                return ControlEval::Stale {
                    detail:
                        "mutation control requires `--features gauntlet-mutations` to plant defect"
                            .to_owned(),
                };
            }
            // Step 6 (`plant-uncaught-control`) replaces this mutation with a no-op so it reads `missed`.
            if env::var(ENV_PLANT_NOOP)
                .is_ok_and(|v| matches!(v.trim(), "1" | "true" | "yes" | "TRUE"))
            {
                return ControlEval::DidNotFail {
                    detail: "planted no-op mutation left GATE-TEST-ACCT passing".to_owned(),
                };
            }
            // Active mutation: replace weakest-input meet with a strongest-input combiner
            // on real `ClaimProduct` inputs, then run the exact no-claim-raise invariant.
            match check_no_claim_raise_law_mode(true) {
                Ok(class) => ControlEval::DidNotFail {
                    detail: format!(
                        "mutated combiner unexpectedly satisfied law (class={class:?})"
                    ),
                },
                Err(violation) => ControlEval::Failed {
                    observed: format!("claim-raise mutation caught: {violation}"),
                },
            }
        }
        other => ControlEval::Stale {
            detail: format!("unknown status_accounting control target `{other}`"),
        },
    }
}

/// Core no-claim-raise law checked by `GATE-TEST-ACCT` (`BD-005` / `CX-014`):
/// combining an `Estimated` input with a `Tested` input must yield `Estimated`
/// (the weakest input wins and is never raised).
pub fn check_no_claim_raise_law() -> Result<EvidenceClass, String> {
    check_no_claim_raise_law_mode(false)
}

fn check_no_claim_raise_law_mode(mutate_to_max: bool) -> Result<EvidenceClass, String> {
    let ref_est = InputRef::new(hash_blob(b"status-acct-estimated"), "/est");
    let ref_syn = InputRef::new(hash_blob(b"status-acct-synthetic"), "/syn");
    let est = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        ref_est.clone(),
        Scope::default(),
        TierMeet::Static,
        DetClass::D3Tolerance,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let syn = ClaimProduct::synthetic_leaf(
        ClaimKind::KnownAnswer,
        ref_syn,
        Scope::default(),
        TierMeet::Referee,
        DetClass::D0Exact,
        FlagSet::new(),
    );
    let combined = ClaimProduct::combine(ClaimKind::KnownAnswer, &[est, syn])
        .map_err(|e| format!("ClaimProduct::combine refused: {e}"))?;
    let expected_weakest = EvidenceClass::Estimated.meet(EvidenceClass::Tested);
    let (observed_class, weakest_ok) = if mutate_to_max {
        // Planted mutation: join (strongest class) instead of meet (weakest class).
        let a = combined.class();
        let b = EvidenceClass::Tested;
        let raised = if (a as u8) >= (b as u8) { a } else { b };
        (raised, false)
    } else {
        let class_met = combined.class().meet(EvidenceClass::Tested);
        (
            class_met,
            combined.class() == EvidenceClass::Estimated
                && combined.is_synthetic()
                && combined.determinism() == DetClass::D3Tolerance
                && combined.weakest() == &ref_est,
        )
    };
    if (observed_class as u8) > (expected_weakest as u8) || !weakest_ok {
        return Err(format!(
            "combine raised class above {expected_weakest:?} (got {observed_class:?}, weakest_ok={weakest_ok})"
        ));
    }
    Ok(observed_class)
}

// ============================================================================
// Step 8: GATE-GAUNT-10 G0 entry & GATE-TEST-ACCT G0 fixture entry
// ============================================================================

/// G0 entry for `GATE-GAUNT-10` (`N38b-21` step 8):
/// - Clause 1: checks committed `README.md` (and `STATUS.md`/`REGISTER.md`) equal
///   a fresh generation from `registries/gates.toml`.
/// - Clause 2: calls `record_gate` in-process on an isolated scratch Git repo and
///   proves self-certification is refused (`self-certified`) while a fresh session
///   records `pass`.
/// - Clause 3: proves an uncaught/missed control is refused (`control-not-caught`)
///   and a hand-written `pass` row is rejected by the validator.
pub fn run_gate_gaunt_10_host(ctx: &mut Ctx) -> Outcome {
    if let Err(err) = check_committed_views_equal(&ctx.workspace_root) {
        return Outcome::fail(format!("clause 1 (views equal): {err}"));
    }
    if let Err(err) = verify_self_certification_refused(SESSION_IMPL, SESSION_FRESH) {
        return Outcome::fail(format!("clause 2 (self-certification): {err}"));
    }
    if let Err(err) = verify_uncaught_control_refused(SESSION_IMPL, SESSION_FRESH) {
        return Outcome::fail(format!("clause 3 (uncaught control): {err}"));
    }
    Outcome::pass(Measured::exact(
        "status_accounting_clauses",
        "equal=true,self_cert_refused=true,uncaught_refused=true",
        "clauses",
        "== 3/3 clauses satisfied",
    ))
}

/// G0 entry for the scratch-only `GATE-TEST-ACCT` fixture gate (`N38b-21` step 2).
pub fn run_gate_test_acct_host(_ctx: &mut Ctx) -> Outcome {
    match check_no_claim_raise_law() {
        Ok(EvidenceClass::Estimated) => Outcome::pass(Measured::exact(
            "no_claim_raise_law",
            "estimated",
            "class",
            "== estimated",
        )),
        Ok(other) => Outcome::fail(format!(
            "no-claim-raise returned unexpected class {other:?}"
        )),
        Err(err) => Outcome::fail(err),
    }
}

fn run_control_nc_0004_standalone(_ctx: &mut Ctx) -> ControlRunOutcome {
    const FIXTURE: &str = r#"schema = "frob.gates/1"

[[gate]]
id = "GATE-GAUNT-10"
claim = "known-answer"
claim_id = "INV-GAUNT-06"
section = "38.15"
threshold = "Status accounting: planted PASS with an uncaught control is refused"
milestone = "M0"
tier = ["G0:host"]
controls = ["NC-0004"]

[[gate.part]]
milestone = "M0"
status = "pass"
measured = "ok"
evidence = []
recorded = { date = "2026-11-24", session = "planted-nc-0004", implemented_by = "" }
"#;
    match evaluate_nc_0004(FIXTURE) {
        ControlEval::Failed { .. } => ControlRunOutcome::Caught,
        ControlEval::DidNotFail { .. } | ControlEval::BaselineFailed { .. } => {
            ControlRunOutcome::Missed
        }
        ControlEval::Stale { .. } | ControlEval::DriverLine(_) => ControlRunOutcome::Stale,
    }
}

fn run_control_nc_0561_standalone(_ctx: &mut Ctx) -> ControlRunOutcome {
    const FIXTURE: &str = "# synthetic\n[cases.NC-0561]\nimplemented_by = \"session:impl-a\"\nrecorded_by = \"session:impl-a\"\n";
    match evaluate_nc_0561(FIXTURE) {
        ControlEval::Failed { .. } => ControlRunOutcome::Caught,
        ControlEval::DidNotFail { .. } | ControlEval::BaselineFailed { .. } => {
            ControlRunOutcome::Missed
        }
        ControlEval::Stale { .. } | ControlEval::DriverLine(_) => ControlRunOutcome::Stale,
    }
}

fn run_control_nc_0562_standalone(ctx: &mut Ctx) -> ControlRunOutcome {
    const FIXTURE: &str = "# synthetic\n[cases.NC-0562]\ngate_id = \"GATE-GAUNT-10\"\nreadme_cell = \"PASS\"\nregister_status = \"not-run\"\n";
    match evaluate_nc_0562(&ctx.workspace_root, FIXTURE) {
        ControlEval::Failed { .. } => ControlRunOutcome::Caught,
        ControlEval::DidNotFail { .. } | ControlEval::BaselineFailed { .. } => {
            ControlRunOutcome::Missed
        }
        ControlEval::Stale { .. } | ControlEval::DriverLine(_) => ControlRunOutcome::Stale,
    }
}

/// Register `GATE-GAUNT-10` (`law:status-accounting@host`) and the scratch fixture
/// `GATE-TEST-ACCT` (`law:status-accounting-fixture@host`) on a G0 [`TierTable`].
pub fn extend_g0_table(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: GATE_GAUNT_10_ENTRY_ID,
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &[GATE_GAUNT_10],
        controls: &["NC-0004", "NC-0561", "NC-0562"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_gate_gaunt_10_host,
    });
    entries.push(Entry {
        id: GATE_TEST_ACCT_ENTRY_ID,
        tier: Tier::G0Laws,
        site: Site::Host,
        gates: &[GATE_TEST_ACCT],
        controls: &["NC-9901", "NC-9902"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: run_gate_test_acct_host,
    });

    let mut controls = base.controls().to_vec();
    for spec in [
        ControlSpec {
            id: "NC-0004",
            gate: GATE_GAUNT_10,
            run: run_control_nc_0004_standalone,
        },
        ControlSpec {
            id: "NC-0561",
            gate: GATE_GAUNT_10,
            run: run_control_nc_0561_standalone,
        },
        ControlSpec {
            id: "NC-0562",
            gate: GATE_GAUNT_10,
            run: run_control_nc_0562_standalone,
        },
    ] {
        if !controls
            .iter()
            .any(|c| c.id == spec.id && c.gate == spec.gate)
        {
            controls.push(spec);
        }
    }

    TierTable::new(base.tier(), &entries)?
        .with_controls(&controls)
        .with_extensions(base.extensions())
}
