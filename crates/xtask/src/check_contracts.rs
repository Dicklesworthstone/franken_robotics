//! `xtask check-contracts`: `CONTRACT.md` sections, `contract.toml` schema and
//! registry cross-checks, doorway evidence rules, and crate line caps (bead N34-08).
//!
//! Enforces eleven rule groups over declared `cargo metadata --no-deps` edges,
//! `CONTRACT.md`, `contract.toml` (read strictly through `frob_core::registry::toml`),
//! `registries/refusals.toml`, `registries/gates.toml`, `crate_map::CRATE_MAP`,
//! `check_unsafe::DOORWAY_SITES`, and workspace `*.rs` source files:
//! 1. `contract.missing` / `contract.missing-for-target`
//! 2. `contract.section-missing` (ten required level-2 sections, non-empty bodies)
//! 3. `contract.no-conformance-test` (`tests/conformance.rs` presence)
//! 4. `contract.schema` (`contract.toml` against `schemas/contract.schema.json`)
//! 5. `contract.layer-mismatch` (`layer`/`rank` against `CRATE_MAP` only)
//! 6. `contract.features-mismatch` (manifest `[features]` parity + F/M prefix & kill gate)
//! 7. `contract.unknown-reference` (`refusals`, `gates`, and feature `kill` gates)
//! 8. `contract.safe-mode` (`reference-path` or `refuse:<code>` with registered code)
//! 9. `contract.plane` (`compute` or `decision`; L-11 layer contradictions stay in `check-layers`)
//! 10. `contract.float-ok` & `contract.determinism-evidence` (reading `DOORWAY_SITES`)
//! 11. `cap.over-115` (LF-exact line counting, >= 115% cap, `facts.watch`, non-Rust & workspace totals)
//!
//! Determinism class D0: findings and facts are strictly sorted and repeatable;
//! non-LF (`\r`) line endings in `*.rs` files are reported as a tree fault.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};

use frob_core::contract::{GateDeclErrorKind, GateRole, read_gate_decls, read_gate_decls_str_all};
use frob_core::registry::toml::{self, Fields, Spanned, Table, Value};

use crate::check_deps_standalone::is_worker_retarget_package;
use crate::check_unsafe::{DOORWAY_SITES, DoorwaySite};
use crate::cli::{CheckContext, CheckError, CheckOutcome};
use crate::crate_map::{
    CAP_TRIGGER_PERCENT, CRATE_MAP, CrateRow, Finding, Layer, NON_RUST_CAPS, lookup_in,
    trigger_cap_kloc,
};
use crate::metadata::{
    PackageMeta, WorkspaceKind, WorkspaceRoot, canonical_or_clean, load_declared_metadata,
    normalize_rel_path,
};
use crate::report::FactValue;
use crate::schema_keys::KeySpec;
use crate::status_table::{
    parse_formats_toml_strict, parse_gates_toml, validate_demo_cross_fields,
    validate_demo_yaml_with_line,
};

/// Rule 1a: a workspace member lacks `CONTRACT.md` or `contract.toml`.
pub const RULE_CONTRACT_MISSING: &str = "contract.missing";
/// Rule 1b: a crate depended on by another repository crate lacks `CONTRACT.md` or `contract.toml`.
pub const RULE_CONTRACT_MISSING_FOR_TARGET: &str = "contract.missing-for-target";
/// Rule 2: `CONTRACT.md` lacks one of the ten required level-2 sections or a section is empty.
pub const RULE_CONTRACT_SECTION_MISSING: &str = "contract.section-missing";
/// Rule 3: `tests/conformance.rs` is missing.
pub const RULE_CONTRACT_NO_CONFORMANCE_TEST: &str = "contract.no-conformance-test";
/// Rule 4: `contract.toml` fails `schemas/contract.schema.json`.
pub const RULE_CONTRACT_SCHEMA: &str = "contract.schema";
/// Rule 5: `layer` or `rank` in `contract.toml` differs from the crate map.
pub const RULE_CONTRACT_LAYER_MISMATCH: &str = "contract.layer-mismatch";
/// Rule 6: `[features]` disagrees with manifest `[features]` or F/M tier lacks prefix/kill gate.
pub const RULE_CONTRACT_FEATURES_MISMATCH: &str = "contract.features-mismatch";
/// Rule 7: a cited refusal code, gate ID, or feature kill gate is absent from its registry.
pub const RULE_CONTRACT_UNKNOWN_REFERENCE: &str = "contract.unknown-reference";
/// Rule 8: `[safe_mode]` value is neither `reference-path` nor `refuse:<code>` with registered code.
pub const RULE_CONTRACT_SAFE_MODE: &str = "contract.safe-mode";
/// Rule 9: `[crate].plane` is neither `compute` nor `decision`.
pub const RULE_CONTRACT_PLANE: &str = "contract.plane";
/// Rule 10a: an `[api.float_ok]` entry has an empty reason string.
pub const RULE_CONTRACT_FLOAT_OK: &str = "contract.float-ok";
/// Rule 10b: `D4` with evidence above `Estimated`, or `Certified`/`Proved` outside doorway crates.
pub const RULE_CONTRACT_DETERMINISM_EVIDENCE: &str = "contract.determinism-evidence";
/// Rule 11: crate physical Rust line count is >= 115% of its scope cap.
pub const RULE_CAP_OVER_115: &str = "cap.over-115";
/// Rule 12a (N34x-02): `[[gate]]` block fails schema/subset validation.
pub const RULE_CONTRACT_GATE_DECL_SCHEMA: &str = "contract.gate-decl-schema";
/// Rule 12b (N34x-02): `[[gate]]` `id`, `kill`, or `measured_by` names an unknown gate/bead/path.
pub const RULE_CONTRACT_GATE_DECL_UNKNOWN: &str = "contract.gate-decl-unknown";
/// Rule 12c (N34x-02): `[[gate]]` `id` is absent from `[crate].gates`, or a cited gate lacks a block.
pub const RULE_CONTRACT_GATE_DECL_NOT_CITED: &str = "contract.gate-decl-not-cited";
/// Rule 12d (N34x-02): duplicate `[[gate]]` `id` within one crate's `contract.toml`.
pub const RULE_CONTRACT_GATE_DECL_DUPLICATE: &str = "contract.gate-decl-duplicate";
/// Rule 12e (N34x-02): non-exact number string or `threshold_numbers` vs `criteria` mismatch.
pub const RULE_CONTRACT_GATE_DECL_NUMBER: &str = "contract.gate-decl-number";
/// Rule 12f (N34x-02): legacy `registries/gate_declarations.toml` carries active rows after switch-over.
pub const RULE_CONTRACT_GATE_DECL_STRAY_FILE: &str = "contract.gate-decl-stray-file";
/// Rule 13 (N34x-03): `registries/formats.toml` violates `schemas/registries/formats.schema.json`.
pub const RULE_FORMAT_SCHEMA: &str = "format.schema";
/// Rule 14a (N34x-03): `demos/<id>/demo.yaml` violates `schemas/demo.schema.json`.
pub const RULE_DEMO_SCHEMA: &str = "demo.schema";
/// Rule 14b (N34x-03 / N34-09): `demos/<id>/demo.yaml` fails cross-field expectation rules.
pub const RULE_DEMO_EXPECTATION_SHAPE: &str = "demo.expectation-shape";

/// Complete list of finding rule identifiers owned exclusively by `check-contracts`.
pub const OWNED_RULES: &[&str] = &[
    RULE_CONTRACT_MISSING,
    RULE_CONTRACT_MISSING_FOR_TARGET,
    RULE_CONTRACT_SECTION_MISSING,
    RULE_CONTRACT_NO_CONFORMANCE_TEST,
    RULE_CONTRACT_SCHEMA,
    RULE_CONTRACT_LAYER_MISMATCH,
    RULE_CONTRACT_FEATURES_MISMATCH,
    RULE_CONTRACT_UNKNOWN_REFERENCE,
    RULE_CONTRACT_SAFE_MODE,
    RULE_CONTRACT_PLANE,
    RULE_CONTRACT_FLOAT_OK,
    RULE_CONTRACT_DETERMINISM_EVIDENCE,
    RULE_CAP_OVER_115,
    RULE_CONTRACT_GATE_DECL_SCHEMA,
    RULE_CONTRACT_GATE_DECL_UNKNOWN,
    RULE_CONTRACT_GATE_DECL_NOT_CITED,
    RULE_CONTRACT_GATE_DECL_DUPLICATE,
    RULE_CONTRACT_GATE_DECL_NUMBER,
    RULE_CONTRACT_GATE_DECL_STRAY_FILE,
    RULE_FORMAT_SCHEMA,
    RULE_DEMO_SCHEMA,
    RULE_DEMO_EXPECTATION_SHAPE,
];

/// Ten required level-2 (`##`) sections of every `CONTRACT.md` (rule 2).
pub const REQUIRED_CONTRACT_SECTIONS: &[&str] = &[
    "Purpose",
    "Inputs",
    "Outputs",
    "Invariants",
    "Refusals",
    "Determinism class",
    "Evidence class of outputs",
    "Validity domain",
    "Oracles",
    "Known gaps",
];

/// Schema keys read by `check-contracts` (cross-checked against `schemas/contract.schema.json`).
pub const SCHEMA_TOP_KEYS: &[&str] = &[
    "crate",
    "budgets",
    "safe_mode",
    "features",
    "api",
    "bedrock_direct",
    "gate",
];
pub const SCHEMA_CRATE_KEYS: &[&str] = &[
    "name",
    "layer",
    "rank",
    "plane",
    "determinism",
    "evidence",
    "gates",
    "refusals",
];
pub const SCHEMA_BUDGETS_REQUIRED_KEYS: &[&str] = &["wall_ms", "memory_mib"];
pub const SCHEMA_SAFE_MODE_KEYS: &[&str] = &["on_budget", "on_calibration"];
pub const SCHEMA_FEATURE_KEYS: &[&str] = &[
    "tier",
    "kill",
    "pilot",
    "default",
    "dev_only",
    "traits",
    "crates",
    "consumers",
    "test_consumers",
    "first_milestone",
    "gate",
    "parent_group",
];
pub const SCHEMA_API_KEYS: &[&str] = &["float_ok"];

/// Authoritative reader key table for `crates/<crate>/contract.toml` (`N34x-03` step 3).
///
/// Cross-checked against `schemas/contract.schema.json` by `crates/xtask/tests/schema_keys.rs`.
pub const KEYS: &[KeySpec] = &[
    KeySpec {
        path: "crate",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.name",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.layer",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.rank",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.plane",
        required: true,
        owner: "N34-08",
    },
    KeySpec {
        path: "crate.determinism",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.evidence",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.gates",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "crate.refusals",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "budgets",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "budgets.wall_ms",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "budgets.memory_mib",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "safe_mode",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "safe_mode.on_budget",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "safe_mode.on_calibration",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "features",
        required: false,
        owner: "BD-002",
    },
    KeySpec {
        path: "features.*.tier",
        required: true,
        owner: "BD-002",
    },
    KeySpec {
        path: "features.*.kill",
        required: false,
        owner: "BD-002",
    },
    KeySpec {
        path: "features.*.pilot",
        required: false,
        owner: "BD-002",
    },
    KeySpec {
        path: "features.*.default",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.dev_only",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.traits",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.crates",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.consumers",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.test_consumers",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.first_milestone",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.gate",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "features.*.parent_group",
        required: false,
        owner: "N33a-11",
    },
    KeySpec {
        path: "api",
        required: false,
        owner: "N34-08",
    },
    KeySpec {
        path: "api.float_ok",
        required: false,
        owner: "N34-08",
    },
    KeySpec {
        path: "bedrock_direct",
        required: false,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.crates",
        required: true,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.adr",
        required: false,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.rules",
        required: false,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.rules.*.features_allowed",
        required: true,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.rules.*.import_rule",
        required: true,
        owner: "N33a-12",
    },
    KeySpec {
        path: "bedrock_direct.rules.*.adr",
        required: false,
        owner: "N33a-12",
    },
    KeySpec {
        path: "gate",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].id",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].role",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].claim",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].milestone_parts",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].threshold_numbers",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criterion",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria[].quantity",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria[].unit",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria[].op",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria[].value",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].criteria[].site",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].measured_by",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].fixture",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].script",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].kill",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].notes",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].form_hash",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].strata_fixture",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].bet",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].trigger",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].fallback",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decided",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].mode",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].reads",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].reread",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.outcome",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.adr",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.date",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.session",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.receipts",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.measured",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.measured[].name",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.measured[].value",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.measured[].unit",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.measured[].receipt",
        required: true,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.deferred_to",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.reason",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.exit",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.scope",
        required: false,
        owner: "N34x-02",
    },
    KeySpec {
        path: "gate[].decision.reading",
        required: false,
        owner: "N34x-02",
    },
];

/// Non-group `frob-fsim` features omitted from `contract.toml` feature-group records (N33a-11).
const FROB_FSIM_NON_GROUP_FEATURES: &[&str] =
    &["mode-inproc", "mode-remote", "conformance", "planted"];

const VALID_DETERMINISM: &[&str] = &["D0", "D1", "D2", "D3", "D4"];
const VALID_EVIDENCE: &[&str] = &["Estimated", "Tested", "Certified", "Proved"];
const TEMPLATE_CONTRACT_MD: &str = "assets/templates/CONTRACT.md";
const TEMPLATE_CONTRACT_TOML: &str = "assets/templates/contract.toml";

/// One per-crate line-count and contract-metrics record emitted in report `facts`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CrateLineFact {
    pub crate_name: String,
    pub rel_dir: String,
    pub lines: u64,
    pub generated_lines: u64,
    pub cap_kloc: Option<u16>,
    pub cap_lines: Option<u64>,
    pub trigger_lines: Option<u64>,
    pub ratio: Option<String>,
    pub status: String,
    pub float_ok_count: usize,
}

/// Non-Rust scope-cap observation emitted in report `facts` without findings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonRustLineFact {
    pub name: String,
    pub dir: String,
    pub language: String,
    pub lines: u64,
    pub cap_kloc: Option<u16>,
    pub cap_lines: Option<u64>,
}

/// Per-crate summary of `[[gate]]` declarations read through `frob_core::contract` (N34x-02).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CrateGateDeclFact {
    pub crate_name: String,
    pub total: usize,
    pub owners: Vec<String>,
    pub consumers: Vec<String>,
    pub kill_blocks: Vec<String>,
}

/// Optional flags for `check-contracts` negative-control tests (N34x-02).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CheckContractsOptions {
    /// Disable rule 3 (`contract.gate-decl-not-cited`) solely for negative-control testing.
    pub disable_gate_decl_not_cited: bool,
}

/// CLI handler plugged into the static `COMMANDS` array in `src/main.rs`.
pub fn run_command(ctx: &CheckContext) -> Result<CheckOutcome, CheckError> {
    if !ctx.extra_args.is_empty() {
        return Err(CheckError::Usage(format!(
            "check-contracts accepts no extra arguments: {}",
            ctx.extra_args.join(" ")
        )));
    }
    check_contracts(&ctx.repo_root, &ctx.roots)
}

/// Run `check-contracts` over `roots` using the compiled `CRATE_MAP` and `DOORWAY_SITES`.
pub fn check_contracts(
    repo_root: &Path,
    roots: &[WorkspaceRoot],
) -> Result<CheckOutcome, CheckError> {
    check_contracts_with_tables(repo_root, roots, CRATE_MAP, DOORWAY_SITES)
}

/// Run `check-contracts` with explicit crate map and doorway table (used by unit tests).
pub fn check_contracts_with_tables(
    repo_root: &Path,
    roots: &[WorkspaceRoot],
    crate_map: &[CrateRow],
    doorways: &[DoorwaySite],
) -> Result<CheckOutcome, CheckError> {
    check_contracts_with_options(
        repo_root,
        roots,
        crate_map,
        doorways,
        CheckContractsOptions::default(),
    )
}

/// Run `check-contracts` with explicit tables and negative-control options.
pub fn check_contracts_with_options(
    repo_root: &Path,
    roots: &[WorkspaceRoot],
    crate_map: &[CrateRow],
    doorways: &[DoorwaySite],
    options: CheckContractsOptions,
) -> Result<CheckOutcome, CheckError> {
    let mut findings: Vec<Finding> = Vec::new();
    let mut checked_workspaces: Vec<String> = Vec::new();
    let mut absent_workspaces: Vec<String> = Vec::new();
    let mut all_members: Vec<PackageMeta> = Vec::new();

    for ws in roots {
        if !ws.has_manifest() {
            if ws.kind == WorkspaceKind::Core {
                return Err(CheckError::Usage(format!(
                    "core workspace manifest not found at {}",
                    ws.manifest_path().display()
                )));
            }
            absent_workspaces.push(ws.name.clone());
            continue;
        }

        let declared = load_declared_metadata(repo_root, ws).map_err(|err| {
            if err.is_usage_error() {
                CheckError::Usage(err.to_string())
            } else {
                CheckError::Fault(err.to_string())
            }
        })?;
        checked_workspaces.push(ws.name.clone());
        // The contract of the worker is that of `frob-fsim`, whose binary it builds.
        let crates = declared.members.into_iter();
        all_members.extend(crates.filter(|pkg| !is_worker_retarget_package(ws, pkg)));
    }

    all_members.sort_by(|a, b| a.name.cmp(&b.name).then_with(|| a.rel_dir.cmp(&b.rel_dir)));
    all_members.dedup_by(|a, b| a.name == b.name && a.rel_dir == b.rel_dir);

    // Build reverse-dependency map across all discovered workspace members for Rule 1b.
    let member_names: BTreeSet<String> = all_members.iter().map(|m| m.name.clone()).collect();
    let mut dependents_of: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for pkg in &all_members {
        for dep in &pkg.dependencies {
            if dep.name != pkg.name && member_names.contains(&dep.name) {
                dependents_of
                    .entry(dep.name.clone())
                    .or_default()
                    .insert(pkg.name.clone());
            }
        }
    }

    // Load registered refusal codes and gate IDs strictly through `frob_core::registry::toml`.
    let registered_refusals = load_registered_refusals(repo_root)?;
    let registered_gates = load_registered_gates(repo_root)?;
    // Lazily populated from `.beads/issues.jsonl` only if a `[[gate]]` carrier entry is not a
    // path on disk (avoids scanning the multi-MB export on trees with no bead-key carriers).
    let mut known_bead_keys_cache: Option<Option<BTreeSet<String>>> = None;

    let canon_repo = canonical_or_clean(repo_root);
    let mut crate_facts: Vec<CrateLineFact> = Vec::with_capacity(all_members.len());
    let mut gate_decl_facts: Vec<CrateGateDeclFact> = Vec::with_capacity(all_members.len());
    let mut watch_crates: Vec<String> = Vec::new();
    let mut over_115_crates: Vec<String> = Vec::new();
    let mut total_rust_lines: u64 = 0;
    let mut total_generated_rust_lines: u64 = 0;

    for pkg in &all_members {
        let crate_dir = pkg.crate_dir();
        let contract_md_path = crate_dir.join("CONTRACT.md");
        let contract_toml_path = crate_dir.join("contract.toml");
        let conformance_rs_path = crate_dir.join("tests").join("conformance.rs");

        let contract_md_rel = join_rel(&pkg.rel_dir, "CONTRACT.md");
        let contract_toml_rel = join_rel(&pkg.rel_dir, "contract.toml");
        let conformance_rs_rel = join_rel(&pkg.rel_dir, "tests/conformance.rs");

        let has_md = contract_md_path.is_file();
        let has_toml = contract_toml_path.is_file();

        // Rule 1: `contract.missing` vs `contract.missing-for-target`.
        if !has_md || !has_toml {
            let missing_desc = match (has_md, has_toml) {
                (false, false) => "CONTRACT.md and contract.toml",
                (false, true) => "CONTRACT.md",
                (true, false) => "contract.toml",
                (true, true) => unreachable!(),
            };
            let target_rel = if !has_md {
                contract_md_rel.clone()
            } else {
                contract_toml_rel.clone()
            };
            if let Some(deps) = dependents_of.get(&pkg.name)
                && !deps.is_empty()
            {
                let dep_list: Vec<&str> = deps.iter().map(String::as_str).collect();
                findings.push(Finding {
                    rule: RULE_CONTRACT_MISSING_FOR_TARGET,
                    subject: pkg.name.clone(),
                    path: target_rel,
                    line: None,
                    message: format!(
                        "dependency target `{}` is missing {missing_desc} (depended on by: {})",
                        pkg.name,
                        dep_list.join(", ")
                    ),
                    repair: format!(
                        "create `{contract_md_rel}` from `{TEMPLATE_CONTRACT_MD}` and `{contract_toml_rel}` from `{TEMPLATE_CONTRACT_TOML}` before other crates depend on `{}`",
                        pkg.name
                    ),
                });
            } else {
                findings.push(Finding {
                    rule: RULE_CONTRACT_MISSING,
                    subject: pkg.name.clone(),
                    path: target_rel,
                    line: None,
                    message: format!("crate `{}` is missing {missing_desc}", pkg.name),
                    repair: format!(
                        "copy `{TEMPLATE_CONTRACT_MD}` to `{contract_md_rel}` and `{TEMPLATE_CONTRACT_TOML}` to `{contract_toml_rel}` and fill all required fields"
                    ),
                });
            }
        }

        // Rule 2: `CONTRACT.md` ten required level-2 sections (non-empty).
        if has_md {
            let md_text = fs::read_to_string(&contract_md_path).map_err(|e| {
                CheckError::Fault(format!(
                    "failed reading {}: {e}",
                    contract_md_path.display()
                ))
            })?;
            check_contract_md_sections(&pkg.name, &contract_md_rel, &md_text, &mut findings);
        }

        // Rule 3: `tests/conformance.rs` presence.
        if !conformance_rs_path.is_file() {
            findings.push(Finding {
                rule: RULE_CONTRACT_NO_CONFORMANCE_TEST,
                subject: pkg.name.clone(),
                path: conformance_rs_rel.clone(),
                line: None,
                message: format!("crate `{}` is missing `tests/conformance.rs`", pkg.name),
                repair: format!(
                    "add `{conformance_rs_rel}` verifying `{contract_md_rel}` and `{contract_toml_rel}` (see `{TEMPLATE_CONTRACT_MD}` and `{TEMPLATE_CONTRACT_TOML}`)"
                ),
            });
        }

        // Rules 4..=10 and 12 (N34x-02): `contract.toml` schema, layer/rank, features, registries,
        // safe_mode, plane, float_ok, determinism/evidence, and `[[gate]]` declarations.
        let mut float_ok_count = 0usize;
        let mut gate_fact = CrateGateDeclFact {
            crate_name: pkg.name.clone(),
            ..CrateGateDeclFact::default()
        };
        if has_toml {
            let toml_bytes = fs::read(&contract_toml_path).map_err(|e| {
                CheckError::Fault(format!(
                    "failed reading {}: {e}",
                    contract_toml_path.display()
                ))
            })?;
            let manifest_features = read_manifest_features(&pkg.manifest_path)?;
            let (fok, gf) = check_contract_toml(
                repo_root,
                pkg,
                &contract_toml_rel,
                &toml_bytes,
                &manifest_features,
                crate_map,
                &registered_refusals,
                &registered_gates,
                doorways,
                options,
                &mut known_bead_keys_cache,
                &mut findings,
            )?;
            float_ok_count = fok;
            gate_fact = gf;
        }
        gate_decl_facts.push(gate_fact);

        // Rule 11: exact LF line count across all `*.rs` files under crate_dir (excluding `target/`).
        let (crate_lines, generated_lines) = count_crate_rs_lines(&canon_repo, crate_dir)?;
        total_rust_lines = total_rust_lines.saturating_add(crate_lines);
        total_generated_rust_lines = total_generated_rust_lines.saturating_add(generated_lines);

        let map_row = lookup_in(crate_map, &pkg.name);
        let (cap_kloc, cap_lines, trigger_lines, ratio, status) = match map_row {
            Some(row) => {
                let cap_l = u64::from(row.cap_kloc) * 1000;
                let trig_l = (cap_l * u64::from(CAP_TRIGGER_PERCENT)) / 100;
                let ratio_str = format_ratio(crate_lines, cap_l);
                let st = if crate_lines.saturating_mul(100)
                    >= cap_l.saturating_mul(u64::from(CAP_TRIGGER_PERCENT))
                {
                    // ADR-WS-08: LoC caps are informational-only telemetry in `facts`;
                    // never push a hard-failing Finding on line count.
                    over_115_crates.push(pkg.name.clone());
                    "over-115".to_owned()
                } else if crate_lines > cap_l {
                    watch_crates.push(pkg.name.clone());
                    "watch".to_owned()
                } else if crate_lines == cap_l {
                    "at-cap".to_owned()
                } else {
                    "under-cap".to_owned()
                };
                (
                    Some(row.cap_kloc),
                    Some(cap_l),
                    Some(trig_l),
                    Some(ratio_str),
                    st,
                )
            }
            None => (None, None, None, None, "unlisted".to_owned()),
        };

        crate_facts.push(CrateLineFact {
            crate_name: pkg.name.clone(),
            rel_dir: pkg.rel_dir.clone(),
            lines: crate_lines,
            generated_lines,
            cap_kloc,
            cap_lines,
            trigger_lines,
            ratio,
            status,
            float_ok_count,
        });
    }

    // Stray-file rule (N34x-02 step 5): after switch-over, `registries/gate_declarations.toml`
    // may be absent or reduced to a header comment, never carrying active rows.
    check_stray_gate_declarations_file(repo_root, &mut findings);

    // Format registry schema check (N34x-03): when `registries/formats.toml` is present, validate
    // it strictly against `schemas/registries/formats.schema.json` and the five N34x-03 rules.
    check_formats_registry_file(repo_root, &mut findings)?;

    // Demo schema and cross-field expectation checks (N34x-03): when `demos/` exists, validate
    // every `demos/<id>/demo.yaml` strictly against `schemas/demo.schema.json`.
    check_demo_yaml_files(repo_root, &registered_refusals, &mut findings)?;

    // Non-Rust scope caps (reported in facts, no findings).
    let non_rust_facts = count_non_rust_caps(&canon_repo, repo_root)?;

    // Workspace cap totals derived directly from `crate_map` (reflects ADR-WS-04: 576 / 662).
    let ws_cap_kloc: u32 = crate_map
        .iter()
        .filter(|r| r.is_counted())
        .map(|r| u32::from(r.cap_kloc))
        .sum();
    let ws_trigger_kloc = trigger_cap_kloc(ws_cap_kloc);

    findings.sort();
    findings.dedup();
    checked_workspaces.sort();
    absent_workspaces.sort();
    watch_crates.sort();
    over_115_crates.sort();
    crate_facts.sort_by(|a, b| a.crate_name.cmp(&b.crate_name));
    gate_decl_facts.sort_by(|a, b| a.crate_name.cmp(&b.crate_name));

    let facts = build_facts(
        &crate_facts,
        &gate_decl_facts,
        &watch_crates,
        &over_115_crates,
        total_rust_lines,
        total_generated_rust_lines,
        ws_cap_kloc,
        ws_trigger_kloc,
        &non_rust_facts,
        &checked_workspaces,
        &absent_workspaces,
    );

    Ok(CheckOutcome { findings, facts })
}

/// Render a deterministic human-readable per-crate line table and workspace totals.
#[must_use]
pub fn format_line_table(
    crates: &[CrateLineFact],
    workspace_lines: u64,
    workspace_cap_kloc: u32,
    workspace_trigger_kloc: u32,
) -> String {
    let mut out = String::new();
    let _ = writeln!(out, "crates ({}):", crates.len());
    for c in crates {
        let cap_str = c
            .cap_lines
            .map_or_else(|| "none".to_owned(), |n| n.to_string());
        let ratio_str = c.ratio.as_deref().unwrap_or("n/a");
        let _ = writeln!(
            out,
            "  {}  lines={}  cap={}  ratio={}  status={}  float_ok={}",
            c.crate_name, c.lines, cap_str, ratio_str, c.status, c.float_ok_count
        );
    }
    let _ = writeln!(
        out,
        "workspace_total: lines={workspace_lines} cap_kloc={workspace_cap_kloc} trigger_kloc={workspace_trigger_kloc}"
    );
    out
}

#[allow(clippy::too_many_arguments)]
fn build_facts(
    crate_facts: &[CrateLineFact],
    gate_decl_facts: &[CrateGateDeclFact],
    watch_crates: &[String],
    over_115_crates: &[String],
    total_rust_lines: u64,
    total_generated_rust_lines: u64,
    ws_cap_kloc: u32,
    ws_trigger_kloc: u32,
    non_rust_facts: &[NonRustLineFact],
    checked_workspaces: &[String],
    absent_workspaces: &[String],
) -> BTreeMap<String, FactValue> {
    let mut facts = BTreeMap::new();

    let crate_vals: Vec<FactValue> = crate_facts
        .iter()
        .map(|c| {
            let mut obj = BTreeMap::new();
            obj.insert("crate".to_owned(), FactValue::str(c.crate_name.clone()));
            obj.insert("dir".to_owned(), FactValue::str(c.rel_dir.clone()));
            obj.insert("lines".to_owned(), fact_u64(c.lines));
            obj.insert("generated_lines".to_owned(), fact_u64(c.generated_lines));
            obj.insert(
                "cap_kloc".to_owned(),
                c.cap_kloc
                    .map_or(FactValue::Null, |k| FactValue::Int(i64::from(k))),
            );
            obj.insert(
                "cap_lines".to_owned(),
                c.cap_lines.map_or(FactValue::Null, fact_u64),
            );
            obj.insert(
                "trigger_lines".to_owned(),
                c.trigger_lines.map_or(FactValue::Null, fact_u64),
            );
            obj.insert(
                "ratio".to_owned(),
                c.ratio
                    .as_ref()
                    .map_or(FactValue::Null, |r| FactValue::str(r.clone())),
            );
            obj.insert("status".to_owned(), FactValue::str(c.status.clone()));
            obj.insert(
                "float_ok_count".to_owned(),
                FactValue::int_usize(c.float_ok_count),
            );
            FactValue::Object(obj)
        })
        .collect();

    let non_rust_vals: Vec<FactValue> = non_rust_facts
        .iter()
        .map(|n| {
            let mut obj = BTreeMap::new();
            obj.insert("name".to_owned(), FactValue::str(n.name.clone()));
            obj.insert("dir".to_owned(), FactValue::str(n.dir.clone()));
            obj.insert("language".to_owned(), FactValue::str(n.language.clone()));
            obj.insert("lines".to_owned(), fact_u64(n.lines));
            obj.insert(
                "cap_kloc".to_owned(),
                n.cap_kloc
                    .map_or(FactValue::Null, |k| FactValue::Int(i64::from(k))),
            );
            obj.insert(
                "cap_lines".to_owned(),
                n.cap_lines.map_or(FactValue::Null, fact_u64),
            );
            FactValue::Object(obj)
        })
        .collect();

    let ws_cap_lines = u64::from(ws_cap_kloc) * 1000;
    let ws_trigger_lines = (ws_cap_lines * u64::from(CAP_TRIGGER_PERCENT)) / 100;
    let mut ws_total = BTreeMap::new();
    ws_total.insert("lines".to_owned(), fact_u64(total_rust_lines));
    ws_total.insert(
        "generated_rust_lines".to_owned(),
        fact_u64(total_generated_rust_lines),
    );
    ws_total.insert(
        "cap_kloc".to_owned(),
        FactValue::Int(i64::from(ws_cap_kloc)),
    );
    ws_total.insert("cap_lines".to_owned(), fact_u64(ws_cap_lines));
    ws_total.insert(
        "trigger_kloc".to_owned(),
        FactValue::Int(i64::from(ws_trigger_kloc)),
    );
    ws_total.insert("trigger_lines".to_owned(), fact_u64(ws_trigger_lines));
    ws_total.insert(
        "ratio".to_owned(),
        if ws_cap_lines > 0 {
            FactValue::str(format_ratio(total_rust_lines, ws_cap_lines))
        } else {
            FactValue::Null
        },
    );

    facts.insert(
        "cap_enforcement".to_owned(),
        FactValue::str("informational-only (ADR-WS-08)"),
    );
    facts.insert("crates".to_owned(), FactValue::Array(crate_vals));
    // UBR-01 / ADR-WS-08: per-crate LoC telemetry keyed by crate name. Advisory only: an
    // `advisory_over_115 = true` row never produces a Finding.
    let loc_telemetry: BTreeMap<String, FactValue> = crate_facts
        .iter()
        .map(|c| {
            let mut obj = BTreeMap::new();
            obj.insert("lines".to_owned(), fact_u64(c.lines));
            obj.insert(
                "cap_kloc".to_owned(),
                c.cap_kloc
                    .map_or(FactValue::Null, |k| FactValue::Int(i64::from(k))),
            );
            obj.insert(
                "ratio_pct".to_owned(),
                c.cap_lines
                    .filter(|&cap| cap > 0)
                    .map_or(FactValue::Null, |cap| {
                        fact_u64(c.lines.saturating_mul(100) / cap)
                    }),
            );
            obj.insert(
                "advisory_over_115".to_owned(),
                FactValue::Bool(c.status == "over-115"),
            );
            (c.crate_name.clone(), FactValue::Object(obj))
        })
        .collect();
    facts.insert("loc_telemetry".to_owned(), FactValue::Object(loc_telemetry));
    let mut gate_decl_map: BTreeMap<String, FactValue> = BTreeMap::new();
    let mut gate_decl_total: usize = 0;
    for gf in gate_decl_facts {
        gate_decl_total = gate_decl_total.saturating_add(gf.total);
        let mut obj = BTreeMap::new();
        obj.insert("total".to_owned(), FactValue::int_usize(gf.total));
        obj.insert(
            "owners".to_owned(),
            FactValue::str_array(gf.owners.iter().cloned()),
        );
        obj.insert(
            "consumers".to_owned(),
            FactValue::str_array(gf.consumers.iter().cloned()),
        );
        obj.insert(
            "kill_blocks".to_owned(),
            FactValue::str_array(gf.kill_blocks.iter().cloned()),
        );
        gate_decl_map.insert(gf.crate_name.clone(), FactValue::Object(obj));
    }
    facts.insert(
        "gate_declarations".to_owned(),
        FactValue::Object(gate_decl_map),
    );
    facts.insert(
        "gate_declarations_total".to_owned(),
        FactValue::int_usize(gate_decl_total),
    );
    facts.insert(
        "generated_rust_lines".to_owned(),
        fact_u64(total_generated_rust_lines),
    );
    facts.insert("non_rust_caps".to_owned(), FactValue::Array(non_rust_vals));
    facts.insert(
        "over_115".to_owned(),
        FactValue::str_array(over_115_crates.iter().cloned()),
    );
    facts.insert(
        "watch".to_owned(),
        FactValue::str_array(watch_crates.iter().cloned()),
    );
    facts.insert("workspace_total".to_owned(), FactValue::Object(ws_total));
    facts.insert(
        "workspaces_absent".to_owned(),
        FactValue::str_array(absent_workspaces.iter().cloned()),
    );
    facts.insert(
        "workspaces_checked".to_owned(),
        FactValue::str_array(checked_workspaces.iter().cloned()),
    );
    facts
}

fn fact_u64(n: u64) -> FactValue {
    FactValue::Int(i64::try_from(n).unwrap_or(i64::MAX))
}

fn format_ratio(lines: u64, cap_lines: u64) -> String {
    if cap_lines == 0 {
        return "0.000".to_owned();
    }
    let scaled = lines.saturating_mul(1000) / cap_lines;
    let whole = scaled / 1000;
    let frac = scaled % 1000;
    format!("{whole}.{frac:03}")
}

fn join_rel(rel_dir: &str, child: &str) -> String {
    if rel_dir.is_empty() {
        child.to_owned()
    } else {
        format!("{rel_dir}/{child}")
    }
}

// ============================================================================
// Registry loaders (strictly via frob_core::registry::toml)
// ============================================================================

fn load_registered_refusals(repo_root: &Path) -> Result<BTreeSet<String>, CheckError> {
    let path = repo_root.join("registries").join("refusals.toml");
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let bytes = fs::read(&path)
        .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", path.display())))?;
    let root = toml::parse(&bytes)
        .map_err(|e| CheckError::Fault(format!("failed parsing registries/refusals.toml: {e}")))?;
    let mut codes = BTreeSet::new();
    if let Some(items) = root.get("refusal").and_then(Value::as_array) {
        for item in items {
            if let Some(tbl) = item.value.as_table()
                && let Some(code) = tbl.get("code").and_then(Value::as_str)
            {
                codes.insert(code.to_owned());
            }
        }
    }
    Ok(codes)
}

fn load_registered_gates(repo_root: &Path) -> Result<BTreeSet<String>, CheckError> {
    let path = repo_root.join("registries").join("gates.toml");
    if !path.is_file() {
        return Ok(BTreeSet::new());
    }
    let bytes = fs::read(&path)
        .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", path.display())))?;
    let root = toml::parse(&bytes)
        .map_err(|e| CheckError::Fault(format!("failed parsing registries/gates.toml: {e}")))?;
    let mut gates = BTreeSet::new();
    if let Some(items) = root.get("gate").and_then(Value::as_array) {
        for item in items {
            if let Some(tbl) = item.value.as_table()
                && let Some(id) = tbl.get("id").and_then(Value::as_str)
            {
                gates.insert(id.to_owned());
            }
        }
    }
    Ok(gates)
}

// ============================================================================
// Rule 12 (N34x-02): `[[gate]]` declaration blocks via `frob_core::contract`
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn check_gate_declarations(
    repo_root: &Path,
    crate_name: &str,
    rel_path: &str,
    src: &str,
    cited_gates: &[(String, u32)],
    registered_gates: &BTreeSet<String>,
    options: CheckContractsOptions,
    known_bead_keys_cache: &mut Option<Option<BTreeSet<String>>>,
    findings: &mut Vec<Finding>,
) -> Result<CrateGateDeclFact, CheckError> {
    // Single shared parser (AC4): xtask never parses `[[gate]]` fields directly.
    let (decls, errs) = read_gate_decls_str_all(src, rel_path);

    let mut attempted_block_ids: BTreeSet<String> = BTreeSet::new();
    for err in errs {
        if let Some(ref gid) = err.gate_id {
            attempted_block_ids.insert(gid.clone());
        }
        let (rule, repair) = match err.kind {
            GateDeclErrorKind::InvalidNumber | GateDeclErrorKind::CriteriaMismatch => (
                RULE_CONTRACT_GATE_DECL_NUMBER,
                format!(
                    "use exact decimal or rational strings and keep `[[gate]]` numeric thresholds consistent in `{rel_path}`"
                ),
            ),
            GateDeclErrorKind::Syntax | GateDeclErrorKind::Schema | GateDeclErrorKind::Io => (
                RULE_CONTRACT_GATE_DECL_SCHEMA,
                format!(
                    "fix `[[gate]]` block schema in `{rel_path}` to match `schemas/contract.schema.json`"
                ),
            ),
        };
        findings.push(Finding {
            rule,
            subject: crate_name.to_owned(),
            path: rel_path.to_owned(),
            line: Some(err.line),
            message: format!("`[[gate]]` declaration error in `{crate_name}`: {err}"),
            repair,
        });
    }

    let mut seen_ids: BTreeMap<String, u32> = BTreeMap::new();
    let mut owners: Vec<String> = Vec::new();
    let mut consumers: Vec<String> = Vec::new();
    let mut kill_blocks: Vec<String> = Vec::new();

    for decl in &decls {
        attempted_block_ids.insert(decl.id.clone());

        // Rule 12d (`contract.gate-decl-duplicate`): one block per gate ID per crate.
        if let Some(&first_line) = seen_ids.get(&decl.id) {
            findings.push(Finding {
                rule: RULE_CONTRACT_GATE_DECL_DUPLICATE,
                subject: crate_name.to_owned(),
                path: rel_path.to_owned(),
                line: Some(decl.line),
                message: format!(
                    "duplicate `[[gate]]` declaration for `{}` in `{crate_name}` (first declared at line {first_line})",
                    decl.id
                ),
                repair: format!(
                    "merge or remove the duplicate `[[gate]]` block for `{}` in `{rel_path}`",
                    decl.id
                ),
            });
        } else {
            seen_ids.insert(decl.id.clone(), decl.line);
        }

        // Rule 12b (`contract.gate-decl-unknown`): `id`, linked kill gate, and carrier entries.
        if !registered_gates.contains(&decl.id) {
            findings.push(Finding {
                rule: RULE_CONTRACT_GATE_DECL_UNKNOWN,
                subject: crate_name.to_owned(),
                path: rel_path.to_owned(),
                line: Some(decl.line),
                message: format!(
                    "`[[gate]]` declaration `{}` in `{crate_name}` is absent from `registries/gates.toml`",
                    decl.id
                ),
                repair: format!(
                    "register `{}` in `registries/gates.toml` or correct the `[[gate]]` block in `{rel_path}`",
                    decl.id
                ),
            });
        }
        if let Some(ref kill_id) = decl.chapter.kill
            && !registered_gates.contains(kill_id)
        {
            findings.push(Finding {
                rule: RULE_CONTRACT_GATE_DECL_UNKNOWN,
                subject: crate_name.to_owned(),
                path: rel_path.to_owned(),
                line: decl.chapter.kill_line.or(Some(decl.line)),
                message: format!(
                    "`[[gate]]` declaration `{}` in `{crate_name}` references unknown kill gate `{kill_id}`",
                    decl.id
                ),
                repair: format!(
                    "register `{kill_id}` in `registries/gates.toml` or fix the kill gate reference in `{rel_path}`"
                ),
            });
        }
        for (idx, carrier) in decl.chapter.measured_by.iter().enumerate() {
            if repo_root.join(carrier).exists() {
                continue;
            }
            let entry_line = decl
                .chapter
                .measured_by_lines
                .get(idx)
                .copied()
                .unwrap_or(decl.line);
            if known_bead_keys_cache.is_none() {
                *known_bead_keys_cache = Some(load_known_bead_keys(repo_root)?);
            }
            let unknown = match known_bead_keys_cache.as_ref().and_then(|o| o.as_ref()) {
                Some(keys) => !keys.contains(carrier),
                None => carrier.contains('/') || carrier.contains('.'),
            };
            if unknown {
                findings.push(Finding {
                    rule: RULE_CONTRACT_GATE_DECL_UNKNOWN,
                    subject: crate_name.to_owned(),
                    path: rel_path.to_owned(),
                    line: Some(entry_line),
                    message: format!(
                        "`[[gate]]` declaration `{}` in `{crate_name}` names unknown carrier `{carrier}` (neither an existing path nor a bead key in `.beads/issues.jsonl`)",
                        decl.id
                    ),
                    repair: format!(
                        "point `{}` carrier entry to an existing repository path or registered bead key in `{rel_path}`",
                        decl.id
                    ),
                });
            }
        }

        match decl.role {
            GateRole::Owner => owners.push(decl.id.clone()),
            GateRole::Consumer => consumers.push(decl.id.clone()),
        }
        if decl.is_kill_block() {
            kill_blocks.push(decl.id.clone());
        }
    }

    // Rule 12c (`contract.gate-decl-not-cited`): bijection between `[crate].gates` and `[[gate]]`.
    if !options.disable_gate_decl_not_cited {
        let cited_set: BTreeSet<&str> = cited_gates.iter().map(|(id, _)| id.as_str()).collect();
        for decl in &decls {
            if !cited_set.contains(decl.id.as_str()) {
                findings.push(Finding {
                    rule: RULE_CONTRACT_GATE_DECL_NOT_CITED,
                    subject: crate_name.to_owned(),
                    path: rel_path.to_owned(),
                    line: Some(decl.line),
                    message: format!(
                        "`[[gate]]` block `{}` in `{crate_name}` is absent from `[crate].gates`",
                        decl.id
                    ),
                    repair: format!(
                        "add `{}` to `[crate].gates` in `{rel_path}` or remove the `[[gate]]` block",
                        decl.id
                    ),
                });
            }
        }
        let mut checked_cited: BTreeSet<&str> = BTreeSet::new();
        for (cited_id, cited_line) in cited_gates {
            if !checked_cited.insert(cited_id.as_str()) {
                continue;
            }
            if registered_gates.contains(cited_id)
                && !attempted_block_ids.contains(cited_id.as_str())
            {
                findings.push(Finding {
                    rule: RULE_CONTRACT_GATE_DECL_NOT_CITED,
                    subject: crate_name.to_owned(),
                    path: rel_path.to_owned(),
                    line: Some(*cited_line),
                    message: format!(
                        "gate `{cited_id}` cited in `[crate].gates` of `{crate_name}` has no `[[gate]]` declaration block"
                    ),
                    repair: format!(
                        "add a `[[gate]]` block for `{cited_id}` to `{rel_path}` or remove it from `[crate].gates`"
                    ),
                });
            }
        }
    }

    owners.sort();
    consumers.sort();
    kill_blocks.sort();

    Ok(CrateGateDeclFact {
        crate_name: crate_name.to_owned(),
        total: decls.len(),
        owners,
        consumers,
        kill_blocks,
    })
}

fn check_stray_gate_declarations_file(repo_root: &Path, findings: &mut Vec<Finding>) {
    let rel_path = "registries/gate_declarations.toml";
    let path = repo_root.join("registries").join("gate_declarations.toml");
    if !path.is_file() {
        return;
    }
    match read_gate_decls(&path) {
        Ok(decls) if decls.is_empty() => {}
        Ok(decls) => {
            for decl in decls {
                findings.push(Finding {
                    rule: RULE_CONTRACT_GATE_DECL_STRAY_FILE,
                    subject: "registries".to_owned(),
                    path: rel_path.to_owned(),
                    line: Some(decl.line),
                    message: format!(
                        "stray `[[gate]]` row `{}` found in legacy `{rel_path}`; gate declarations live in crate `contract.toml` files",
                        decl.id
                    ),
                    repair: format!(
                        "move `{}` into its owning or consuming crate's `contract.toml` and reduce `{rel_path}` to a header comment",
                        decl.id
                    ),
                });
            }
        }
        Err(err) => {
            findings.push(Finding {
                rule: RULE_CONTRACT_GATE_DECL_STRAY_FILE,
                subject: "registries".to_owned(),
                path: rel_path.to_owned(),
                line: Some(err.line),
                message: format!(
                    "stray active content in legacy `{rel_path}` ({err}); gate declarations live in crate `contract.toml` files"
                ),
                repair: format!(
                    "reduce `{rel_path}` to a comment-only header pointing at crate `contract.toml` files"
                ),
            });
        }
    }
}

fn extract_line_from_message(msg: &str) -> Option<u32> {
    if let Some(rest) = msg.strip_prefix("line ") {
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    if let Some(idx) = msg.find("line ") {
        let rest = &msg[idx + 5..];
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if let Ok(n) = digits.parse::<u32>() {
            return Some(n);
        }
    }
    let digits: String = msg.chars().take_while(|c| c.is_ascii_digit()).collect();
    if !digits.is_empty() && msg[digits.len()..].starts_with(':') {
        return digits.parse::<u32>().ok();
    }
    None
}

fn check_formats_registry_file(
    repo_root: &Path,
    findings: &mut Vec<Finding>,
) -> Result<(), CheckError> {
    let rel_path = "registries/formats.toml";
    let path = repo_root.join("registries").join("formats.toml");
    if !path.is_file() {
        return Ok(());
    }
    let bytes = fs::read(&path)
        .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", path.display())))?;
    if let Err(err) = parse_formats_toml_strict(&bytes) {
        findings.push(Finding {
            rule: RULE_FORMAT_SCHEMA,
            subject: "formats".to_owned(),
            path: rel_path.to_owned(),
            line: extract_line_from_message(&err.message),
            message: err.to_string(),
            repair: "update `registries/formats.toml` to conform to `schemas/registries/formats.schema.json` and the N34x-03 format-row rules".to_owned(),
        });
    }
    Ok(())
}

fn check_demo_yaml_files(
    repo_root: &Path,
    registered_refusals: &BTreeSet<String>,
    findings: &mut Vec<Finding>,
) -> Result<(), CheckError> {
    let demos_dir = repo_root.join("demos");
    if !demos_dir.is_dir() {
        return Ok(());
    }

    let gates_opt = {
        let gates_path = repo_root.join("registries").join("gates.toml");
        if gates_path.is_file() {
            let bytes = fs::read(&gates_path).map_err(|e| {
                CheckError::Fault(format!("failed reading {}: {e}", gates_path.display()))
            })?;
            parse_gates_toml(&bytes).ok()
        } else {
            None
        }
    };
    let refusals_opt = (!registered_refusals.is_empty()).then_some(registered_refusals);

    let mut entries: Vec<PathBuf> = Vec::new();
    for entry in fs::read_dir(&demos_dir)
        .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", demos_dir.display())))?
    {
        let entry = entry.map_err(|e| {
            CheckError::Fault(format!("failed iterating {}: {e}", demos_dir.display()))
        })?;
        let candidate = entry.path().join("demo.yaml");
        if candidate.is_file() {
            entries.push(candidate);
        }
    }
    entries.sort();

    for demo_path in entries {
        let demo_dir_name = demo_path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap_or("unknown");
        let rel_path = format!("demos/{demo_dir_name}/demo.yaml");
        let text = fs::read_to_string(&demo_path).map_err(|e| {
            CheckError::Fault(format!("failed reading {}: {e}", demo_path.display()))
        })?;
        match validate_demo_yaml_with_line(&text, gates_opt.as_ref()) {
            Ok(doc) => {
                if let Err(err) = validate_demo_cross_fields(&doc, refusals_opt) {
                    findings.push(Finding {
                        rule: RULE_DEMO_EXPECTATION_SHAPE,
                        subject: demo_dir_name.to_owned(),
                        path: rel_path,
                        line: None,
                        message: err.to_string(),
                        repair: "fix command expectation maps in `demo.yaml` so every key is listed in `commands`, exit-3 commands pair with `expect_refusal`, and non-exit-3 commands choose exactly one of `checksums` or `compare`".to_owned(),
                    });
                }
            }
            Err(err) => {
                findings.push(Finding {
                    rule: RULE_DEMO_SCHEMA,
                    subject: demo_dir_name.to_owned(),
                    path: rel_path,
                    line: err.line,
                    message: err.message,
                    repair: "update `demo.yaml` to conform to `schemas/demo.schema.json` (unknown keys and invalid shapes are refused)".to_owned(),
                });
            }
        }
    }
    Ok(())
}

/// Extract bead keys (`external_ref` and `[KEY]` title prefixes) from `.beads/issues.jsonl`
/// when present, without pulling in any JSON crate.
fn load_known_bead_keys(repo_root: &Path) -> Result<Option<BTreeSet<String>>, CheckError> {
    let path = repo_root.join(".beads").join("issues.jsonl");
    if !path.is_file() {
        return Ok(None);
    }
    let file = fs::File::open(&path)
        .map_err(|e| CheckError::Fault(format!("failed opening {}: {e}", path.display())))?;
    let mut reader = BufReader::with_capacity(64 * 1024, file);
    let mut buf = Vec::with_capacity(4096);
    let mut keys = BTreeSet::new();

    loop {
        buf.clear();
        let n = reader
            .read_until(b'\n', &mut buf)
            .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", path.display())))?;
        if n == 0 {
            break;
        }
        // Fast path: check prefix first (`"id"` and `"title":"[<KEY>]` usually live in the
        // opening ~320 bytes), and scan the full line for any field not yet found (in real
        // `.beads/issues.jsonl` lines `"external_ref"` follows `"description"` past byte 320).
        let prefix_len = buf.len().min(320);
        let prefix = std::str::from_utf8(&buf[..prefix_len]).unwrap_or("");
        let found_bracket = extract_bracket_key(prefix, &mut keys);
        let found_ext = extract_json_str_field(prefix, "\"external_ref\":\"", &mut keys);
        let found_id = extract_json_str_field(prefix, "\"id\":\"", &mut keys);

        if buf.len() > prefix_len
            && (!found_bracket || !found_ext || !found_id)
            && let Ok(full) = std::str::from_utf8(&buf)
        {
            if !found_bracket {
                extract_bracket_key(full, &mut keys);
            }
            if !found_ext {
                extract_json_str_field(full, "\"external_ref\":\"", &mut keys);
            }
            if !found_id {
                extract_json_str_field(full, "\"id\":\"", &mut keys);
            }
        }
    }

    Ok(Some(keys))
}

fn extract_bracket_key(haystack: &str, keys: &mut BTreeSet<String>) -> bool {
    let Some(idx) = haystack.find("\"title\":\"[") else {
        return false;
    };
    let rest = &haystack[idx + "\"title\":\"[".len()..];
    if let Some(end) = rest.find(']') {
        let key = rest[..end].trim();
        if !key.is_empty() && !key.contains('"') {
            keys.insert(key.to_owned());
            return true;
        }
    }
    false
}

fn extract_json_str_field(haystack: &str, needle: &str, keys: &mut BTreeSet<String>) -> bool {
    let Some(idx) = haystack.find(needle) else {
        return false;
    };
    let rest = &haystack[idx + needle.len()..];
    if let Some(end) = rest.find('"') {
        let val = rest[..end].trim();
        if !val.is_empty() {
            keys.insert(val.to_owned());
            return true;
        }
    }
    false
}

// ============================================================================
// Rule 2: CONTRACT.md ten level-2 sections
// ============================================================================

#[derive(Debug, Clone)]
struct MdSection {
    heading_line: u32,
    body: String,
}

fn check_contract_md_sections(
    crate_name: &str,
    rel_path: &str,
    text: &str,
    findings: &mut Vec<Finding>,
) {
    let sections = parse_level2_sections(text);

    for &required in REQUIRED_CONTRACT_SECTIONS {
        let key = normalize_contract_heading(required);
        match sections.get(&key) {
            None => {
                findings.push(Finding {
                    rule: RULE_CONTRACT_SECTION_MISSING,
                    subject: crate_name.to_owned(),
                    path: rel_path.to_owned(),
                    line: None,
                    message: format!(
                        "`{rel_path}` is missing required level-2 section `## {required}`"
                    ),
                    repair: format!(
                        "add a non-empty `## {required}` section to `{rel_path}` (see `{TEMPLATE_CONTRACT_MD}`)"
                    ),
                });
            }
            Some(sec) if strip_html_comments(&sec.body).trim().is_empty() => {
                findings.push(Finding {
                    rule: RULE_CONTRACT_SECTION_MISSING,
                    subject: crate_name.to_owned(),
                    path: rel_path.to_owned(),
                    line: Some(sec.heading_line),
                    message: format!(
                        "`{rel_path}` has an empty `## {required}` section"
                    ),
                    repair: format!(
                        "fill the `## {required}` section in `{rel_path}` (see `{TEMPLATE_CONTRACT_MD}`)"
                    ),
                });
            }
            Some(_) => {}
        }
    }
}

fn parse_level2_sections(text: &str) -> BTreeMap<String, MdSection> {
    let mut sections: BTreeMap<String, MdSection> = BTreeMap::new();
    let mut active: Option<(String, u32, String)> = None;
    let mut in_fence: Option<char> = None;

    for (idx, raw_line) in text.lines().enumerate() {
        let line_no = u32::try_from(idx + 1).unwrap_or(u32::MAX);
        let trimmed = raw_line.trim_start();

        if let Some(fence_ch) = in_fence {
            if is_fence_close(trimmed, fence_ch) {
                in_fence = None;
            }
            if let Some((_, _, ref mut body)) = active {
                body.push_str(raw_line);
                body.push('\n');
            }
            continue;
        }
        if let Some(fence_ch) = detect_fence_open(trimmed) {
            in_fence = Some(fence_ch);
            if let Some((_, _, ref mut body)) = active {
                body.push_str(raw_line);
                body.push('\n');
            }
            continue;
        }

        if let Some((level, title)) = parse_atx_heading(trimmed) {
            if level <= 2 {
                if let Some((key, heading_line, body)) = active.take() {
                    sections
                        .entry(key)
                        .or_insert(MdSection { heading_line, body });
                }
                if level == 2 {
                    let norm = normalize_contract_heading(title);
                    active = Some((norm, line_no, String::new()));
                }
                continue;
            }
            // Level 3+ subheading stays part of the active level-2 section's body.
            if let Some((_, _, ref mut body)) = active {
                body.push_str(raw_line);
                body.push('\n');
            }
            continue;
        }

        if let Some((_, _, ref mut body)) = active {
            body.push_str(raw_line);
            body.push('\n');
        }
    }

    if let Some((key, heading_line, body)) = active {
        sections
            .entry(key)
            .or_insert(MdSection { heading_line, body });
    }

    sections
}

fn detect_fence_open(trimmed: &str) -> Option<char> {
    if trimmed.starts_with("```") {
        Some('`')
    } else if trimmed.starts_with("~~~") {
        Some('~')
    } else {
        None
    }
}

fn is_fence_close(trimmed: &str, ch: char) -> bool {
    let count = trimmed.chars().take_while(|&c| c == ch).count();
    count >= 3 && trimmed[count..].trim().is_empty()
}

fn parse_atx_heading(trimmed: &str) -> Option<(usize, &str)> {
    let level = trimmed.bytes().take_while(|&b| b == b'#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &trimmed[level..];
    if !rest.is_empty() && !rest.starts_with(' ') && !rest.starts_with('\t') {
        return None;
    }
    let title = rest.trim().trim_end_matches('#').trim();
    if title.is_empty() {
        return None;
    }
    Some((level, title))
}

fn normalize_contract_heading(raw: &str) -> String {
    let trimmed = raw.trim();
    // Accept optional leading section numbering (e.g. `1. Purpose` in frob-cert / frob-conformance)
    // alongside unnumbered headings (`Purpose`).
    let unnumbered = match trimmed.find(". ") {
        Some(idx) if idx > 0 && trimmed[..idx].bytes().all(|b| b.is_ascii_digit()) => {
            trimmed[idx + 2..].trim()
        }
        _ => trimmed,
    };
    unnumbered
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_ascii_lowercase()
}

fn strip_html_comments(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        let after = &rest[start + 4..];
        if let Some(end) = after.find("-->") {
            rest = &after[end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

// ============================================================================
// Rules 4..=10: contract.toml schema, layer/rank, features, refs, safe_mode, plane, float_ok, det/ev
// ============================================================================

#[allow(clippy::too_many_arguments)]
fn check_contract_toml(
    repo_root: &Path,
    pkg: &PackageMeta,
    rel_path: &str,
    bytes: &[u8],
    manifest_features: &BTreeSet<String>,
    crate_map: &[CrateRow],
    registered_refusals: &BTreeSet<String>,
    registered_gates: &BTreeSet<String>,
    doorways: &[DoorwaySite],
    options: CheckContractsOptions,
    known_bead_keys_cache: &mut Option<Option<BTreeSet<String>>>,
    findings: &mut Vec<Finding>,
) -> Result<(usize, CrateGateDeclFact), CheckError> {
    let empty_fact = || CrateGateDeclFact {
        crate_name: pkg.name.clone(),
        ..CrateGateDeclFact::default()
    };
    let root = match toml::parse(bytes) {
        Ok(tbl) => tbl,
        Err(err) => {
            findings.push(Finding {
                rule: RULE_CONTRACT_SCHEMA,
                subject: pkg.name.clone(),
                path: rel_path.to_owned(),
                line: Some(err.line),
                message: format!("invalid TOML in `{rel_path}`: {err}"),
                repair: format!(
                    "fix TOML syntax/subset errors in `{rel_path}` (see `{TEMPLATE_CONTRACT_TOML}`)"
                ),
            });
            return Ok((0, empty_fact()));
        }
    };

    let mut top = Fields::new(root, rel_path);
    let crate_tbl = take_required_table(&mut top, "crate", &pkg.name, rel_path, findings);
    let budgets_tbl = take_required_table(&mut top, "budgets", &pkg.name, rel_path, findings);
    let safe_mode_tbl = take_required_table(&mut top, "safe_mode", &pkg.name, rel_path, findings);
    let features_tbl = take_optional_table(&mut top, "features", &pkg.name, rel_path, findings);
    let api_tbl = take_optional_table(&mut top, "api", &pkg.name, rel_path, findings);
    let bedrock_tbl =
        take_optional_table(&mut top, "bedrock_direct", &pkg.name, rel_path, findings);
    // Acknowledge optional `[[gate]]` array here; the single shared parser
    // `frob_core::contract::read_gate_decls_str_all` owns all validation of its contents (N34x-02).
    let _ = top.take("gate");
    if let Err(err) = top.finish() {
        push_schema_err(
            &pkg.name,
            rel_path,
            Some(err.line),
            err.to_string(),
            findings,
        );
    }

    // Validate `[crate]` section (Rules 4, 5, 7, 9, 10b) and capture cited gate IDs for Rule 12c.
    let cited_gates = if let Some(tbl) = crate_tbl {
        check_crate_section(
            pkg,
            rel_path,
            tbl,
            crate_map,
            registered_refusals,
            registered_gates,
            doorways,
            findings,
        )
    } else {
        Vec::new()
    };

    // Validate `[budgets]` section (Rule 4).
    if let Some(tbl) = budgets_tbl {
        check_budgets_section(&pkg.name, rel_path, &tbl, findings);
    }

    // Validate `[safe_mode]` section (Rules 4 and 8).
    if let Some(tbl) = safe_mode_tbl {
        check_safe_mode_section(&pkg.name, rel_path, tbl, registered_refusals, findings);
    }

    // Validate `[features]` section (Rules 4, 6, 7).
    check_features_section(
        &pkg.name,
        rel_path,
        features_tbl,
        manifest_features,
        registered_gates,
        findings,
    );

    // Validate `[api]` / `[api.float_ok]` section (Rules 4 and 10a).
    let mut float_ok_count = 0usize;
    if let Some(tbl) = api_tbl {
        float_ok_count = check_api_section(&pkg.name, rel_path, tbl, findings);
    }

    // Validate optional `[bedrock_direct]` table (N33a-12).
    if let Some(tbl) = bedrock_tbl {
        check_bedrock_direct_section(&pkg.name, rel_path, tbl, findings);
    }

    // Validate `[[gate]]` declaration blocks strictly via `frob_core::contract` (N34x-02).
    let src = std::str::from_utf8(bytes)
        .map_err(|e| CheckError::Fault(format!("non-UTF-8 bytes in `{rel_path}`: {e}")))?;
    let gate_fact = check_gate_declarations(
        repo_root,
        &pkg.name,
        rel_path,
        src,
        &cited_gates,
        registered_gates,
        options,
        known_bead_keys_cache,
        findings,
    )?;

    Ok((float_ok_count, gate_fact))
}

#[allow(clippy::too_many_arguments)]
fn check_crate_section(
    pkg: &PackageMeta,
    rel_path: &str,
    tbl: Table,
    crate_map: &[CrateRow],
    registered_refusals: &BTreeSet<String>,
    registered_gates: &BTreeSet<String>,
    doorways: &[DoorwaySite],
    findings: &mut Vec<Finding>,
) -> Vec<(String, u32)> {
    let mut cited_gates: Vec<(String, u32)> = Vec::new();
    let mut cf = Fields::new(tbl, "[crate]");

    let name_opt = take_required_str(&mut cf, "name", &pkg.name, rel_path, findings);
    let layer_sp = cf.take("layer");
    let rank_opt = take_required_int(&mut cf, "rank", &pkg.name, rel_path, findings);
    let plane_opt = take_required_str(&mut cf, "plane", &pkg.name, rel_path, findings);
    let det_opt = take_required_str(&mut cf, "determinism", &pkg.name, rel_path, findings);
    let ev_opt = take_required_str(&mut cf, "evidence", &pkg.name, rel_path, findings);
    let gates_opt = take_required_array(&mut cf, "gates", &pkg.name, rel_path, findings);
    let refs_opt = take_required_array(&mut cf, "refusals", &pkg.name, rel_path, findings);

    if let Err(err) = cf.finish() {
        push_schema_err(
            &pkg.name,
            rel_path,
            Some(err.line),
            err.to_string(),
            findings,
        );
    }

    if let Some((name, line)) = name_opt {
        if name.trim().is_empty() {
            push_schema_err(
                &pkg.name,
                rel_path,
                Some(line),
                "`[crate].name` must not be empty".to_owned(),
                findings,
            );
        } else if name != pkg.name {
            push_schema_err(
                &pkg.name,
                rel_path,
                Some(line),
                format!(
                    "`[crate].name` is `{name}`, expected package name `{}`",
                    pkg.name
                ),
                findings,
            );
        }
    }

    // Parse `layer` (integer 0..=7 or `"annex"`).
    let parsed_layer: Option<(Layer, u32)> = match layer_sp {
        None => {
            push_schema_err(
                &pkg.name,
                rel_path,
                None,
                "missing required key `layer` in `[crate]`".to_owned(),
                findings,
            );
            None
        }
        Some(sp) => match &sp.value {
            Value::Int(n) if (0..=7).contains(n) => {
                Some((Layer::Core(u8::try_from(*n).unwrap_or(0)), sp.line))
            }
            Value::Str(s) if s == "annex" => Some((Layer::Annex, sp.line)),
            other => {
                push_schema_err(
                    &pkg.name,
                    rel_path,
                    Some(sp.line),
                    format!(
                        "`[crate].layer` must be integer 0..=7 or `\"annex\"`, found {}",
                        other.type_name()
                    ),
                    findings,
                );
                None
            }
        },
    };

    let parsed_rank: Option<(u8, u32)> = match rank_opt {
        Some((r, line)) if r >= 0 && r <= i64::from(u8::MAX) => {
            Some((u8::try_from(r).unwrap_or(0), line))
        }
        Some((r, line)) => {
            push_schema_err(
                &pkg.name,
                rel_path,
                Some(line),
                format!("`[crate].rank` ({r}) must be a non-negative integer in 0..=255"),
                findings,
            );
            None
        }
        None => None,
    };

    // Rule 5: compare `layer` and `rank` against `CRATE_MAP` ONLY (manifest is `check-layers`).
    if let Some(row) = lookup_in(crate_map, &pkg.name) {
        if let Some((layer, line)) = parsed_layer
            && layer != row.layer
        {
            findings.push(Finding {
                rule: RULE_CONTRACT_LAYER_MISMATCH,
                subject: pkg.name.clone(),
                path: rel_path.to_owned(),
                line: Some(line),
                message: format!(
                    "contract declares layer `{layer}`, but crate map assigns `{}` to `{}`",
                    row.layer, pkg.name
                ),
                repair: format!("set `[crate].layer` in `{rel_path}` to `{}`", row.layer),
            });
        }
        if let Some((rank, line)) = parsed_rank
            && rank != row.rank
        {
            findings.push(Finding {
                rule: RULE_CONTRACT_LAYER_MISMATCH,
                subject: pkg.name.clone(),
                path: rel_path.to_owned(),
                line: Some(line),
                message: format!(
                    "contract declares rank `{rank}`, but crate map assigns `{}` to `{}`",
                    row.rank, pkg.name
                ),
                repair: format!("set `[crate].rank` in `{rel_path}` to `{}`", row.rank),
            });
        }
    }

    // Rule 9: `plane` must be `"compute"` or `"decision"`.
    // (A layer 1..=3 crate declaring `"decision"` is owned exclusively by `check-layers` rule L-11.)
    if let Some((plane, line)) = plane_opt
        && plane != "compute"
        && plane != "decision"
    {
        findings.push(Finding {
            rule: RULE_CONTRACT_PLANE,
            subject: pkg.name.clone(),
            path: rel_path.to_owned(),
            line: Some(line),
            message: format!(
                "`[crate].plane` is `{plane}`; must be `\"compute\"` or `\"decision\"`"
            ),
            repair: format!(
                "set `[crate].plane` in `{rel_path}` to `\"compute\"` or `\"decision\"`"
            ),
        });
    }

    // Validate `determinism` & `evidence` enums (Rule 4) and Rule 10b (`contract.determinism-evidence`).
    let valid_det = match &det_opt {
        Some((det, line)) if !VALID_DETERMINISM.contains(&det.as_str()) => {
            push_schema_err(
                &pkg.name,
                rel_path,
                Some(*line),
                format!(
                    "`[crate].determinism` `{det}` must be one of {}",
                    VALID_DETERMINISM.join(", ")
                ),
                findings,
            );
            None
        }
        Some((det, line)) => Some((det.as_str(), *line)),
        None => None,
    };

    let valid_ev = match &ev_opt {
        Some((ev, line)) if !VALID_EVIDENCE.contains(&ev.as_str()) => {
            push_schema_err(
                &pkg.name,
                rel_path,
                Some(*line),
                format!(
                    "`[crate].evidence` `{ev}` must be one of {}",
                    VALID_EVIDENCE.join(", ")
                ),
                findings,
            );
            None
        }
        Some((ev, line)) => Some((ev.as_str(), *line)),
        None => None,
    };

    if let (Some((det, _)), Some((ev, ev_line))) = (valid_det, valid_ev) {
        if det == "D4" && ev != "Estimated" {
            findings.push(Finding {
                rule: RULE_CONTRACT_DETERMINISM_EVIDENCE,
                subject: pkg.name.clone(),
                path: rel_path.to_owned(),
                line: Some(ev_line),
                message: format!(
                    "crate `{}` declares `determinism = \"D4\"` with `evidence = \"{ev}\"` (D4 permits only `Estimated`)",
                    pkg.name
                ),
                repair: format!(
                    "lower `[crate].evidence` to `\"Estimated\"` or strengthen determinism class in `{rel_path}`"
                ),
            });
        }
        if (ev == "Certified" || ev == "Proved")
            && !crate_allowed_proof_doorway(&pkg.name, doorways)
        {
            findings.push(Finding {
                rule: RULE_CONTRACT_DETERMINISM_EVIDENCE,
                subject: pkg.name.clone(),
                path: rel_path.to_owned(),
                line: Some(ev_line),
                message: format!(
                    "crate `{}` declares `evidence = \"{ev}\"`, which is permitted only for Proof-claim doorway crates in `xtask::check_unsafe::DOORWAY_SITES`",
                    pkg.name
                ),
                repair: format!(
                    "set `[crate].evidence` in `{rel_path}` to `\"Estimated\"` or `\"Tested\"`"
                ),
            });
        }
    }

    // Rule 7: `gates` must resolve in `registries/gates.toml`.
    if let Some((items, _)) = gates_opt {
        for (idx, sp) in items.into_iter().enumerate() {
            match sp.value {
                Value::Str(gate) => {
                    if gate.trim().is_empty() {
                        push_schema_err(
                            &pkg.name,
                            rel_path,
                            Some(sp.line),
                            format!("`[crate].gates[{idx}]` must not be empty"),
                            findings,
                        );
                    } else {
                        if !registered_gates.contains(&gate) {
                            findings.push(Finding {
                                rule: RULE_CONTRACT_UNKNOWN_REFERENCE,
                                subject: pkg.name.clone(),
                                path: rel_path.to_owned(),
                                line: Some(sp.line),
                                message: format!(
                                    "gate `{gate}` cited by `{}` is absent from `registries/gates.toml`",
                                    pkg.name
                                ),
                                repair: format!(
                                    "register `{gate}` in `registries/gates.toml` or remove it from `[crate].gates` in `{rel_path}`"
                                ),
                            });
                        }
                        cited_gates.push((gate, sp.line));
                    }
                }
                other => {
                    push_schema_err(
                        &pkg.name,
                        rel_path,
                        Some(sp.line),
                        format!(
                            "`[crate].gates[{idx}]` expected string, found {}",
                            other.type_name()
                        ),
                        findings,
                    );
                }
            }
        }
    }

    // Rule 7: `refusals` must resolve in `registries/refusals.toml`.
    if let Some((items, _)) = refs_opt {
        for (idx, sp) in items.into_iter().enumerate() {
            match sp.value {
                Value::Str(code) => {
                    if code.trim().is_empty() {
                        push_schema_err(
                            &pkg.name,
                            rel_path,
                            Some(sp.line),
                            format!("`[crate].refusals[{idx}]` must not be empty"),
                            findings,
                        );
                    } else if !registered_refusals.contains(&code) {
                        findings.push(Finding {
                            rule: RULE_CONTRACT_UNKNOWN_REFERENCE,
                            subject: pkg.name.clone(),
                            path: rel_path.to_owned(),
                            line: Some(sp.line),
                            message: format!(
                                "refusal code `{code}` cited by `{}` is absent from `registries/refusals.toml`",
                                pkg.name
                            ),
                            repair: format!(
                                "register `{code}` in `registries/refusals.toml` or remove it from `[crate].refusals` in `{rel_path}`"
                            ),
                        });
                    }
                }
                other => {
                    push_schema_err(
                        &pkg.name,
                        rel_path,
                        Some(sp.line),
                        format!(
                            "`[crate].refusals[{idx}]` expected string, found {}",
                            other.type_name()
                        ),
                        findings,
                    );
                }
            }
        }
    }

    cited_gates
}

fn crate_allowed_proof_doorway(crate_name: &str, doorways: &[DoorwaySite]) -> bool {
    doorways.iter().any(|site| {
        site.crate_name == crate_name
            && site
                .constructors
                .iter()
                .any(|c| c.contains("certified") || c.contains("proved"))
    })
}

fn check_budgets_section(
    crate_name: &str,
    rel_path: &str,
    tbl: &Table,
    findings: &mut Vec<Finding>,
) {
    for &req in SCHEMA_BUDGETS_REQUIRED_KEYS {
        if !tbl.contains_key(req) {
            push_schema_err(
                crate_name,
                rel_path,
                Some(tbl.span().0),
                format!("missing required key `{req}` in `[budgets]`"),
                findings,
            );
        }
    }
    for (k, sp) in tbl.iter() {
        match sp.value.as_int() {
            Some(v) if v >= 0 => {}
            Some(v) => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!("`[budgets].{k}` ({v}) must be a non-negative integer"),
                    findings,
                );
            }
            None => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!(
                        "`[budgets].{k}` expected integer, found {}",
                        sp.value.type_name()
                    ),
                    findings,
                );
            }
        }
    }
}

fn check_safe_mode_section(
    crate_name: &str,
    rel_path: &str,
    tbl: Table,
    registered_refusals: &BTreeSet<String>,
    findings: &mut Vec<Finding>,
) {
    let mut smf = Fields::new(tbl, "[safe_mode]");
    let on_budget = take_required_str(&mut smf, "on_budget", crate_name, rel_path, findings);
    let on_calibration =
        take_required_str(&mut smf, "on_calibration", crate_name, rel_path, findings);
    if let Err(err) = smf.finish() {
        push_schema_err(
            crate_name,
            rel_path,
            Some(err.line),
            err.to_string(),
            findings,
        );
    }

    for (key, val_opt) in [("on_budget", on_budget), ("on_calibration", on_calibration)] {
        let Some((val, line)) = val_opt else {
            continue;
        };
        let valid = if val == "reference-path" {
            true
        } else if let Some(code) = val.strip_prefix("refuse:") {
            is_refusal_code(code) && registered_refusals.contains(code)
        } else {
            false
        };
        if !valid {
            findings.push(Finding {
                rule: RULE_CONTRACT_SAFE_MODE,
                subject: crate_name.to_owned(),
                path: rel_path.to_owned(),
                line: Some(line),
                message: format!(
                    "`[safe_mode].{key}` is `{val}`; must be `\"reference-path\"` or `\"refuse:FROB-REF-nnn\"` naming a registered code"
                ),
                repair: format!(
                    "set `[safe_mode].{key}` in `{rel_path}` to `\"reference-path\"` or `\"refuse:<code>\"` from `registries/refusals.toml`"
                ),
            });
        }
    }
}

fn check_features_section(
    crate_name: &str,
    rel_path: &str,
    features_tbl: Option<Table>,
    manifest_features: &BTreeSet<String>,
    registered_gates: &BTreeSet<String>,
    findings: &mut Vec<Finding>,
) {
    let mut contract_features: BTreeSet<String> = BTreeSet::new();

    if let Some(tbl) = features_tbl {
        for (fname, sp) in tbl.into_inner() {
            contract_features.insert(fname.clone());
            let feat_line = sp.line;
            let Value::Table(ft) = sp.value else {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(feat_line),
                    format!("`[features].{fname}` must be a table"),
                    findings,
                );
                continue;
            };
            let ctx = format!("[features].{fname}");
            let mut ff = Fields::new(ft, &ctx);
            let tier_opt = take_required_str(&mut ff, "tier", crate_name, rel_path, findings);
            let kill_opt = take_optional_str(&mut ff, "kill", crate_name, rel_path, findings);
            let pilot_opt = take_optional_str(&mut ff, "pilot", crate_name, rel_path, findings);
            for bool_key in ["default", "dev_only"] {
                if let Some(sp) = ff.take(bool_key)
                    && sp.value.as_bool().is_none()
                {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(sp.line),
                        format!(
                            "`[features].{fname}.{bool_key}` expected bool, found {}",
                            sp.value.type_name()
                        ),
                        findings,
                    );
                }
            }
            for list_key in ["traits", "crates", "consumers", "test_consumers"] {
                if let Some(sp) = ff.take(list_key) {
                    match sp.value {
                        Value::Array(items) => {
                            for (idx, item) in items.into_iter().enumerate() {
                                match item.value {
                                    Value::Str(s) if !s.trim().is_empty() => {}
                                    Value::Str(_) => {
                                        push_schema_err(
                                            crate_name,
                                            rel_path,
                                            Some(item.line),
                                            format!(
                                                "`[features].{fname}.{list_key}[{idx}]` must not be empty"
                                            ),
                                            findings,
                                        );
                                    }
                                    other => {
                                        push_schema_err(
                                            crate_name,
                                            rel_path,
                                            Some(item.line),
                                            format!(
                                                "`[features].{fname}.{list_key}[{idx}]` expected string, found {}",
                                                other.type_name()
                                            ),
                                            findings,
                                        );
                                    }
                                }
                            }
                        }
                        other => {
                            push_schema_err(
                                crate_name,
                                rel_path,
                                Some(sp.line),
                                format!(
                                    "`[features].{fname}.{list_key}` expected array, found {}",
                                    other.type_name()
                                ),
                                findings,
                            );
                        }
                    }
                }
            }
            for str_key in ["first_milestone", "gate", "parent_group"] {
                if let Some((val, sline)) =
                    take_optional_str(&mut ff, str_key, crate_name, rel_path, findings)
                    && val.trim().is_empty()
                {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(sline),
                        format!("`[features].{fname}.{str_key}` must not be empty"),
                        findings,
                    );
                }
            }
            if let Err(err) = ff.finish() {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(err.line),
                    err.to_string(),
                    findings,
                );
            }

            if let Some((pilot, pline)) = pilot_opt
                && pilot.trim().is_empty()
            {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(pline),
                    format!("`[features].{fname}.pilot` must not be empty"),
                    findings,
                );
            }

            let tier = match tier_opt {
                Some((t, tline)) if matches!(t.as_str(), "S" | "F" | "M") => Some((t, tline)),
                Some((t, tline)) => {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(tline),
                        format!("`[features].{fname}.tier` `{t}` must be `S`, `F`, or `M`"),
                        findings,
                    );
                    None
                }
                None => None,
            };

            if let Some((ref t, _)) = tier {
                if t == "F" && !fname.starts_with("frontier-") {
                    findings.push(Finding {
                        rule: RULE_CONTRACT_FEATURES_MISMATCH,
                        subject: crate_name.to_owned(),
                        path: rel_path.to_owned(),
                        line: Some(feat_line),
                        message: format!(
                            "tier-F feature `{fname}` in `{crate_name}` must carry the `frontier-` prefix"
                        ),
                        repair: format!(
                            "rename `{fname}` to `frontier-{fname}` in both `Cargo.toml` and `{rel_path}`"
                        ),
                    });
                }
                if t == "M" && !fname.starts_with("moonshot-") {
                    findings.push(Finding {
                        rule: RULE_CONTRACT_FEATURES_MISMATCH,
                        subject: crate_name.to_owned(),
                        path: rel_path.to_owned(),
                        line: Some(feat_line),
                        message: format!(
                            "tier-M feature `{fname}` in `{crate_name}` must carry the `moonshot-` prefix"
                        ),
                        repair: format!(
                            "rename `{fname}` to `moonshot-{fname}` in both `Cargo.toml` and `{rel_path}`"
                        ),
                    });
                }
                if (t == "F" || t == "M")
                    && kill_opt.as_ref().is_none_or(|(k, _)| k.trim().is_empty())
                {
                    findings.push(Finding {
                        rule: RULE_CONTRACT_FEATURES_MISMATCH,
                        subject: crate_name.to_owned(),
                        path: rel_path.to_owned(),
                        line: Some(feat_line),
                        message: format!(
                            "tier-{t} feature `{fname}` in `{crate_name}` must declare a non-empty `kill` gate"
                        ),
                        repair: format!(
                            "add `kill = \"GATE-...\"` to `[features].{fname}` in `{rel_path}`"
                        ),
                    });
                }
            }

            if let Some((kill_gate, kline)) = kill_opt {
                if kill_gate.trim().is_empty() {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(kline),
                        format!("`[features].{fname}.kill` must not be empty"),
                        findings,
                    );
                } else if !registered_gates.contains(&kill_gate) {
                    findings.push(Finding {
                        rule: RULE_CONTRACT_UNKNOWN_REFERENCE,
                        subject: crate_name.to_owned(),
                        path: rel_path.to_owned(),
                        line: Some(kline),
                        message: format!(
                            "kill gate `{kill_gate}` for feature `{fname}` in `{crate_name}` is absent from `registries/gates.toml`"
                        ),
                        repair: format!(
                            "register `{kill_gate}` in `registries/gates.toml` or update `[features].{fname}.kill` in `{rel_path}`"
                        ),
                    });
                }
            }
        }
    }

    // Rule 6: manifest `[features]` (excluding `default`, plus `frob-fsim`'s non-group
    // mode/conformance features per N33a-11) must equal contract `[features]`.
    let expected_manifest_features: BTreeSet<String> = manifest_features
        .iter()
        .filter(|feat| {
            !(crate_name == "frob-fsim" && FROB_FSIM_NON_GROUP_FEATURES.contains(&feat.as_str()))
        })
        .cloned()
        .collect();
    for feat in expected_manifest_features.difference(&contract_features) {
        findings.push(Finding {
            rule: RULE_CONTRACT_FEATURES_MISMATCH,
            subject: crate_name.to_owned(),
            path: rel_path.to_owned(),
            line: None,
            message: format!(
                "manifest feature `{feat}` in `{crate_name}` is missing from `[features]` in `{rel_path}`"
            ),
            repair: format!(
                "add `{feat} = {{ tier = \"S\" }}` (or `F`/`M` with `kill`) under `[features]` in `{rel_path}`"
            ),
        });
    }
    for feat in contract_features.difference(&expected_manifest_features) {
        findings.push(Finding {
            rule: RULE_CONTRACT_FEATURES_MISMATCH,
            subject: crate_name.to_owned(),
            path: rel_path.to_owned(),
            line: None,
            message: format!(
                "contract feature `{feat}` in `{rel_path}` does not exist in `Cargo.toml` `[features]`"
            ),
            repair: format!(
                "remove `{feat}` from `[features]` in `{rel_path}` or declare it in `Cargo.toml`"
            ),
        });
    }
}

fn check_api_section(
    crate_name: &str,
    rel_path: &str,
    tbl: Table,
    findings: &mut Vec<Finding>,
) -> usize {
    let mut af = Fields::new(tbl, "[api]");
    let float_ok_tbl = take_optional_table(&mut af, "float_ok", crate_name, rel_path, findings);
    if let Err(err) = af.finish() {
        push_schema_err(
            crate_name,
            rel_path,
            Some(err.line),
            err.to_string(),
            findings,
        );
    }

    let mut count = 0usize;
    if let Some(fok) = float_ok_tbl {
        for (sig, sp) in fok.iter() {
            count += 1;
            match sp.value.as_str() {
                Some(reason) if reason.trim().is_empty() => {
                    findings.push(Finding {
                        rule: RULE_CONTRACT_FLOAT_OK,
                        subject: crate_name.to_owned(),
                        path: rel_path.to_owned(),
                        line: Some(sp.line),
                        message: format!(
                            "`[api.float_ok].\"{sig}\"` in `{crate_name}` has an empty reason string"
                        ),
                        repair: format!(
                            "supply a non-empty L-6 justification for `{sig}` in `{rel_path}`"
                        ),
                    });
                }
                Some(_) => {}
                None => {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(sp.line),
                        format!(
                            "`[api.float_ok].\"{sig}\"` expected string, found {}",
                            sp.value.type_name()
                        ),
                        findings,
                    );
                }
            }
        }
    }
    count
}

fn check_bedrock_direct_section(
    crate_name: &str,
    rel_path: &str,
    tbl: Table,
    findings: &mut Vec<Finding>,
) {
    const BASELINE_BEDROCK_COUNT: usize = 10;
    let mut fields = Fields::new(tbl, rel_path);
    let mut seen_crates = BTreeSet::new();
    let mut crates_line: Option<u32> = None;
    if let Some((crates_arr, line)) =
        take_required_array(&mut fields, "crates", crate_name, rel_path, findings)
    {
        crates_line = Some(line);
        if crates_arr.is_empty() {
            push_schema_err(
                crate_name,
                rel_path,
                Some(line),
                "`[bedrock_direct].crates` must not be empty".to_owned(),
                findings,
            );
        }
        for sp in crates_arr {
            match sp.value.as_str() {
                Some(s) if !s.trim().is_empty() => {
                    if !seen_crates.insert(s.to_owned()) {
                        push_schema_err(
                            crate_name,
                            rel_path,
                            Some(sp.line),
                            format!("`[bedrock_direct].crates` contains duplicate crate `{s}`"),
                            findings,
                        );
                    }
                }
                Some(_) => push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    "`[bedrock_direct].crates` entries must be non-empty strings".to_owned(),
                    findings,
                ),
                None => push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!(
                        "`[bedrock_direct].crates` expected string, found {}",
                        sp.value.type_name()
                    ),
                    findings,
                ),
            }
        }
    }
    let mut has_top_adr = false;
    if let Some((adr, line)) = take_optional_str(&mut fields, "adr", crate_name, rel_path, findings)
    {
        if adr.trim().is_empty() {
            push_schema_err(
                crate_name,
                rel_path,
                Some(line),
                "`[bedrock_direct].adr` must be a non-empty string".to_owned(),
                findings,
            );
        } else {
            has_top_adr = true;
        }
    }
    let mut rule_adr_count = 0usize;
    if let Some(rules_tbl) =
        take_optional_table(&mut fields, "rules", crate_name, rel_path, findings)
    {
        for (rule_crate, sp) in rules_tbl.into_inner() {
            if !seen_crates.is_empty() && !seen_crates.contains(&rule_crate) {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!(
                        "`[bedrock_direct.rules.{rule_crate}]` references a crate absent from `[bedrock_direct].crates`"
                    ),
                    findings,
                );
            }
            let Value::Table(rtbl) = sp.value else {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!(
                        "`[bedrock_direct.rules.{rule_crate}]` expected table, found {}",
                        sp.value.type_name()
                    ),
                    findings,
                );
                continue;
            };
            let mut rfields = Fields::new(rtbl, rel_path);
            if let Some((feats, _)) = take_required_array(
                &mut rfields,
                "features_allowed",
                crate_name,
                rel_path,
                findings,
            ) {
                for fsp in feats {
                    match fsp.value.as_str() {
                        Some(s) if !s.trim().is_empty() => {}
                        Some(_) => push_schema_err(
                            crate_name,
                            rel_path,
                            Some(fsp.line),
                            format!(
                                "`[bedrock_direct.rules.{rule_crate}].features_allowed` entries must be non-empty strings"
                            ),
                            findings,
                        ),
                        None => push_schema_err(
                            crate_name,
                            rel_path,
                            Some(fsp.line),
                            format!(
                                "`[bedrock_direct.rules.{rule_crate}].features_allowed` expected string, found {}",
                                fsp.value.type_name()
                            ),
                            findings,
                        ),
                    }
                }
            }
            if let Some((imp, line)) =
                take_required_str(&mut rfields, "import_rule", crate_name, rel_path, findings)
                && imp.trim().is_empty()
            {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(line),
                    format!("`[bedrock_direct.rules.{rule_crate}].import_rule` must not be empty"),
                    findings,
                );
            }
            if let Some((adr, line)) =
                take_optional_str(&mut rfields, "adr", crate_name, rel_path, findings)
            {
                if adr.trim().is_empty() {
                    push_schema_err(
                        crate_name,
                        rel_path,
                        Some(line),
                        format!("`[bedrock_direct.rules.{rule_crate}].adr` must not be empty"),
                        findings,
                    );
                } else {
                    rule_adr_count += 1;
                }
            }
            if let Err(err) = rfields.finish() {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(err.line),
                    err.to_string(),
                    findings,
                );
            }
        }
    }
    if seen_crates.len() > BASELINE_BEDROCK_COUNT
        && !has_top_adr
        && rule_adr_count < (seen_crates.len() - BASELINE_BEDROCK_COUNT)
    {
        push_schema_err(
            crate_name,
            rel_path,
            crates_line,
            format!(
                "`[bedrock_direct].crates` lists {} crates (> {BASELINE_BEDROCK_COUNT}); adding a crate beyond the ten bedrock-direct crates requires citing an ADR (`adr = \"ADR-...\"`) in `{rel_path}` (N33a-12)",
                seen_crates.len()
            ),
            findings,
        );
    }
    if let Err(err) = fields.finish() {
        push_schema_err(
            crate_name,
            rel_path,
            Some(err.line),
            err.to_string(),
            findings,
        );
    }
}

fn push_schema_err(
    crate_name: &str,
    rel_path: &str,
    line: Option<u32>,
    message: String,
    findings: &mut Vec<Finding>,
) {
    findings.push(Finding {
        rule: RULE_CONTRACT_SCHEMA,
        subject: crate_name.to_owned(),
        path: rel_path.to_owned(),
        line,
        message,
        repair: format!(
            "update `{rel_path}` to match `schemas/contract.schema.json` (see `{TEMPLATE_CONTRACT_TOML}`)"
        ),
    });
}

fn take_required_table(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<Table> {
    match fields.take(key) {
        None => {
            push_schema_err(
                crate_name,
                rel_path,
                None,
                format!("missing required table `[{key}]`"),
                findings,
            );
            None
        }
        Some(sp) => match sp.value {
            Value::Table(t) => Some(t),
            other => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!("`{key}` expected table, found {}", other.type_name()),
                    findings,
                );
                None
            }
        },
    }
}

fn take_optional_table(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<Table> {
    let sp = fields.take(key)?;
    match sp.value {
        Value::Table(t) => Some(t),
        other => {
            push_schema_err(
                crate_name,
                rel_path,
                Some(sp.line),
                format!("`{key}` expected table, found {}", other.type_name()),
                findings,
            );
            None
        }
    }
}

fn take_required_str(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<(String, u32)> {
    match fields.take(key) {
        None => {
            push_schema_err(
                crate_name,
                rel_path,
                None,
                format!("missing required string key `{key}`"),
                findings,
            );
            None
        }
        Some(sp) => match sp.value {
            Value::Str(s) => Some((s, sp.line)),
            other => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!("`{key}` expected string, found {}", other.type_name()),
                    findings,
                );
                None
            }
        },
    }
}

fn take_optional_str(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<(String, u32)> {
    let sp = fields.take(key)?;
    match sp.value {
        Value::Str(s) => Some((s, sp.line)),
        other => {
            push_schema_err(
                crate_name,
                rel_path,
                Some(sp.line),
                format!("`{key}` expected string, found {}", other.type_name()),
                findings,
            );
            None
        }
    }
}

fn take_required_int(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<(i64, u32)> {
    match fields.take(key) {
        None => {
            push_schema_err(
                crate_name,
                rel_path,
                None,
                format!("missing required integer key `{key}`"),
                findings,
            );
            None
        }
        Some(sp) => match sp.value {
            Value::Int(n) => Some((n, sp.line)),
            other => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!("`{key}` expected integer, found {}", other.type_name()),
                    findings,
                );
                None
            }
        },
    }
}

fn take_required_array(
    fields: &mut Fields,
    key: &str,
    crate_name: &str,
    rel_path: &str,
    findings: &mut Vec<Finding>,
) -> Option<(Vec<Spanned<Value>>, u32)> {
    match fields.take(key) {
        None => {
            push_schema_err(
                crate_name,
                rel_path,
                None,
                format!("missing required array key `{key}`"),
                findings,
            );
            None
        }
        Some(sp) => match sp.value {
            Value::Array(items) => Some((items, sp.line)),
            other => {
                push_schema_err(
                    crate_name,
                    rel_path,
                    Some(sp.line),
                    format!("`{key}` expected array, found {}", other.type_name()),
                    findings,
                );
                None
            }
        },
    }
}

fn is_refusal_code(raw: &str) -> bool {
    let Some(digits) = raw.strip_prefix("FROB-REF-") else {
        return false;
    };
    digits.len() == 3 && digits.bytes().all(|b| b.is_ascii_digit())
}

// ============================================================================
// Lightweight Cargo.toml `[features]` reader (excluding `default`)
// ============================================================================

fn read_manifest_features(manifest_path: &Path) -> Result<BTreeSet<String>, CheckError> {
    let text = fs::read_to_string(manifest_path).map_err(|e| {
        CheckError::Fault(format!("failed reading {}: {e}", manifest_path.display()))
    })?;
    Ok(parse_manifest_features(&text))
}

fn parse_manifest_features(text: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let mut in_features = false;
    let mut bracket_depth: i32 = 0;

    for raw_line in text.lines() {
        let stripped = strip_toml_line_comment(raw_line);
        let line = stripped.trim();
        if line.is_empty() {
            continue;
        }
        if bracket_depth <= 0 && line.starts_with('[') {
            in_features = line == "[features]";
            continue;
        }
        if !in_features {
            continue;
        }
        if bracket_depth <= 0
            && let Some((lhs, rhs)) = split_unquoted_eq(line)
        {
            let name = unquote_key(lhs.trim());
            if !name.is_empty() && name != "default" {
                out.insert(name);
            }
            bracket_depth += bracket_delta(rhs);
        } else {
            bracket_depth += bracket_delta(line);
        }
    }

    out
}

fn strip_toml_line_comment(line: &str) -> &str {
    let (mut in_double, mut in_single, mut escaped) = (false, false, false);
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == '#' {
            return &line[..idx];
        }
    }
    line
}

fn split_unquoted_eq(line: &str) -> Option<(&str, &str)> {
    let (mut in_double, mut in_single, mut escaped) = (false, false, false);
    for (idx, ch) in line.char_indices() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else if ch == '"' {
            in_double = true;
        } else if ch == '\'' {
            in_single = true;
        } else if ch == '=' {
            return Some((&line[..idx], &line[idx + 1..]));
        }
    }
    None
}

fn bracket_delta(s: &str) -> i32 {
    let (mut in_double, mut in_single, mut escaped) = (false, false, false);
    let mut delta = 0i32;
    for ch in s.chars() {
        if in_double {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_double = false;
            }
        } else if in_single {
            if ch == '\'' {
                in_single = false;
            }
        } else {
            match ch {
                '"' => in_double = true,
                '\'' => in_single = true,
                '[' => delta += 1,
                ']' => delta -= 1,
                _ => {}
            }
        }
    }
    delta
}

fn unquote_key(raw: &str) -> String {
    if let Some(s) = raw.strip_prefix('"').and_then(|t| t.strip_suffix('"')) {
        s.to_owned()
    } else if let Some(s) = raw.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')) {
        s.to_owned()
    } else {
        raw.to_owned()
    }
}

// ============================================================================
// Rule 11: Exact LF line counter (rejects CR/CRLF as tree fault, skips target/)
// ============================================================================

fn count_crate_rs_lines(canon_repo: &Path, crate_dir: &Path) -> Result<(u64, u64), CheckError> {
    let mut rs_files = Vec::new();
    collect_files_by_ext(crate_dir, &["rs"], &mut rs_files)?;
    rs_files.sort();

    let mut total_lines: u64 = 0;
    let mut generated_lines: u64 = 0;

    for path in rs_files {
        let bytes = fs::read(&path)
            .map_err(|e| CheckError::Fault(format!("failed reading {}: {e}", path.display())))?;
        if bytes.contains(&b'\r') {
            let rel = rel_display(canon_repo, &path);
            return Err(CheckError::Fault(format!(
                "tree fault: non-LF line ending (CR/CRLF) detected in `{rel}`; line counts require LF (`\\n`) endings"
            )));
        }
        let n = count_lf_lines(&bytes);
        total_lines = total_lines.saturating_add(n);
        if first_line_is_generated(&bytes) {
            generated_lines = generated_lines.saturating_add(n);
        }
    }

    Ok((total_lines, generated_lines))
}

fn count_non_rust_caps(
    canon_repo: &Path,
    repo_root: &Path,
) -> Result<Vec<NonRustLineFact>, CheckError> {
    let mut out = Vec::with_capacity(NON_RUST_CAPS.len());
    for cap in NON_RUST_CAPS {
        let dir = repo_root.join(cap.dir);
        let exts: &[&str] = match cap.language {
            "dialect" => &["frobk", "kir", "kern", "k", "wgsl", "cu", "metal"],
            "javascript" => &["js", "mjs", "cjs", "jsx", "ts", "tsx"],
            "python" => &["py"],
            "lean" => &["lean"],
            _ => &[],
        };
        let mut lines: u64 = 0;
        if dir.is_dir() && !exts.is_empty() {
            let mut files = Vec::new();
            collect_files_by_ext(&dir, exts, &mut files)?;
            files.sort();
            for path in files {
                let bytes = fs::read(&path).map_err(|e| {
                    CheckError::Fault(format!("failed reading {}: {e}", path.display()))
                })?;
                if bytes.contains(&b'\r') {
                    let rel = rel_display(canon_repo, &path);
                    return Err(CheckError::Fault(format!(
                        "tree fault: non-LF line ending (CR/CRLF) detected in `{rel}`"
                    )));
                }
                lines = lines.saturating_add(count_lf_lines(&bytes));
            }
        }
        out.push(NonRustLineFact {
            name: cap.name.to_owned(),
            dir: cap.dir.to_owned(),
            language: cap.language.to_owned(),
            lines,
            cap_kloc: cap.cap_kloc,
            cap_lines: cap.cap_kloc.map(|k| u64::from(k) * 1000),
        });
    }
    Ok(out)
}

fn collect_files_by_ext(
    dir: &Path,
    exts: &[&str],
    out: &mut Vec<PathBuf>,
) -> Result<(), CheckError> {
    let entries = fs::read_dir(dir).map_err(|e| {
        CheckError::Fault(format!("failed reading directory {}: {e}", dir.display()))
    })?;
    let mut paths = Vec::new();
    for entry_res in entries {
        let entry = entry_res.map_err(|e| {
            CheckError::Fault(format!(
                "failed reading dir entry in {}: {e}",
                dir.display()
            ))
        })?;
        paths.push(entry.path());
    }
    paths.sort();

    for path in paths {
        let Some(name) = path.file_name().and_then(|s| s.to_str()) else {
            continue;
        };
        if name.starts_with('.')
            || name == "target"
            || name == "node_modules"
            || name == "__pycache__"
        {
            continue;
        }
        if path.is_dir() {
            collect_files_by_ext(&path, exts, out)?;
        } else if path.is_file()
            && let Some(ext) = path.extension().and_then(|s| s.to_str())
            && exts.contains(&ext)
        {
            out.push(path);
        }
    }
    Ok(())
}

fn count_lf_lines(bytes: &[u8]) -> u64 {
    if bytes.is_empty() {
        return 0;
    }
    let newlines = bytes.iter().filter(|&&b| b == b'\n').count() as u64;
    if bytes.ends_with(b"\n") {
        newlines
    } else {
        newlines + 1
    }
}

fn first_line_is_generated(bytes: &[u8]) -> bool {
    let end = bytes
        .iter()
        .position(|&b| b == b'\n')
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[..end]).is_ok_and(|line| line.contains("@generated"))
}

fn rel_display(canon_repo: &Path, path: &Path) -> String {
    let canon = canonical_or_clean(path);
    if let Ok(rel) = canon.strip_prefix(canon_repo) {
        normalize_rel_path(rel)
    } else {
        normalize_rel_path(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn load_known_bead_keys_extracts_external_ref_past_320_byte_prefix() {
        let base =
            std::env::temp_dir().join(format!("frob_xtask_bead_keys_test_{}", std::process::id()));
        let beads_dir = base.join(".beads");
        fs::create_dir_all(&beads_dir).expect("create temp .beads dir");
        let long_desc = "x".repeat(500);
        let line = format!(
            "{{\"id\":\"frob-abc1\",\"title\":\"[N34-08] Contract check\",\"description\":\"{long_desc}\",\"external_ref\":\"BD-EXT-999\"}}\n"
        );
        fs::write(beads_dir.join("issues.jsonl"), line).expect("write issues.jsonl");

        let keys = load_known_bead_keys(&base)
            .expect("load_known_bead_keys succeeds")
            .expect("issues.jsonl exists");
        assert!(keys.contains("frob-abc1"), "missing id: {keys:?}");
        assert!(keys.contains("N34-08"), "missing bracket key: {keys:?}");
        assert!(
            keys.contains("BD-EXT-999"),
            "external_ref past byte 320 must not be skipped when title has bracket key: {keys:?}"
        );
    }
}
