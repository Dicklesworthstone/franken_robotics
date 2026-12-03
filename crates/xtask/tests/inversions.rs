//! Integration tests for the L-10 inversion register (`crates/xtask/src/inversions.rs`,
//! bead N34-06).
//!
//! Synthetic scratch workspaces are created under
//! `${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-AzureCarp/` and never deleted (rule 6).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use xtask::check_layers::{
    RULE_INVERSION_WITHOUT_ADR, RULE_L1_UPWARD, RULE_UNLISTED_IMPLEMENTOR,
    RULE_UNREGISTERED_INVERSION, RULE_WRONG_HOME, check_layers, check_layers_with_tables,
};
use xtask::crate_map::{CRATE_MAP, TOMBSTONES};
use xtask::inversions::{INVERSIONS, InversionAuthority, InversionRow};
use xtask::metadata::WorkspaceRoot;
use xtask::report::Finding;

/// Expected number of rows in `INVERSIONS`.
///
/// Five standing rows at M0 (`N34-06`) plus one ADR-backed row (`fork-service`,
/// `N27a-01`, `ADR-WS-07`). Any later bead that adds an ADR-backed inversion row
/// raises this constant in the same commit; adding a row without updating this
/// constant fails `register_row_count`.
const EXPECTED_ROW_COUNT: usize = 6;

const STANDING_SPEC: &[(&str, &str, &str, &[&str])] = &[
    (
        "device-backend",
        "frob_kernels::KernelBackend",
        "frob-kernels",
        &["frob-spark-cuda", "frob-spark-metal"],
    ),
    (
        "evidence-sink",
        "frob_core::ports::EvidenceSink",
        "frob-core",
        &["frob-chronicle"],
    ),
    (
        "trace-source",
        "frob_core::ports::TraceSource",
        "frob-core",
        &["frob-chronicle"],
    ),
    (
        "job-context",
        "frob_core::ports::JobContext",
        "frob-core",
        &["frob-verbs", "frob-cli"],
    ),
    (
        "certificate-sink",
        "frob_core::ports::CertificateSink",
        "frob-core",
        &["frob-lemma"],
    ),
];

static COUNTER: AtomicU64 = AtomicU64::new(0);

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crates/xtask sits two levels below repo root")
        .to_path_buf()
}

fn make_scratch_dir(label: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let dir = base
        .join("frob-AzureCarp")
        .join(format!("xtask-inversions-{label}-{ts}-{pid}-{n}"));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

fn write_file(path: &Path, content: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, content).expect("write synthetic fixture file");
}

fn write_workspace(root: &Path, members: &[&str]) {
    let m: Vec<String> = members.iter().map(|s| format!("\"{s}\"")).collect();
    let toml = format!(
        "# synthetic workspace for N34-06\n[workspace]\nresolver = \"3\"\nmembers = [{}]\n",
        m.join(", ")
    );
    write_file(&root.join("Cargo.toml"), &toml);
    for row in INVERSIONS {
        if let InversionAuthority::Adr(adr_path) = row.authority {
            write_file(&root.join(adr_path), "# synthetic ADR stub\n");
        }
    }
}

fn write_crate(
    root: &Path,
    rel_dir: &str,
    name: &str,
    layer_toml: &str,
    rank: u8,
    extra_toml: &str,
    lib_rs: &str,
) {
    let dir = root.join(rel_dir);
    let manifest = format!(
        "# synthetic crate for N34-06\n\
         [package]\n\
         name = \"{name}\"\n\
         version = \"0.0.1\"\n\
         edition = \"2024\"\n\n\
         [package.metadata.frob]\n\
         layer = {layer_toml}\n\
         rank = {rank}\n\n\
         {extra_toml}\n"
    );
    write_file(&dir.join("Cargo.toml"), &manifest);
    write_file(
        &dir.join("src").join("lib.rs"),
        if lib_rs.is_empty() {
            "// synthetic crate source\n"
        } else {
            lib_rs
        },
    );
}

fn rules_of(findings: &[Finding]) -> Vec<&'static str> {
    findings.iter().map(|f| f.rule).collect()
}

/// Verify the rule L-10 invariant over any candidate register slice:
/// - Exactly five rows carry `InversionAuthority::Standing`, matching `STANDING_SPEC`.
/// - Every non-standing row carries `InversionAuthority::Adr` with a non-empty path.
fn validate_standing_rows(rows: &[InversionRow]) -> Result<(), String> {
    let standing: Vec<&InversionRow> = rows
        .iter()
        .filter(|r| matches!(r.authority, InversionAuthority::Standing))
        .collect();
    if standing.len() != STANDING_SPEC.len() {
        return Err(format!(
            "expected exactly {} standing inversions, found {}",
            STANDING_SPEC.len(),
            standing.len()
        ));
    }

    for &(id, trait_path, defining_crate, allowed_implementors) in STANDING_SPEC {
        let Some(row) = standing.iter().find(|r| r.id == id) else {
            return Err(format!("missing standing inversion row `{id}`"));
        };
        if row.trait_path != trait_path {
            return Err(format!(
                "row `{id}` trait_path mismatch: got `{}`, expected `{trait_path}`",
                row.trait_path
            ));
        }
        if row.defining_crate != defining_crate {
            return Err(format!(
                "row `{id}` defining_crate mismatch: got `{}`, expected `{defining_crate}`",
                row.defining_crate
            ));
        }
        if row.allowed_implementors != allowed_implementors {
            return Err(format!(
                "row `{id}` allowed_implementors mismatch: got {:?}, expected {:?}",
                row.allowed_implementors, allowed_implementors
            ));
        }
    }

    for row in rows {
        match row.authority {
            InversionAuthority::Standing => {}
            InversionAuthority::Adr(path) if !path.trim().is_empty() => {}
            InversionAuthority::Adr(_) | InversionAuthority::None => {
                return Err(format!(
                    "non-standing row `{}` must carry a non-empty ADR path",
                    row.id
                ));
            }
        }
    }

    Ok(())
}

#[test]
fn register_has_five_standing_rows() {
    validate_standing_rows(INVERSIONS)
        .expect("live INVERSIONS register must contain exactly the five standing L-10 rows");

    // Negative control: planting a sixth row marked `Standing` must make the
    // standing-row validator fail (a sixth inversion requires an ADR, never relabelling).
    let mut planted = INVERSIONS.to_vec();
    planted.push(InversionRow {
        id: "sneaky-sixth-standing",
        trait_path: "frob_core::ports::SneakySixth",
        defining_crate: "frob-core",
        allowed_implementors: &["frob-verbs"],
        authority: InversionAuthority::Standing,
    });
    let err = validate_standing_rows(&planted)
        .expect_err("a sixth Standing row must fail register_has_five_standing_rows");
    assert!(
        err.contains("expected exactly 5 standing inversions, found 6"),
        "unexpected error message: {err}"
    );
}

#[test]
fn register_row_count() {
    assert_eq!(
        INVERSIONS.len(),
        EXPECTED_ROW_COUNT,
        "INVERSIONS row count must match EXPECTED_ROW_COUNT ({EXPECTED_ROW_COUNT}); \
         update EXPECTED_ROW_COUNT in the same commit when adding an ADR-backed inversion"
    );
}

#[test]
fn null_impl_in_defining_crate_passes() {
    let root = repo_root();
    let outcome = check_layers(&root, &[WorkspaceRoot::core(&root)])
        .expect("check_layers on clean repository tree");
    let l10_findings: Vec<&Finding> = outcome
        .findings
        .iter()
        .filter(|f| f.rule.starts_with("L-10."))
        .collect();
    assert!(
        l10_findings.is_empty(),
        "clean repo with five standing rows and four null impls in frob-core must have no L-10 findings: {l10_findings:?}"
    );
    assert!(
        outcome.findings.is_empty(),
        "clean repo tree must pass check-layers with zero findings: {:?}",
        outcome.findings
    );
}

#[test]
fn marker_without_row_is_finding() {
    let root = make_scratch_dir("marker-without-row");
    write_workspace(&root, &["crates/*"]);
    write_crate(
        &root,
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "",
        "// frob:inversion unknown-port\npub trait UnknownPort {}\n",
    );

    let outcome = check_layers(&root, &[WorkspaceRoot::core(&root)]).expect("check_layers");
    assert_eq!(
        rules_of(&outcome.findings),
        vec![RULE_UNREGISTERED_INVERSION]
    );
    assert_eq!(outcome.findings[0].subject, "unknown-port");
    assert_eq!(outcome.findings[0].path, "crates/frob-core/src/lib.rs");
    assert_eq!(outcome.findings[0].line, Some(1));
}

#[test]
fn implementor_outside_allow_list_is_finding() {
    let root = make_scratch_dir("implementor-outside-allow-list");
    write_workspace(&root, &["crates/*"]);
    write_crate(
        &root,
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "",
        "// frob:inversion evidence-sink\npub trait EvidenceSink {}\n",
    );
    write_crate(
        &root,
        "crates/frob-control",
        "frob-control",
        "4",
        2,
        "[dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        "pub struct X;\nimpl frob_core::EvidenceSink for X {}\n",
    );
    // Allowed implementor (frob-chronicle) must produce no finding.
    write_crate(
        &root,
        "crates/frob-chronicle",
        "frob-chronicle",
        "6",
        2,
        "[dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        "pub struct RealLedgerSink;\nimpl frob_core::EvidenceSink for RealLedgerSink {}\n",
    );

    let outcome = check_layers(&root, &[WorkspaceRoot::core(&root)]).expect("check_layers");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_UNLISTED_IMPLEMENTOR]);
    assert_eq!(outcome.findings[0].subject, "frob-control -> evidence-sink");
    assert_eq!(outcome.findings[0].path, "crates/frob-control/src/lib.rs");
    assert_eq!(outcome.findings[0].line, Some(2));
}

#[test]
fn trait_defined_in_wrong_crate_is_finding() {
    let root = make_scratch_dir("trait-wrong-home");
    write_workspace(&root, &["crates/*"]);
    write_crate(
        &root,
        "crates/frob-control",
        "frob-control",
        "4",
        2,
        "",
        "pub trait TraceSource {}\n",
    );

    let outcome = check_layers(&root, &[WorkspaceRoot::core(&root)]).expect("check_layers");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_WRONG_HOME]);
    assert_eq!(outcome.findings[0].subject, "frob-control::TraceSource");
    assert_eq!(outcome.findings[0].path, "crates/frob-control/src/lib.rs");
    assert_eq!(outcome.findings[0].line, Some(1));
}

#[test]
fn row_without_adr_is_finding() {
    let root = make_scratch_dir("row-without-adr");
    write_workspace(&root, &["crates/*"]);
    write_crate(&root, "crates/frob-core", "frob-core", "0", 1, "", "");
    write_file(
        &root.join("docs/adr/ADR-SYNTH-VALID.md"),
        "# Synthetic ADR\n",
    );

    let mut with_none = INVERSIONS.to_vec();
    with_none.push(InversionRow {
        id: "rogue-no-authority",
        trait_path: "frob_core::ports::RogueNoAuth",
        defining_crate: "frob-core",
        allowed_implementors: &["frob-verbs"],
        authority: InversionAuthority::None,
    });
    let out_none = check_layers_with_tables(
        &root,
        &[WorkspaceRoot::core(&root)],
        CRATE_MAP,
        TOMBSTONES,
        &with_none,
    )
    .expect("check_layers with InversionAuthority::None");
    assert_eq!(
        rules_of(&out_none.findings),
        vec![RULE_INVERSION_WITHOUT_ADR]
    );
    assert_eq!(out_none.findings[0].subject, "rogue-no-authority");

    let mut with_missing_adr = INVERSIONS.to_vec();
    with_missing_adr.push(InversionRow {
        id: "rogue-missing-adr",
        trait_path: "frob_core::ports::RogueMissingAdr",
        defining_crate: "frob-core",
        allowed_implementors: &["frob-verbs"],
        authority: InversionAuthority::Adr("docs/adr/ADR-DOES-NOT-EXIST.md"),
    });
    let out_missing = check_layers_with_tables(
        &root,
        &[WorkspaceRoot::core(&root)],
        CRATE_MAP,
        TOMBSTONES,
        &with_missing_adr,
    )
    .expect("check_layers with nonexistent ADR");
    assert_eq!(
        rules_of(&out_missing.findings),
        vec![RULE_INVERSION_WITHOUT_ADR]
    );
    assert_eq!(out_missing.findings[0].subject, "rogue-missing-adr");

    // Positive companion: a sixth row naming an existing ADR file passes.
    let mut with_existing_adr = INVERSIONS.to_vec();
    with_existing_adr.push(InversionRow {
        id: "valid-adr-inversion",
        trait_path: "frob_core::ports::ValidAdrPort",
        defining_crate: "frob-core",
        allowed_implementors: &["frob-verbs"],
        authority: InversionAuthority::Adr("docs/adr/ADR-SYNTH-VALID.md"),
    });
    let out_valid = check_layers_with_tables(
        &root,
        &[WorkspaceRoot::core(&root)],
        CRATE_MAP,
        TOMBSTONES,
        &with_existing_adr,
    )
    .expect("check_layers with existing ADR");
    assert!(
        out_valid.findings.is_empty(),
        "sixth row with existing ADR file must pass, got {:?}",
        out_valid.findings
    );
}

#[test]
fn layer_5_scratch_crate_trace_source_compiles_and_direct_chronicle_fails() {
    let real_frob_core = repo_root().join("crates").join("frob-core");
    let frob_core_path = real_frob_core
        .to_str()
        .expect("repo path is UTF-8")
        .replace('\\', "/");

    // 1. Layer-5 crate (`frob-autopsy`, layer 5 rank 2) depending only on `frob-core`
    //    compiles a real function taking `&dyn TraceSource` and passes `check-layers`.
    let ok_root = make_scratch_dir("layer5-trace-source-ok");
    write_workspace(&ok_root, &["crates/*"]);
    write_crate(
        &ok_root,
        "crates/frob-autopsy",
        "frob-autopsy",
        "5",
        2,
        &format!("[dependencies]\nfrob-core = {{ path = \"{frob_core_path}\" }}\n"),
        "\
use frob_core::ports::{RunRef, SnapshotRef, Tick, TraceSource, WorldAddr};
use frob_core::refusal::Refusal;

#[allow(clippy::result_large_err)]
pub fn read_parent_snapshot(
    source: &dyn TraceSource,
    run: RunRef,
    world: WorldAddr,
    tick: Tick,
) -> Result<SnapshotRef, Refusal> {
    source.snapshot(run, world, tick)
}
",
    );

    let ok_outcome = check_layers(&ok_root, &[WorkspaceRoot::core(&ok_root)])
        .expect("check_layers on layer-5 scratch crate");
    assert!(
        ok_outcome.findings.is_empty(),
        "layer-5 crate depending only on frob-core must pass check-layers, got {:?}",
        ok_outcome.findings
    );

    let target_dir = ok_root.join("target");
    let check_out = Command::new("cargo")
        .args(["check", "--offline", "-j", "1", "--manifest-path"])
        .arg(ok_root.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("CARGO_BUILD_BUILD_DIR", &target_dir)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_BUILD_JOBS", "1")
        .output()
        .expect("spawn cargo check on layer-5 scratch crate");
    assert!(
        check_out.status.success(),
        "layer-5 scratch crate taking `&dyn TraceSource` failed to compile:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&check_out.stdout),
        String::from_utf8_lossy(&check_out.stderr),
    );

    // 2. The same layer-5 crate with a direct dependency on `frob-chronicle` (layer 6)
    //    must fail `check-layers` with `L-1.upward`.
    let bad_root = make_scratch_dir("layer5-direct-chronicle-fail");
    write_workspace(&bad_root, &["crates/*"]);
    write_crate(
        &bad_root,
        "crates/frob-chronicle",
        "frob-chronicle",
        "6",
        2,
        "",
        "",
    );
    write_crate(
        &bad_root,
        "crates/frob-autopsy",
        "frob-autopsy",
        "5",
        2,
        "[dependencies]\nfrob-chronicle = { path = \"../frob-chronicle\" }\n",
        "",
    );

    let bad_outcome = check_layers(&bad_root, &[WorkspaceRoot::core(&bad_root)])
        .expect("check_layers on upward layer-5 -> layer-6 edge");
    assert_eq!(rules_of(&bad_outcome.findings), vec![RULE_L1_UPWARD]);
    assert_eq!(
        bad_outcome.findings[0].subject,
        "frob-autopsy -> frob-chronicle"
    );
}

#[test]
fn fork_service_row_registered_and_adr_backed() {
    let row = INVERSIONS
        .iter()
        .find(|r| r.id == "fork-service")
        .expect("INVERSIONS must contain the `fork-service` row (N27a-01)");
    assert_eq!(row.trait_path, "frob_core::fork::ForkService");
    assert_eq!(row.defining_crate, "frob-core");
    assert_eq!(row.allowed_implementors, &["frob-chronicle"]);
    assert_eq!(
        row.authority,
        InversionAuthority::Adr("docs/adr/ADR-WS-07-fork-service-inversion.md")
    );
    assert!(
        repo_root()
            .join("docs/adr/ADR-WS-07-fork-service-inversion.md")
            .is_file(),
        "ADR-WS-07-fork-service-inversion.md must exist on disk"
    );

    // Negative control: a scratch workspace missing the ADR file must fail with
    // L-10.inversion-without-adr for `fork-service`.
    let missing_adr_root = make_scratch_dir("fork-service-missing-adr");
    write_file(
        &missing_adr_root.join("Cargo.toml"),
        "[workspace]\nresolver = \"3\"\nmembers = [\"crates/*\"]\n",
    );
    write_crate(
        &missing_adr_root,
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "",
        "",
    );
    let out = check_layers(&missing_adr_root, &[WorkspaceRoot::core(&missing_adr_root)])
        .expect("check_layers missing ADR");
    assert_eq!(rules_of(&out.findings), vec![RULE_INVERSION_WITHOUT_ADR]);
    assert_eq!(out.findings[0].subject, "fork-service");
}

#[test]
fn fork_service_unlisted_implementor_in_frob_autopsy_is_finding() {
    let root = make_scratch_dir("fork-service-unlisted-autopsy");
    write_workspace(&root, &["crates/*"]);
    write_crate(
        &root,
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "",
        "// frob:inversion fork-service\npub trait ForkService {}\n",
    );
    // Allowed implementor (`frob-chronicle`) must produce zero findings.
    write_crate(
        &root,
        "crates/frob-chronicle",
        "frob-chronicle",
        "6",
        2,
        "[dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        "pub struct ChronicleForks;\nimpl frob_core::ForkService for ChronicleForks {}\n",
    );
    // Unlisted implementor planted in `frob-autopsy` must fail with L-10.unlisted-implementor.
    write_crate(
        &root,
        "crates/frob-autopsy",
        "frob-autopsy",
        "5",
        2,
        "[dependencies]\nfrob-core = { path = \"../frob-core\" }\n",
        "pub struct RogueForks;\nimpl ForkService for RogueForks {}\n",
    );

    let outcome = check_layers(&root, &[WorkspaceRoot::core(&root)]).expect("check_layers");
    assert_eq!(rules_of(&outcome.findings), vec![RULE_UNLISTED_IMPLEMENTOR]);
    assert_eq!(outcome.findings[0].subject, "frob-autopsy -> fork-service");
    assert_eq!(outcome.findings[0].path, "crates/frob-autopsy/src/lib.rs");
    assert_eq!(outcome.findings[0].line, Some(2));
}

#[test]
fn fork_service_marker_without_row_is_finding() {
    let root = make_scratch_dir("fork-service-row-removed");
    write_workspace(&root, &["crates/*"]);
    write_crate(
        &root,
        "crates/frob-core",
        "frob-core",
        "0",
        1,
        "",
        "// frob:inversion fork-service\npub trait ForkService {}\n",
    );

    let without_fork_service: Vec<InversionRow> = INVERSIONS
        .iter()
        .copied()
        .filter(|r| r.id != "fork-service")
        .collect();
    let outcome = check_layers_with_tables(
        &root,
        &[WorkspaceRoot::core(&root)],
        CRATE_MAP,
        TOMBSTONES,
        &without_fork_service,
    )
    .expect("check_layers without fork-service row");
    assert_eq!(
        rules_of(&outcome.findings),
        vec![RULE_UNREGISTERED_INVERSION]
    );
    assert_eq!(outcome.findings[0].subject, "fork-service");
    assert_eq!(outcome.findings[0].path, "crates/frob-core/src/lib.rs");
    assert_eq!(outcome.findings[0].line, Some(1));
}

#[test]
fn layer_5_scratch_crate_fork_service_compiles() {
    let real_frob_core = repo_root().join("crates").join("frob-core");
    let frob_core_path = real_frob_core
        .to_str()
        .expect("repo path is UTF-8")
        .replace('\\', "/");

    let ok_root = make_scratch_dir("layer5-fork-service-ok");
    write_workspace(&ok_root, &["crates/*"]);
    write_crate(
        &ok_root,
        "crates/frob-autopsy",
        "frob-autopsy",
        "5",
        2,
        &format!("[dependencies]\nfrob-core = {{ path = \"{frob_core_path}\" }}\n"),
        "\
use frob_core::fork::{ChildOutcome, ChildSpec, ForkRequest, ForkService};
use frob_core::ports::JobContext;
use frob_core::refusal::Refusal;

#[allow(clippy::result_large_err)]
pub fn run_counterfactual(
    forks: &dyn ForkService,
    req: &ForkRequest,
    children: &[ChildSpec],
    cx: &dyn JobContext,
) -> Result<Vec<ChildOutcome>, Refusal> {
    let _classified = forks.classify(req)?;
    let point = forks.open(req, cx)?;
    let batch = forks.spawn(&point, children, cx)?;
    forks.outcomes(&batch, cx)
}
",
    );

    let ok_outcome = check_layers(&ok_root, &[WorkspaceRoot::core(&ok_root)])
        .expect("check_layers on layer-5 fork-service scratch crate");
    assert!(
        ok_outcome.findings.is_empty(),
        "layer-5 crate using &dyn ForkService must pass check-layers, got {:?}",
        ok_outcome.findings
    );

    let target_dir = ok_root.join("target");
    let check_out = Command::new("cargo")
        .args(["check", "--offline", "-j", "1", "--manifest-path"])
        .arg(ok_root.join("Cargo.toml"))
        .env("CARGO_TARGET_DIR", &target_dir)
        .env("CARGO_BUILD_BUILD_DIR", &target_dir)
        .env("CARGO_NET_OFFLINE", "true")
        .env("CARGO_BUILD_JOBS", "1")
        .output()
        .expect("spawn cargo check on layer-5 fork-service scratch crate");
    assert!(
        check_out.status.success(),
        "layer-5 scratch crate taking `&dyn ForkService` failed to compile:\nstdout:\n{}\nstderr:\n{}",
        String::from_utf8_lossy(&check_out.stdout),
        String::from_utf8_lossy(&check_out.stderr),
    );
}
