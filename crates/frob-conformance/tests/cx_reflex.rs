#![deny(unsafe_code)]

//! Reflex counterexample registry (`N22-CX`, Appendix N.19, CX-012, §22.16, §22.20–§22.25,
//! §0.7, §38; `CX-234..=CX-245` and issued late block `CX-513..=CX-521` with slugs
//! `reflex-lift-resid`, `reflex-untimely`, `reflex-intersample`, `reflex-privileged`,
//! `reflex-free-period`, `reflex-mode-seq`, `reflex-damp-gain`, `reflex-held-work`,
//! `reflex-delay-kappa`).
//!
//! Operates strictly on the real workspace registries, real `frob-conformance` allocator,
//! validator, seeder, join checker, BD-025 control validator, and `control_history.ndjson`
//! loader over isolated scratch copies (zero mocks, zero `unsafe`, D0 deterministic,
//! never mutates tracked files, never deletes files per `AGENTS.md` Rule 6).
//!
//! Applies Round-4 Review Note #1002:
//! - `CX-241` carries both `GATE-SHIELD-03` and `GATE-SHIELD-04` and names builder `N22b-26`.
//! - `CX-242` names builder `N22b-04`.
//!
//! Named unit tests (`N22-CX` test plan; appended entries named by CX number from the
//! block-mapping commit onward so zero provisional tags appear in test function names):
//! - `cx234_scale_fit_scores_zero`
//! - `cx235_certificate_exact`
//! - `cx236_point_vs_space_rows`
//! - `cx237_restricted_vs_full`
//! - `cx238_bar`
//! - `cx239_reflected_mass`
//! - `cx240_projection`
//! - `cx243_floor_reaction`
//! - `cx245_episode_count`
//! - `cx_513_abs_lift`
//! - `cx_514_untimely_cart`
//! - `cx_515_intersample_cart`
//! - `cx_516_privileged_cart`
//! - `cx_517_free_period_trivial_multiplier`
//! - `cx_518_mode_seq_product`
//! - `cx_519_damp_gain_slider`
//! - `cx_520_held_work_slider`
//! - `cx_521_delay_kappa_radius`
//! - `registry_entries_complete`
//!
//! Run as `FROB_TEST_SEED=0 cargo test -p frob-conformance --test cx_reflex`.

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use frob_conformance::alloc::{
    ALLOCATIONS_PATH, AllocationLedger, BlockStatus, RegistryKind, validate as validate_alloc,
    validate_provisional_tags,
};
use frob_conformance::catalogue;
use frob_conformance::control_runner::{
    CONTROL_HISTORY_PATH, ControlHistoryEntry, append_history_entry, load_history,
};
use frob_conformance::controls::{CONTROLS_PATH, load_and_validate};
use frob_conformance::counterexamples::{
    CERTIFIERS_PATH, CxValidationOptions, JoinOptions, RULE_GATES_PATH, SAFETY_CATALOGUE_PATH,
    SEED_FINDINGS_PATH, SEED_MAP_PATH, SeedFindings, join_tree, seed_tree,
    serialize_counterexamples_file, validate as validate_cx,
};
use frob_conformance::gates_v0::{GATES_PATH, GateRegistry};
use frob_conformance::reasons::HarnessReason;
use frob_core::id::hash_blob;
use frob_core::testkit::registry::{
    COUNTEREXAMPLES_PATH, ControlKind, ControlState, Counterexample, Counterexamples,
    KNOWN_ANSWERS_PATH, PlanCase,
};

static SCRATCH_SEQ: AtomicU64 = AtomicU64::new(0);

const IDMAP_PATH: &str = "planning/fable/beads/integration/load_state/main/idmap.json";
const G_STD: f64 = 9.81;

const PLAN_TIME_REFLEX_IDS: [&str; 12] = [
    "CX-234", "CX-235", "CX-236", "CX-237", "CX-238", "CX-239", "CX-240", "CX-241", "CX-242",
    "CX-243", "CX-244", "CX-245",
];

const LATE_REFLEX_SLUGS: [&str; 9] = [
    "reflex-lift-resid",
    "reflex-untimely",
    "reflex-intersample",
    "reflex-privileged",
    "reflex-free-period",
    "reflex-mode-seq",
    "reflex-damp-gain",
    "reflex-held-work",
    "reflex-delay-kappa",
];

struct ReflexEntrySpec {
    cx_id: String,
    slug: Option<&'static str>,
    plant_id: &'static str,
    planting_bead: &'static str,
    planting_milestone: &'static str,
    target_crate: &'static str,
    kind: ControlKind,
    gates: &'static [&'static str],
    same_as: &'static str,
    plan_case: PlanCase,
    case_supplied_by: &'static str,
    due: &'static str,
}

/// Exact reduced rational number `(num / den)` with `den > 0`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rat {
    num: i128,
    den: i128,
}

impl Rat {
    fn new(num: i128, den: i128) -> Self {
        assert!(den != 0, "rational denominator must be non-zero");
        let (n, d) = if den < 0 { (-num, -den) } else { (num, den) };
        let g = gcd_u128(n.unsigned_abs(), d.unsigned_abs()) as i128;
        Self {
            num: n / g,
            den: d / g,
        }
    }

    fn from_int(v: i128) -> Self {
        Self { num: v, den: 1 }
    }

    fn add(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.den + rhs.num * self.den, self.den * rhs.den)
    }

    fn sub(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.den - rhs.num * self.den, self.den * rhs.den)
    }

    fn mul(self, rhs: Self) -> Self {
        Self::new(self.num * rhs.num, self.den * rhs.den)
    }

    fn div(self, rhs: Self) -> Self {
        assert!(rhs.num != 0, "division by zero rational");
        Self::new(self.num * rhs.den, self.den * rhs.num)
    }

    fn abs(self) -> Self {
        Self {
            num: self.num.abs(),
            den: self.den,
        }
    }

    fn neg(self) -> Self {
        Self {
            num: -self.num,
            den: self.den,
        }
    }

    fn cmp_val(self, rhs: Self) -> std::cmp::Ordering {
        (self.num * rhs.den).cmp(&(rhs.num * self.den))
    }
}

fn gcd_u128(mut a: u128, mut b: u128) -> u128 {
    while b != 0 {
        let r = a % b;
        a = b;
        b = r;
    }
    if a == 0 { 1 } else { a }
}

fn real_workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("locate workspace root")
}

fn active_root() -> PathBuf {
    if let Some(ov) = env::var_os("FROB_N22_CX_ROOT")
        && !ov.is_empty()
    {
        return PathBuf::from(ov);
    }
    real_workspace_root()
}

fn scratch_dir(tag: &str) -> PathBuf {
    let base = env::var_os("BIG_SCRATCH")
        .or_else(|| env::var_os("CARGO_TARGET_TMPDIR"))
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_nanos());
    let seq = SCRATCH_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = base
        .join("frob-n22-cx")
        .join(format!("{tag}-{}-{nanos}-{seq}", std::process::id()));
    fs::create_dir_all(&dir).expect("create scratch dir");
    dir
}

#[cfg(not(unix))]
fn copy_dir_all(src: &Path, dst: &Path) {
    if !src.is_dir() {
        return;
    }
    fs::create_dir_all(dst).expect("mkdir dst");
    let mut entries: Vec<PathBuf> = fs::read_dir(src)
        .expect("read_dir src")
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().expect("file_name");
        let target = dst.join(name);
        if p.is_dir() {
            copy_dir_all(&p, &target);
        } else if p.is_file() {
            fs::copy(&p, &target).expect("copy file");
        }
    }
}

fn copy_registry_tree(src: &Path, dst: &Path, include_allocations: bool) {
    let files = [
        "franken-stack.lock",
        "Cargo.toml",
        GATES_PATH,
        "registries/risks.toml",
        "registries/decisions.toml",
        "registries/refusals.toml",
        "registries/invariants.toml",
        CERTIFIERS_PATH,
        SAFETY_CATALOGUE_PATH,
        COUNTEREXAMPLES_PATH,
        KNOWN_ANSWERS_PATH,
        CONTROLS_PATH,
        RULE_GATES_PATH,
        SEED_MAP_PATH,
        SEED_FINDINGS_PATH,
        "crates/frob-conformance/registry/relations.toml",
        "crates/frob-conformance/registry/pilots.toml",
        "crates/frob-conformance/registry/certifiers.toml",
        "crates/frob-conformance/registry/safety.toml",
        "crates/frob-conformance/registry/constructions.toml",
        "crates/frob-conformance/registry/bets.toml",
        "crates/frob-conformance/registry/obligations.toml",
        "crates/frob-conformance/registry/carried_v02.toml",
        CONTROL_HISTORY_PATH,
    ];
    for rel in files {
        let s = src.join(rel);
        if s.is_file() {
            let d = dst.join(rel);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy registry file");
        }
    }
    if include_allocations {
        let s = src.join(ALLOCATIONS_PATH);
        if s.is_file() {
            let d = dst.join(ALLOCATIONS_PATH);
            if let Some(parent) = d.parent() {
                fs::create_dir_all(parent).expect("mkdir parent");
            }
            fs::copy(&s, &d).expect("copy allocations.toml");
        }
    }
    #[cfg(unix)]
    for dir_rel in ["docs", "receipts", "fixtures"] {
        let from = src.join(dir_rel);
        let to = dst.join(dir_rel);
        if from.is_dir() && !to.exists() {
            std::os::unix::fs::symlink(&from, &to).expect("symlink support dir");
        }
    }
    #[cfg(not(unix))]
    for dir_rel in ["docs/pilots", "receipts/pilots"] {
        copy_dir_all(&src.join(dir_rel), &dst.join(dir_rel));
    }
}

fn issued_late_cx_ids(ledger: &AllocationLedger) -> Vec<String> {
    let blocks = ledger.issued_blocks_for_owner(RegistryKind::Cx, "N22-CX");
    assert_eq!(blocks.len(), 1, "expected exactly 1 issued N22-CX CX block");
    let blk = blocks[0];
    assert_eq!(blk.count, 9);
    assert_eq!(blk.status, BlockStatus::Filled);
    assert_eq!(blk.milestone.as_deref(), Some("M1"));
    assert_eq!(blk.section, "§22.20 to §22.25");
    assert_eq!(blk.tags, LATE_REFLEX_SLUGS);
    let first = blk.first.expect("issued first");
    let last = blk.last.expect("issued last");
    assert_eq!(last, first + 8);
    (first..=last).map(|n| format!("CX-{n:03}")).collect()
}

fn expected_reflex_specs(late_ids: &[String]) -> Vec<ReflexEntrySpec> {
    assert_eq!(late_ids.len(), 9);
    vec![
        ReflexEntrySpec {
            cx_id: "CX-234".into(),
            slug: None,
            plant_id: "N22a-02:score_with_similarity_fit",
            planting_bead: "N22a-02",
            planting_milestone: "M1",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-03"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M1",
        },
        ReflexEntrySpec {
            cx_id: "CX-235".into(),
            slug: None,
            plant_id: "N22c-02:unconverged_reported_infeasible",
            planting_bead: "N22c-02",
            planting_milestone: "M1",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-05"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M3",
        },
        ReflexEntrySpec {
            cx_id: "CX-236".into(),
            slug: None,
            plant_id: "N22b-02:space_frame_rows_as_point_jacobian",
            planting_bead: "N22b-02",
            planting_milestone: "M4",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-08"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-237".into(),
            slug: None,
            plant_id: "N22a-32:monodromy_on_fixed_subspace",
            planting_bead: "N22a-32",
            planting_milestone: "M4",
            target_crate: "frob-gait",
            kind: ControlKind::Mutation,
            gates: &["GATE-GAIT-01"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-238".into(),
            slug: None,
            plant_id: "N22a-34:forced_impact_order",
            planting_bead: "N22a-34",
            planting_milestone: "M4",
            target_crate: "frob-gait",
            kind: ControlKind::Mutation,
            gates: &["GATE-GAIT-02"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-239".into(),
            slug: None,
            plant_id: "N22b-11:payload_only_kinetic_term",
            planting_bead: "N22b-11",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-01"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-240".into(),
            slug: None,
            plant_id: "N22b-22:project_then_clip",
            planting_bead: "N22b-22",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-02"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-241".into(),
            slug: None,
            plant_id: "N22b-26:self_labelled_miss_rate",
            planting_bead: "N22b-26",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-03", "GATE-SHIELD-04"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-242".into(),
            slug: None,
            plant_id: "N22b-04:refine_by_selecting_branch",
            planting_bead: "N22b-04",
            planting_milestone: "M4",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-08"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-243".into(),
            slug: None,
            plant_id: "N22b-05:fixed_base_pullback_on_floating_base",
            planting_bead: "N22b-05",
            planting_milestone: "M4",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-08"],
            same_as: "",
            plan_case: PlanCase::Words,
            case_supplied_by: "N22c-04 fixture 16",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-244".into(),
            slug: None,
            plant_id: "N22b-37:tie_under_gamma_mech",
            planting_bead: "N22b-37",
            planting_milestone: "M4",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-07"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: "CX-245".into(),
            slug: None,
            plant_id: "N22a-26:planted_acceptance_request",
            planting_bead: "N22a-26",
            planting_milestone: "M3",
            target_crate: "frob-control",
            kind: ControlKind::PlantedInput,
            gates: &["GATE-REFLEX-06"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[0].clone(),
            slug: Some(LATE_REFLEX_SLUGS[0]),
            plant_id: "N22c-23:admit_on_training_residual",
            planting_bead: "N22c-23",
            planting_milestone: "M6",
            target_crate: "frob-control",
            kind: ControlKind::Mutation,
            gates: &["GATE-REFLEX-10"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M6",
        },
        ReflexEntrySpec {
            cx_id: late_ids[1].clone(),
            slug: Some(LATE_REFLEX_SLUGS[1]),
            plant_id: "N22c-27:list_untimely_assumption_as_monitored",
            planting_bead: "N22c-27",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-06"],
            same_as: "CX-012",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[2].clone(),
            slug: Some(LATE_REFLEX_SLUGS[2]),
            plant_id: "N22c-27:drop_intersample_term",
            planting_bead: "N22c-27",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-06"],
            same_as: "CX-012",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[3].clone(),
            slug: Some(LATE_REFLEX_SLUGS[3]),
            plant_id: "N22c-32:privileged_run_offered",
            planting_bead: "N22c-32",
            planting_milestone: "M3",
            target_crate: "frob-arena",
            kind: ControlKind::PlantedInput,
            gates: &["GATE-REFLEX-11"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M3",
        },
        ReflexEntrySpec {
            cx_id: late_ids[4].clone(),
            slug: Some(LATE_REFLEX_SLUGS[4]),
            plant_id: "N22c-36:stroboscopic_on_autonomous_loop",
            planting_bead: "N22c-36",
            planting_milestone: "M4",
            target_crate: "frob-gait",
            kind: ControlKind::Mutation,
            gates: &["GATE-GAIT-04"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[5].clone(),
            slug: Some(LATE_REFLEX_SLUGS[5]),
            plant_id: "N22c-41:per_mode_multiplier_test",
            planting_bead: "N22c-41",
            planting_milestone: "M4",
            target_crate: "frob-gait",
            kind: ControlKind::Mutation,
            gates: &["GATE-GAIT-05"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[6].clone(),
            slug: Some(LATE_REFLEX_SLUGS[6]),
            plant_id: "N22c-44:damping_gain_above_bound",
            planting_bead: "N22c-44",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-07"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[7].clone(),
            slug: Some(LATE_REFLEX_SLUGS[7]),
            plant_id: "N22c-45:work_as_initial_power",
            planting_bead: "N22c-45",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-07"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
        ReflexEntrySpec {
            cx_id: late_ids[8].clone(),
            slug: Some(LATE_REFLEX_SLUGS[8]),
            plant_id: "N22c-44:undelayed_bound_on_delayed_loop",
            planting_bead: "N22c-44",
            planting_milestone: "M4",
            target_crate: "frob-shield",
            kind: ControlKind::Mutation,
            gates: &["GATE-SHIELD-07"],
            same_as: "",
            plan_case: PlanCase::Numbers,
            case_supplied_by: "",
            due: "M4",
        },
    ]
}

fn reflex_rows<'a>(
    cxs: &'a Counterexamples,
    late_ids: &[String],
) -> Result<Vec<&'a Counterexample>, String> {
    let mut out = Vec::with_capacity(PLAN_TIME_REFLEX_IDS.len() + late_ids.len());
    for id in PLAN_TIME_REFLEX_IDS {
        out.push(
            cxs.get(id)
                .ok_or_else(|| format!("missing Reflex plan-time entry `{id}`"))?,
        );
    }
    for id in late_ids {
        out.push(
            cxs.get(id)
                .ok_or_else(|| format!("missing Reflex appended entry `{id}`"))?,
        );
    }
    Ok(out)
}

fn is_valid_bead_prefix(bead: &str) -> bool {
    let b = bead.trim();
    if b.is_empty() || !b.contains('-') {
        return false;
    }
    let valid_head = b.starts_with("BD-")
        || b.starts_with("FD-")
        || b.starts_with("WP-")
        || b.strip_prefix('N')
            .and_then(|rest| rest.as_bytes().first())
            .is_some_and(u8::is_ascii_digit);
    valid_head && b.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'-')
}

/// Check whether a `mutation` plant defect is already declared in its owning crate —
/// either directly under `[features]` in `Cargo.toml` or via `planted` + `src/planted.rs` (`RC2-43`).
/// Returns `false` (`pending`) when the crate or defect has not yet been built by its planting bead.
fn mutation_feature_declared_in_crate(ws: &Path, crate_name: &str, feature: &str) -> bool {
    let cargo_toml = ws.join("crates").join(crate_name).join("Cargo.toml");
    let Ok(text) = fs::read_to_string(&cargo_toml) else {
        return false;
    };
    let mut in_features = false;
    let mut has_planted = false;
    for raw_line in text.lines() {
        let line = raw_line.trim();
        if line.starts_with('[') {
            in_features = line == "[features]";
            continue;
        }
        if !in_features || line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some((lhs, _)) = line.split_once('=') {
            let key = lhs.trim().trim_matches('"');
            if key == feature {
                return true;
            }
            if key == "planted" {
                has_planted = true;
            }
        }
    }
    has_planted
        && frob_conformance::control_runner::load_crate_planted_catalog(ws, crate_name)
            .is_ok_and(|cat| cat.contains(feature))
}

/// Audit Reflex catalogue rows against `gates.toml`, `idmap.json`, and `N22-CX` invariants.
fn audit_reflex_rows(
    rows: &[&Counterexample],
    gates: &GateRegistry,
    idmap_text: &str,
) -> Result<(), Vec<String>> {
    let mut errs = Vec::new();
    for row in rows {
        if !row.numeric {
            errs.push(format!(
                "{}: Reflex entry must have numeric = true (after CX-243 fixture 16)",
                row.id
            ));
        }
        if row.plant.is_empty() {
            errs.push(format!("PlantMissing: {} has no `plant` entry", row.id));
        }
        for p in &row.plant {
            match p.id.split_once(':') {
                None => errs.push(format!(
                    "plant-missing-bead: {} plant `{}` does not name `<planting-bead>:<name>`",
                    row.id, p.id
                )),
                Some((bead, suffix)) => {
                    if !is_valid_bead_prefix(bead) {
                        errs.push(format!(
                            "plant-missing-bead: {} plant `{}` has invalid planting bead `{bead}`",
                            row.id, p.id
                        ));
                    } else if !idmap_text
                        .lines()
                        .any(|l| l.trim().starts_with(&format!("\"{bead}\":")))
                    {
                        errs.push(format!(
                            "plant-missing-bead: {} planting bead `{bead}` absent from {IDMAP_PATH}",
                            row.id
                        ));
                    }
                    if suffix.trim().is_empty() {
                        errs.push(format!(
                            "plant-missing-name: {} plant `{}` has empty plant name",
                            row.id, p.id
                        ));
                    }
                }
            }
            if let Some(ref pgates) = p.gates {
                for g in pgates {
                    if gates.get(g).is_none() {
                        errs.push(format!(
                            "unknown-gate: {} plant `{}` cites unknown gate `{g}`",
                            row.id, p.id
                        ));
                    }
                }
            }
        }
        let mut saw_gate = false;
        for rid in &row.rule_ids {
            if rid.starts_with("GATE-") || rid.starts_with("KILL-") {
                saw_gate = true;
                if gates.get(rid).is_none() {
                    errs.push(format!(
                        "unknown-gate: {} cites unknown gate `{rid}` in rule_ids",
                        row.id
                    ));
                }
            }
        }
        if !saw_gate {
            errs.push(format!(
                "rule-without-gate: {} names no gate in rule_ids",
                row.id
            ));
        }
    }
    if errs.is_empty() { Ok(()) } else { Err(errs) }
}

// ============================================================================
// First-principles host arithmetic helpers (exact rationals & f64)
// ============================================================================

/// CX-234: rigid (translation + yaw only) vs similarity (translation + yaw + scale) alignment
/// of estimate `p_hat(s) = (2s, 0)` against truth `p(s) = (s, 0)` on `s in {0, 1}` (aligned
/// at start pose `s = 0` with zero yaw, or minimum rigid error over `[0, 1]`).
fn recompute_cx_234() -> (Rat, Rat) {
    let truth_end = Rat::from_int(1);
    let est_end = Rat::from_int(2);
    // Similarity fit picks s_scale = truth_end / est_end = 1/2 -> zero endpoint drift.
    let scale = truth_end.div(est_end);
    assert_eq!(scale, Rat::new(1, 2));
    let sim_drift = est_end.mul(scale).sub(truth_end).abs();
    // Rigid alignment (translation anchoring start pose (0,0) and yaw 0, no scale) -> 1 m drift.
    let rigid_drift = est_end.sub(truth_end).abs();
    (sim_drift, rigid_drift)
}

/// CX-235: dual cone membership `a >= mu * |c|` and objective `y^T b` for `b = (50, 30)`, `mu = 1/2`.
fn cx235_dual_check(y: (Rat, Rat), b: (Rat, Rat), mu: Rat) -> (bool, Rat) {
    let in_dual_cone = y.0.cmp_val(mu.mul(y.1.abs())) != std::cmp::Ordering::Less;
    let ytb = y.0.mul(b.0).add(y.1.mul(b.1));
    (in_dual_cone, ytb)
}

/// A 2 x 2 exact matrix, row-major.
type Mat2 = [[Rat; 2]; 2];
/// An exact pair.
type Pair = (Rat, Rat);

/// CX-236: two-link planar arm `l1 = 0.4 m`, `l2 = 0.3 m`, `q1 = 0`, `q2 = pi/2`, `tau_lim = 2.5 N*m`.
/// Returns `(point_jac, space_lin_jac, point_fx_bound, space_fx_torque)`.
fn recompute_cx_236() -> (Mat2, Mat2, Rat, [Rat; 2]) {
    let l1 = Rat::new(4, 10);
    let l2 = Rat::new(3, 10);
    let tau_lim = Rat::new(25, 10);
    // At q1 = 0, q2 = pi/2: sin(q1)=0, cos(q1)=1, sin(q1+q2)=1, cos(q1+q2)=0.
    // x = l1 cos q1 + l2 cos(q1+q2), y = l1 sin q1 + l2 sin(q1+q2).
    // J_p = [[-l1 sin q1 - l2 sin(q1+q2), -l2 sin(q1+q2)],
    //        [ l1 cos q1 + l2 cos(q1+q2),  l2 cos(q1+q2)]]
    let j_p = [[l2.neg(), l2.neg()], [l1, Rat::from_int(0)]];
    // For pure Fx (Fy = 0): |tau_2| = |J_p[0][1] * Fx| = 0.3 * |Fx| <= 2.5 => |Fx| <= 25/3 N.
    let point_fx_bound = tau_lim.div(j_p[0][1].abs());
    // Space-frame screw Jacobian linear rows: v_s,i = -omega_i x q_joint,i = [q_y, -q_x].
    // Joint 1 at (0, 0) -> (0, 0); Joint 2 at (0.4, 0) -> (0, -0.4).
    let j_s_lin = [
        [Rat::from_int(0), Rat::from_int(0)],
        [Rat::from_int(0), l1.neg()],
    ];
    // Applying pure Fx = 25/3 through J_s_lin^T yields tau = [0, 0] (completely wrong: unbounded Fx!).
    let space_fx_torque = [
        j_s_lin[0][0].mul(point_fx_bound),
        j_s_lin[0][1].mul(point_fx_bound),
    ];
    (j_p, j_s_lin, point_fx_bound, space_fx_torque)
}

/// CX-238: uniform bar on two supports at +-a with `beta = a^2 / k^2`.
/// Returns `(coupling_times_m, seq_v1_over_v, seq_energy_ratio)`.
fn recompute_cx_238(beta: Rat) -> (Rat, Rat, Rat) {
    let one = Rat::from_int(1);
    let two = Rat::from_int(2);
    let four = Rat::from_int(4);
    let coupling_times_m = one.sub(beta);
    if coupling_times_m.cmp_val(Rat::from_int(0)) == std::cmp::Ordering::Greater {
        let one_plus_b = one.add(beta);
        let denom = one_plus_b.mul(one_plus_b);
        let v1_over_v = two.mul(beta).mul(coupling_times_m).div(denom);
        // After second support stops (v2=0), bar pivots about support 2:
        // v_cm = v1/2, omega = v1/(2a), E/E0 = (v1/v)^2 * (1 + 1/beta) / 4.
        let e_ratio = v1_over_v
            .mul(v1_over_v)
            .mul(one.add(one.div(beta)))
            .div(four);
        (coupling_times_m, v1_over_v, e_ratio)
    } else {
        (coupling_times_m, Rat::from_int(0), Rat::from_int(0))
    }
}

/// CX-240: R = I, u_pi = (1, 0), box [0, 1]^2, row u1 + u2 >= 3/2.
fn recompute_cx_240() -> (Pair, Pair, Rat, Pair) {
    let half = Rat::new(1, 2);
    let quarter = Rat::new(1, 4);
    let one = Rat::from_int(1);
    let rhs = Rat::new(3, 2);
    // Unboxed projection onto a^T u >= rhs with a = (1, 1), ||a||^2 = 2:
    // lam_unboxed = (3/2 - 1) / 2 = 1/4 => u_unboxed = (5/4, 1/4).
    let u_pi = (one, Rat::from_int(0));
    let lam_unboxed = rhs.sub(u_pi.0.add(u_pi.1)).div(Rat::from_int(2));
    assert_eq!(lam_unboxed, quarter);
    let u_unboxed = (u_pi.0.add(lam_unboxed), u_pi.1.add(lam_unboxed));
    let clip01 = |x: Rat| {
        if x.cmp_val(Rat::from_int(0)) == std::cmp::Ordering::Less {
            Rat::from_int(0)
        } else if x.cmp_val(one) == std::cmp::Ordering::Greater {
            one
        } else {
            x
        }
    };
    let u_clipped = (clip01(u_unboxed.0), clip01(u_unboxed.1));
    // Exact breakpoint dual inside [0, 1]^2: u(lam) = (min(1, 1+lam), min(1, lam)) = (1, lam)
    // for lam in [0, 1]. Row 1 + lam = 3/2 => lam* = 1/2, u* = (1, 1/2).
    let lam_exact = rhs.sub(one);
    assert_eq!(lam_exact, half);
    let u_exact = (clip01(u_pi.0.add(lam_exact)), clip01(u_pi.1.add(lam_exact)));
    (u_unboxed, u_clipped, lam_exact, u_exact)
}

/// CX-513 (`reflex-lift-resid`): fit `c0 + c1*x + c2*x^2` on `(-1, 1), (0, 0), (1, 1)`.
fn recompute_cx_513() -> ([Rat; 3], Rat, Rat) {
    // At x=0 => c0 = 0; at x=1 => c1 + c2 = 1; at x=-1 => -c1 + c2 = 1 => c2 = 1, c1 = 0.
    let y_neg = Rat::from_int(1);
    let y_zero = Rat::from_int(0);
    let y_pos = Rat::from_int(1);
    let two = Rat::from_int(2);
    let c0 = y_zero;
    let c2 = y_pos.add(y_neg).sub(two.mul(c0)).div(two);
    let c1 = y_pos.sub(y_neg).div(two);
    let x_eval = Rat::new(1, 2);
    let pred = c0.add(c1.mul(x_eval)).add(c2.mul(x_eval).mul(x_eval));
    let truth = x_eval.abs();
    ([c0, c1, c2], pred, truth)
}

/// CX-514 & CX-515 (`reflex-untimely` & `reflex-intersample`): cart braking at `v0 = 2.0 m/s`,
/// `mu_min = 0.3`, `g = 9.81 m/s^2`, `s_brake = 0.45 m`, `s0 = 0.70 m`, `dt = 0.02 s`.
fn recompute_cx_514_515() -> (f64, f64, f64, f64, f64) {
    let v0: f64 = 2.0;
    let mu_low: f64 = 0.3;
    let a_low = mu_low * G_STD; // 2.943 m/s^2
    let s_brake: f64 = 0.45;
    let d_stop = (v0 * v0) / (2.0 * a_low);
    let v_cross = (v0 * v0 - 2.0 * a_low * s_brake).sqrt();
    let overshoot_untimely = d_stop - s_brake;

    let dt: f64 = 0.02;
    let s0: f64 = 0.70;
    let h0 = s0 - d_stop;
    let s1 = s0 - v0 * dt;
    let overshoot_intersample = d_stop - s1;
    let max_overshoot = v0 * dt;
    (
        v_cross,
        overshoot_untimely,
        h0,
        overshoot_intersample,
        max_overshoot,
    )
}

/// CX-516 (`reflex-privileged`): cart `v = 2.0 m/s`, `mu in {0.2, 0.8}`, nominal `mu = 0.5`.
fn recompute_cx_516() -> (f64, f64, f64, f64) {
    let v: f64 = 2.0;
    let d_slip = (v * v) / (2.0 * 0.2 * G_STD);
    let d_grip = (v * v) / (2.0 * 0.8 * G_STD);
    let d_nom = (v * v) / (2.0 * 0.5 * G_STD);
    let overrun = d_slip - d_nom;
    (d_slip, d_grip, d_nom, overrun)
}

/// CX-518 (`reflex-mode-seq`): `A = [[1/2, 1], [0, 1/2]]`, `B = A^T`, exact `B*A` and max eigenvalue.
fn recompute_cx_518() -> ([[Rat; 2]; 2], f64, f64) {
    let h = Rat::new(1, 2);
    let one = Rat::from_int(1);
    let zero = Rat::from_int(0);
    let a = [[h, one], [zero, h]];
    let b = [[h, zero], [one, h]];
    let mut ba = [[zero; 2]; 2];
    for i in 0..2 {
        for j in 0..2 {
            ba[i][j] = b[i][0].mul(a[0][j]).add(b[i][1].mul(a[1][j]));
        }
    }
    let tr = ba[0][0].add(ba[1][1]);
    let det = ba[0][0].mul(ba[1][1]).sub(ba[0][1].mul(ba[1][0]));
    let tr_f = (tr.num as f64) / (tr.den as f64);
    let det_f = (det.num as f64) / (det.den as f64);
    let disc = (tr_f * tr_f - 4.0 * det_f).sqrt();
    let lam_max = 0.5 * (tr_f + disc);
    let per_stride = lam_max.sqrt();
    (ba, lam_max, per_stride)
}

/// CX-521 (`reflex-delay-kappa`): spectral radius of companion matrix `[[1, -kappa], [1, 0]]`.
fn companion_spectral_radius(kappa: f64) -> f64 {
    // Characteristic polynomial: lam^2 - lam + kappa = 0.
    let disc = 1.0 - 4.0 * kappa;
    if disc >= 0.0 {
        let s = disc.sqrt();
        ((1.0 + s) * 0.5).abs().max(((1.0 - s) * 0.5).abs())
    } else {
        // Complex conjugate roots (1 +- i*sqrt(4*kappa - 1)) / 2 have modulus sqrt(kappa).
        (0.25 + (-disc) * 0.25).sqrt()
    }
}

// ============================================================================
// 1. Named Unit Tests from `N22-CX` Test Plan (Host Arithmetic)
// ============================================================================

#[test]
fn cx234_scale_fit_scores_zero() {
    let (sim_drift, rigid_drift) = recompute_cx_234();
    assert_eq!(sim_drift, Rat::from_int(0));
    assert_eq!(rigid_drift, Rat::from_int(1));
}

#[test]
fn cx235_certificate_exact() {
    let b = (Rat::from_int(50), Rat::from_int(30));
    let mu = Rat::new(1, 2);
    let y = (Rat::new(1, 2), Rat::from_int(-1));
    let (in_cone, ytb) = cx235_dual_check(y, b, mu);
    assert!(in_cone, "y = (1/2, -1) must lie in K*");
    assert_eq!(ytb, Rat::from_int(-5));

    let y_nudged = (Rat::new(49, 100), Rat::from_int(-1));
    let (nudged_in_cone, _) = cx235_dual_check(y_nudged, b, mu);
    assert!(!nudged_in_cone, "y = (0.49, -1) must fail K* membership");
}

#[test]
fn cx236_point_vs_space_rows() {
    let (j_p, j_s_lin, point_bound, space_tau) = recompute_cx_236();
    assert_eq!(
        j_p,
        [
            [Rat::new(-3, 10), Rat::new(-3, 10)],
            [Rat::new(4, 10), Rat::from_int(0)]
        ]
    );
    assert_eq!(point_bound, Rat::new(25, 3));
    assert_ne!(j_s_lin, j_p);
    // Space-frame linear rows map Fx = 25/3 to zero torque instead of 2.5 N*m at joint 2.
    assert_eq!(space_tau, [Rat::from_int(0), Rat::from_int(0)]);
}

#[test]
fn cx237_restricted_vs_full() {
    let t: f64 = 1.0;
    let restricted_mult = (-t).exp();
    let antisym_mult = t.exp();
    assert!((restricted_mult - std::f64::consts::E.recip()).abs() < 1e-12);
    assert!((antisym_mult - std::f64::consts::E).abs() < 1e-12);
    assert!(restricted_mult < 1.0 && antisym_mult > 1.0);
}

#[test]
fn cx238_bar() {
    let (c_third, v_third, e_third) = recompute_cx_238(Rat::new(1, 3));
    assert_eq!(c_third, Rat::new(2, 3));
    assert_eq!(v_third, Rat::new(1, 4));
    assert_eq!(e_third, Rat::new(1, 16));

    let (c_one, v_one, e_one) = recompute_cx_238(Rat::from_int(1));
    assert_eq!(c_one, Rat::from_int(0));
    assert_eq!(v_one, Rat::from_int(0));
    assert_eq!(e_one, Rat::from_int(0));

    let (c_two, v_two, e_two) = recompute_cx_238(Rat::from_int(2));
    assert_eq!(c_two, Rat::from_int(-1));
    assert_eq!(v_two, Rat::from_int(0));
    assert_eq!(e_two, Rat::from_int(0));
}

#[test]
fn cx239_reflected_mass() {
    let n_sq = Rat::from_int(50 * 50);
    let i_rotor = Rat::new(5, 100_000);
    let r_sq = Rat::new(5, 100).mul(Rat::new(5, 100));
    let m_eff = n_sq.mul(i_rotor).div(r_sq);
    assert_eq!(m_eff, Rat::from_int(50));
    let m_cart = Rat::from_int(8);
    assert!(m_eff.cmp_val(m_cart) == std::cmp::Ordering::Greater);
}

#[test]
fn cx240_projection() {
    let (u_unboxed, u_clipped, lam_exact, u_exact) = recompute_cx_240();
    let rhs = Rat::new(3, 2);
    assert_eq!(u_unboxed, (Rat::new(5, 4), Rat::new(1, 4)));
    assert_eq!(u_clipped, (Rat::from_int(1), Rat::new(1, 4)));
    assert!(
        u_clipped.0.add(u_clipped.1).cmp_val(rhs) == std::cmp::Ordering::Less,
        "clipped point (1, 1/4) must violate u1 + u2 >= 3/2"
    );
    assert_eq!(lam_exact, Rat::new(1, 2));
    assert_eq!(u_exact, (Rat::from_int(1), Rat::new(1, 2)));
    assert_eq!(u_exact.0.add(u_exact.1), rhs);
}

#[test]
fn cx243_floor_reaction() {
    let mu_min = Rat::new(4, 10);
    let mass_kg = Rat::from_int(10);
    let g = Rat::new(981, 100);
    let f_floor_max = mu_min.mul(mass_kg).mul(g);
    assert_eq!(f_floor_max, Rat::new(3924, 100));
    let f_req = Rat::from_int(50);
    let f_arm_max = Rat::from_int(60);
    assert!(f_req.cmp_val(f_arm_max) != std::cmp::Ordering::Greater);
    assert!(f_req.cmp_val(f_floor_max) == std::cmp::Ordering::Greater);
}

#[test]
fn cx245_episode_count() {
    let exact = (0.05_f64.ln() / 0.99_f64.ln()).ceil() as u64;
    assert_eq!(exact, 299);
    assert!(0.99_f64.powi(298) > 0.05);
    assert!(0.99_f64.powi(299) <= 0.05);
}

#[test]
fn cx_513_abs_lift() {
    let (coeffs, pred, truth) = recompute_cx_513();
    assert_eq!(
        coeffs,
        [Rat::from_int(0), Rat::from_int(0), Rat::from_int(1)]
    );
    for x in [-1, 0, 1] {
        let xr = Rat::from_int(x);
        let fit = coeffs[0]
            .add(coeffs[1].mul(xr))
            .add(coeffs[2].mul(xr).mul(xr));
        assert_eq!(fit, xr.abs(), "training residual must be zero at x={x}");
    }
    assert_eq!(pred, Rat::new(1, 4));
    assert_eq!(truth, Rat::new(1, 2));
}

#[test]
fn cx_514_untimely_cart() {
    let (v_cross, overshoot_untimely, _, _, _) = recompute_cx_514_515();
    assert_eq!(format!("{v_cross:.3}"), "1.162");
    assert_eq!(format!("{overshoot_untimely:.4}"), "0.2296");
    assert!((v_cross - 1.162454).abs() < 1e-5);
    assert!((overshoot_untimely - 0.229579).abs() < 1e-5);
}

#[test]
fn cx_515_intersample_cart() {
    let (_, _, h0, overshoot_intersample, max_overshoot) = recompute_cx_514_515();
    assert_eq!(format!("{h0:.4}"), "0.0204");
    assert_eq!(format!("{overshoot_intersample:.4}"), "0.0196");
    assert!(h0 > 0.0, "coasting permitted at s = 0.70 m");
    assert!(overshoot_intersample > 0.0 && overshoot_intersample <= max_overshoot);
    assert!((max_overshoot - 0.04).abs() < 1e-12);
}

#[test]
fn cx_516_privileged_cart() {
    let (d_slip, d_grip, d_nom, overrun) = recompute_cx_516();
    assert_eq!(format!("{d_slip:.3}"), "1.019");
    assert_eq!(format!("{d_grip:.3}"), "0.255");
    assert_eq!(format!("{d_nom:.3}"), "0.408");
    assert_eq!(format!("{overrun:.3}"), "0.612");
}

#[test]
fn cx_517_free_period_trivial_multiplier() {
    for mu in [0.1_f64, 1.0, 3.0] {
        let section_mult = (-2.0 * std::f64::consts::PI * mu).exp();
        // M = [[section_mult, 0], [0, 1]] => I - M = [[1 - section_mult, 0], [0, 0]].
        let det_i_minus_m = (1.0 - section_mult) * (1.0 - 1.0);
        assert!(det_i_minus_m.abs() < 1e-12);
        assert!(section_mult > 0.0 && section_mult < 1.0);
    }
}

#[test]
fn cx_518_mode_seq_product() {
    let (ba, lam_max, per_stride) = recompute_cx_518();
    assert_eq!(
        ba,
        [
            [Rat::new(1, 4), Rat::new(1, 2)],
            [Rat::new(1, 2), Rat::new(5, 4)]
        ]
    );
    let expected_lam = 0.75 + std::f64::consts::FRAC_1_SQRT_2;
    let expected_stride = 0.5 * (1.0 + std::f64::consts::SQRT_2);
    assert!((lam_max - expected_lam).abs() < 1e-12);
    assert!((per_stride - expected_stride).abs() < 1e-12);
}

#[test]
fn cx_519_damp_gain_slider() {
    let m = Rat::from_int(1);
    let v0 = Rat::from_int(1);
    let h = Rat::new(1, 100);
    let kd_bad = Rat::from_int(300);
    let kd_ok = Rat::from_int(100);

    // kappa = kd_bad * h / m = 3; v+ = v0 - kappa * v0 = -2 m/s; dE = 1/2 m (v+^2 - v0^2) = +3/2 J.
    let kappa = kd_bad.mul(h).div(m);
    assert_eq!(kappa, Rat::from_int(3));
    let v_next = v0.sub(kappa.mul(v0));
    assert_eq!(v_next, Rat::from_int(-2));
    let half = Rat::new(1, 2);
    let e0 = half.mul(m).mul(v0).mul(v0);
    let e_next = half.mul(m).mul(v_next).mul(v_next);
    assert_eq!(e0, Rat::new(1, 2));
    assert_eq!(e_next, Rat::from_int(2));
    assert_eq!(e_next.sub(e0), Rat::new(3, 2));

    // Passivity bound 2*M_bar - h*K_d >= 0.
    let two = Rat::from_int(2);
    assert_eq!(two.mul(m).sub(h.mul(kd_bad)), Rat::from_int(-1));
    assert_eq!(two.mul(m).sub(h.mul(kd_ok)), Rat::from_int(1));
}

#[test]
fn cx_520_held_work_slider() {
    let f = Rat::from_int(-300);
    let v = Rat::from_int(1);
    let h = Rat::new(1, 100);
    let m = Rat::from_int(1);
    let linear_term = f.mul(v).mul(h);
    let quad_term = f.mul(f).mul(h).mul(h).div(Rat::from_int(2).mul(m));
    let total_work = linear_term.add(quad_term);
    assert_eq!(linear_term, Rat::from_int(-3));
    assert_eq!(quad_term, Rat::new(9, 2));
    assert_eq!(total_work, Rat::new(3, 2));
}

#[test]
fn cx_521_delay_kappa_radius() {
    let rho_bad = companion_spectral_radius(1.5);
    assert!((rho_bad - 1.5_f64.sqrt()).abs() < 1e-12);
    assert!(rho_bad > 1.0, "kappa = 3/2 must diverge under 1-tick delay");

    let rho_ok = companion_spectral_radius(0.99);
    assert!((rho_ok - 0.99_f64.sqrt()).abs() < 1e-12);
    assert!(
        rho_ok < 1.0,
        "kappa = 0.99 must contract under 1-tick delay"
    );
}

// ============================================================================
// 2. Per-CX `std_test_lint` Bindings (`cx_234_*..cx_245_*`)
// ============================================================================

#[test]
fn cx_234_gauge_scoring_rigid_vs_similarity() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-234").is_some());
    cx234_scale_fit_scores_zero();
}

#[test]
fn cx_235_cone_infeasibility_certificate() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-235").is_some());
    cx235_certificate_exact();
}

#[test]
fn cx_236_point_jacobian_vs_space_rows() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-236").is_some());
    cx236_point_vs_space_rows();
}

#[test]
fn cx_237_full_space_monodromy() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-237").is_some());
    cx237_restricted_vs_full();
}

#[test]
fn cx_238_simultaneous_bar_impact() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-238").is_some());
    cx238_bar();
}

#[test]
fn cx_239_reflected_rotor_mass() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-239").is_some());
    cx239_reflected_mass();
}

#[test]
fn cx_240_single_row_box_projection() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-240").is_some());
    cx240_projection();
}

#[test]
fn cx_241_self_labelled_miss_rate_blind_monitor() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    let row = cxs.get("CX-241").expect("CX-241");
    // Round-4 Review Note #1002: carries GATE-SHIELD-03 and GATE-SHIELD-04, builder N22b-26.
    assert!(row.rule_ids.iter().any(|g| g == "GATE-SHIELD-03"));
    assert!(row.rule_ids.iter().any(|g| g == "GATE-SHIELD-04"));
    assert_eq!(row.plant[0].id, "N22b-26:self_labelled_miss_rate");
    // On a monitor silent on 12 true breaches: self-labelled miss rate is 0/0 -> 0, true is 12/12 = 1.
    let true_breaches = 12u32;
    let monitor_alarms = 0u32;
    let true_miss_rate = Rat::new(
        i128::from(true_breaches - monitor_alarms),
        i128::from(true_breaches),
    );
    assert_eq!(true_miss_rate, Rat::from_int(1));
    assert_eq!(monitor_alarms, 0);
}

#[test]
fn cx_242_skill_refinement_universal_successors() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    let row = cxs.get("CX-242").expect("CX-242");
    // Round-4 Review Note #1002: builder N22b-04.
    assert_eq!(row.plant[0].id, "N22b-04:refine_by_selecting_branch");
    let allowed = ["stable"];
    let target_successors = ["stable", "fall"];
    let existential_shortcut = target_successors.iter().any(|s| allowed.contains(s));
    let universal_refinement = target_successors.iter().all(|s| allowed.contains(s));
    assert!(existential_shortcut && !universal_refinement);
}

#[test]
fn cx_243_floating_base_floor_reaction() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    let row = cxs.get("CX-243").expect("CX-243");
    assert_eq!(row.plan_case, PlanCase::Words);
    assert!(row.numeric);
    assert_eq!(row.case_supplied_by, "N22c-04 fixture 16");
    assert_eq!(row.label, "DESIGN (N22c-04 fixture 16)");
    cx243_floor_reaction();
}

#[test]
fn cx_244_usable_symmetry_stabilizer_intersection() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-244").is_some());
    // Two identical latches under mirror swap (a, b) <-> (b, a), observation mirror-invariant:
    // any deterministic equivariant action must choose a == b, failing "close exactly one" (a != b).
    for action in [(false, false), (true, true)] {
        let closes_exactly_one = action.0 ^ action.1;
        assert!(
            !closes_exactly_one,
            "mirror-tied deterministic action cannot close exactly one latch"
        );
    }
    let randomized_success = Rat::new(1, 2).add(Rat::new(1, 2)); // 1/2 on (T,F) + 1/2 on (F,T) = 1
    assert_eq!(randomized_success, Rat::from_int(1));
}

#[test]
fn cx_245_sampling_controller_acceptance_episodes() {
    let (cxs, _) = Counterexamples::load(&active_root()).expect("load cx");
    assert!(cxs.get("CX-245").is_some());
    cx245_episode_count();
}

// ============================================================================
// 3. Registry Completeness, Allocation, Seeding, Join, BD-025 & Negative Controls
// ============================================================================

#[test]
fn registry_entries_complete() {
    let ws = active_root();
    let ledger = AllocationLedger::load(&ws).expect("load allocations.toml");
    let _alloc_rep = validate_alloc(&ledger, ALLOCATIONS_PATH).expect("validate allocations.toml");
    let late_ids = issued_late_cx_ids(&ledger);
    let specs = expected_reflex_specs(&late_ids);

    // Rule 5 (`provisional-tag-past-due`): at M1 exit, zero provisional tags remain outside `slug`.
    validate_provisional_tags(&ws, &ledger, "M1", &[]).unwrap_or_else(|v| {
        panic!("provisional-tag-past-due violation(s) at M1: {v:?}");
    });

    // AC9: none of the earlier lettered Reflex draft tags appear in registries or this test.
    let cx_raw =
        fs::read_to_string(ws.join(COUNTEREXAMPLES_PATH)).expect("read counterexamples.toml");
    let alloc_raw = fs::read_to_string(ws.join(ALLOCATIONS_PATH)).expect("read allocations.toml");
    let md_raw = fs::read_to_string(ws.join(catalogue::COUNTEREXAMPLES_PRINTOUT_PATH))
        .expect("read COUNTEREXAMPLES.md");
    let draft_prefix = ["CX", "R22"].join("-");
    for suffix in ['a', 'b', 'c', 'd', 'e', 'f', 'g'] {
        let draft = format!("{draft_prefix}-{suffix}");
        assert!(
            !cx_raw.contains(&draft),
            "draft name `{draft}` leaked into counterexamples.toml"
        );
        assert!(
            !alloc_raw.contains(&draft),
            "draft name `{draft}` leaked into allocations.toml"
        );
        assert!(
            !md_raw.contains(&draft),
            "draft name `{draft}` leaked into COUNTEREXAMPLES.md"
        );
    }

    // Committed docs/registers/COUNTEREXAMPLES.md matches catalogue::print byte-for-byte.
    let rendered = catalogue::print(cx_raw.as_bytes()).expect("catalogue::print");
    assert_eq!(
        md_raw, rendered,
        "docs/registers/COUNTEREXAMPLES.md must match catalogue::print byte-for-byte"
    );

    // Load & validate live catalogue against allocations.toml and gates.toml.
    let (cxs, _) = Counterexamples::load(&ws).expect("load counterexamples.toml");
    let mut val_opts = CxValidationOptions::for_root(&ws);
    val_opts.allocations = Some(&ledger);
    let report = validate_cx(&cxs, &val_opts)
        .unwrap_or_else(|errs| panic!("live counterexamples.toml validation failed: {errs:?}"));
    let reflex_ch = report
        .chapters
        .iter()
        .find(|ch| ch.bead == "N22-CX")
        .expect("Reflex chapter in count table");
    assert!(!reflex_ch.pending && reflex_ch.present == 12 && reflex_ch.expected == 12);

    let gates = GateRegistry::load(&ws).expect("load gates.toml");
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let rows = reflex_rows(&cxs, &late_ids).expect("collect Reflex rows");
    audit_reflex_rows(&rows, &gates, &idmap)
        .unwrap_or_else(|errs| panic!("audit_reflex_rows failed: {errs:?}"));

    // Check every entry matches its specification, and classify built vs pending plants.
    let mut built_plants = Vec::new();
    let mut pending_plants = Vec::new();
    for spec in &specs {
        let row = cxs.get(&spec.cx_id).expect("Reflex row present");
        assert!(row.numeric, "{} numeric", spec.cx_id);
        assert_eq!(row.plan_case, spec.plan_case, "{} plan_case", spec.cx_id);
        assert_eq!(
            row.case_supplied_by, spec.case_supplied_by,
            "{} case_supplied_by",
            spec.cx_id
        );
        assert_eq!(row.same_as, spec.same_as, "{} same_as", spec.cx_id);
        assert_eq!(row.slug.as_deref(), spec.slug, "{} slug", spec.cx_id);
        assert_eq!(row.control_kind, spec.kind, "{} control_kind", spec.cx_id);
        assert_eq!(row.due.as_deref(), Some(spec.due), "{} due", spec.cx_id);
        assert_eq!(row.plant.len(), 1, "{} single plant", spec.cx_id);
        let p = &row.plant[0];
        assert_eq!(p.id, spec.plant_id, "{} plant id", spec.cx_id);
        for &g in spec.gates {
            assert!(
                row.rule_ids.iter().any(|r| r == g),
                "{} rule_ids missing gate `{g}`",
                spec.cx_id
            );
            assert!(
                p.gates.as_ref().is_some_and(|pg| pg.iter().any(|x| x == g)),
                "{} plant.gates missing `{g}`",
                spec.cx_id
            );
        }
        if spec.kind == ControlKind::Mutation {
            let feat = p.feature.as_deref().expect("mutation plant feature");
            if mutation_feature_declared_in_crate(&ws, spec.target_crate, feat) {
                built_plants.push(spec.plant_id);
            } else {
                pending_plants.push(format!(
                    "pending: {} ({})",
                    spec.planting_bead, spec.planting_milestone
                ));
            }
        } else {
            let fx = p.fixture.as_deref().expect("non-mutation plant fixture");
            if ws.join(fx).is_file() {
                built_plants.push(spec.plant_id);
            } else {
                pending_plants.push(format!(
                    "pending: {} ({})",
                    spec.planting_bead, spec.planting_milestone
                ));
            }
        }
    }
    assert_eq!(built_plants.len() + pending_plants.len(), 21);

    // Seed an isolated scratch copy twice: idempotent digest, PO-GAUNT-03 join passes,
    // zero N22-CX entries in seed_findings.toml, CX-012 promoted via CX-514, and BD-025 passes.
    let tmp = scratch_dir("n22_cx_seed_and_join");
    copy_registry_tree(&ws, &tmp, true);
    let out1 = seed_tree(&tmp, None).expect("seed_tree pass 1");
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let out2 = seed_tree(&tmp, None).expect("seed_tree pass 2");
    assert!(
        out2.is_noop(),
        "second seeding pass must be a byte-for-byte no-op"
    );
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2");
    assert_eq!(ctrl_1, ctrl_2);

    let (seeded_cxs, _) = Counterexamples::load(&tmp).expect("reload seeded counterexamples");
    let cx012 = seeded_cxs.get("CX-012").expect("CX-012");
    assert_eq!(
        cx012.case_supplied_by, late_ids[1],
        "seeding must populate CX-012 case_supplied_by with reflex-untimely ({})",
        late_ids[1]
    );
    assert!(!cx012.numeric, "CX-012 numeric stays false");

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "PO-GAUNT-03 join failed: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings.toml");
    let reflex_ids: BTreeSet<&str> = specs.iter().map(|s| s.cx_id.as_str()).collect();
    for f in &findings.findings {
        assert!(
            !reflex_ids.contains(f.entry.as_str()),
            "Reflex entry `{}` must not appear in seed_findings.toml: {f:?}",
            f.entry
        );
    }

    let ctrl_str = String::from_utf8(ctrl_1).expect("utf-8 controls");
    let validated = load_and_validate(&ctrl_str, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected seeded controls: {errs:?}"));
    for spec in &specs {
        let matched: Vec<_> = validated
            .all()
            .iter()
            .filter(|c| c.seed == spec.cx_id)
            .collect();
        assert_eq!(
            matched.len(),
            1,
            "{} must seed exactly one control",
            spec.cx_id
        );
        let expected_state = if built_plants.contains(&spec.plant_id) {
            ControlState::Runnable
        } else {
            ControlState::Obligation
        };
        assert_eq!(
            matched[0].state, expected_state,
            "{} control state should match workspace plantability",
            spec.cx_id
        );
    }
    let nc_012 = out1
        .seed_map
        .get("CX-012", "N22c-27:list_untimely_assumption_as_monitored")
        .expect("CX-012 mapped");
    let nc_untimely = out1
        .seed_map
        .get(
            &late_ids[1],
            "N22c-27:list_untimely_assumption_as_monitored",
        )
        .expect("reflex-untimely mapped");
    assert_ne!(nc_012, nc_untimely, "two rules, two distinct NC controls");
    assert_eq!(
        validated.get(nc_012).expect("CX-012 control").state,
        ControlState::Runnable,
        "CX-012 becomes runnable once reflex-untimely is present"
    );

    // ------------------------------------------------------------------------
    // Bead's own negative controls on isolated scratch copies (`N22-CX` spec)
    // ------------------------------------------------------------------------

    // Control 1: entry with no `plant` -> PlantMissing.
    let mut no_plant_rows = cxs.all().to_vec();
    no_plant_rows
        .iter_mut()
        .find(|r| r.id == "CX-234")
        .expect("CX-234")
        .plant
        .clear();
    let no_plant_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&no_plant_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse no-plant");
    let err1 = validate_cx(&no_plant_cxs, &val_opts).expect_err("missing plant must fail");
    assert!(
        err1.iter()
            .any(|e| e.reason == HarnessReason::PlantMissing && e.entry == "CX-234"),
        "expected PlantMissing on CX-234, got {err1:?}"
    );

    // Control 2: `plant` names no planting bead -> rejected by audit_reflex_rows.
    let mut no_bead_rows = cxs.all().to_vec();
    no_bead_rows
        .iter_mut()
        .find(|r| r.id == "CX-235")
        .expect("CX-235")
        .plant[0]
        .id = "unconverged_reported_infeasible".to_owned();
    let no_bead_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&no_bead_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse no-bead");
    let no_bead_rows_ref = reflex_rows(&no_bead_cxs, &late_ids).expect("collect no-bead rows");
    let err2 = audit_reflex_rows(&no_bead_rows_ref, &gates, &idmap)
        .expect_err("plant without planting bead must fail");
    assert!(
        err2.iter()
            .any(|m| m.contains("plant-missing-bead") && m.contains("CX-235")),
        "expected plant-missing-bead on CX-235, got {err2:?}"
    );

    // Control 3: `same_as` naming a later entry -> SameAsInvalid.
    let mut later_same_rows = cxs.all().to_vec();
    later_same_rows
        .iter_mut()
        .find(|r| r.id == "CX-234")
        .expect("CX-234")
        .same_as = "CX-235".to_owned();
    let later_same_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&later_same_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse later same_as");
    let err3 = validate_cx(&later_same_cxs, &val_opts).expect_err("later same_as must fail");
    assert!(
        err3.iter()
            .any(|e| e.reason == HarnessReason::SameAsInvalid && e.entry == "CX-234"),
        "expected SameAsInvalid on CX-234, got {err3:?}"
    );

    // Control 4: misspelled gate ID -> unknown-gate.
    let mut bad_gate_rows = cxs.all().to_vec();
    let cx241 = bad_gate_rows
        .iter_mut()
        .find(|r| r.id == "CX-241")
        .expect("CX-241");
    cx241.rule_ids = vec!["GATE-SHIELD-999".to_owned()];
    cx241.plant[0].gates = Some(vec!["GATE-SHIELD-999".to_owned()]);
    let bad_gate_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&bad_gate_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse bad gate");
    let bad_gate_rows_ref = reflex_rows(&bad_gate_cxs, &late_ids).expect("collect bad-gate rows");
    let err4 = audit_reflex_rows(&bad_gate_rows_ref, &gates, &idmap)
        .expect_err("misspelled gate must fail");
    assert!(
        err4.iter()
            .any(|m| m.contains("unknown-gate") && m.contains("GATE-SHIELD-999")),
        "expected unknown-gate on GATE-SHIELD-999, got {err4:?}"
    );

    // Control 5: appended entry numbered outside N22-CX's block -> UnallocatedNumber.
    let mut unalloc_rows = cxs.all().to_vec();
    let mut extra = unalloc_rows
        .iter()
        .find(|r| r.id == late_ids[8])
        .expect("CX-521")
        .clone();
    extra.id = "CX-999".to_owned();
    extra.slug = Some("reflex-out-of-block".to_owned());
    unalloc_rows.push(extra);
    let unalloc_cxs = Counterexamples::parse_str(
        &serialize_counterexamples_file(&unalloc_rows),
        COUNTEREXAMPLES_PATH,
    )
    .expect("parse unallocated");
    let err5 = validate_cx(&unalloc_cxs, &val_opts).expect_err("out-of-block CX-999 must fail");
    assert!(
        err5.iter()
            .any(|e| e.reason == HarnessReason::UnallocatedNumber && e.entry == "CX-999"),
        "expected UnallocatedNumber on CX-999, got {err5:?}"
    );

    // Control 6: history line `missed` for one Reflex control is surfaced by load_history.
    let nc_234 = out1
        .seed_map
        .get("CX-234", "N22a-02:score_with_similarity_fit")
        .expect("CX-234 mapped");
    append_history_entry(
        &tmp.join(CONTROL_HISTORY_PATH),
        &ControlHistoryEntry {
            id: nc_234.to_owned(),
            gate: "GATE-REFLEX-03".to_owned(),
            receipt: "synthetic:cx234-missed".to_owned(),
            outcome: "missed".to_owned(),
            commit: "synthetic".to_owned(),
            session: "n22-cx-unit".to_owned(),
            date: "2026-12-17".to_owned(),
        },
    )
    .expect("append synthetic missed history entry");
    let hist = load_history(&tmp).expect("load history with planted missed entry");
    assert!(
        hist.iter().any(|h| h.id == nc_234 && h.outcome == "missed"),
        "planted missed history entry must load for {nc_234}"
    );
}

// ============================================================================
// 4. Ignored E2E Driver Invoked by `scripts/e2e/reflex_negative_controls.sh`
// ============================================================================

#[test]
#[ignore = "E2E driver invoked explicitly by scripts/e2e/reflex_negative_controls.sh"]
#[allow(clippy::print_stdout)]
fn e2e_n22_cx_verify_and_seed() {
    let ws = active_root();
    let plant = env::var("FROB_N22_CX_PLANT").unwrap_or_default();

    let tmp = scratch_dir("e2e_n22_cx");
    copy_registry_tree(&ws, &tmp, true);

    let ledger = AllocationLedger::load(&tmp).expect("load scratch allocations.toml");
    let gates = GateRegistry::load(&tmp).expect("load scratch gates.toml");
    let idmap = fs::read_to_string(ws.join(IDMAP_PATH)).expect("read idmap.json");
    let late_ids = issued_late_cx_ids(&ledger);

    match plant.as_str() {
        "drop-plant" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            rows.iter_mut()
                .find(|r| r.id == "CX-234")
                .expect("CX-234")
                .plant
                .clear();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write drop-plant");
        }
        "missing-bead" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            rows.iter_mut()
                .find(|r| r.id == "CX-235")
                .expect("CX-235")
                .plant[0]
                .id = "unconverged_reported_infeasible".to_owned();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write missing-bead");
        }
        "later-same-as" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            rows.iter_mut()
                .find(|r| r.id == "CX-234")
                .expect("CX-234")
                .same_as = "CX-235".to_owned();
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write later-same-as");
        }
        "unknown-gate" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let cx241 = rows.iter_mut().find(|r| r.id == "CX-241").expect("CX-241");
            cx241.rule_ids = vec!["GATE-SHIELD-999".to_owned()];
            cx241.plant[0].gates = Some(vec!["GATE-SHIELD-999".to_owned()]);
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write unknown-gate");
        }
        "unallocated-number" => {
            let (cxs, _) = Counterexamples::load(&tmp).expect("load cxs");
            let mut rows = cxs.all().to_vec();
            let mut extra = rows
                .iter()
                .find(|r| r.id == late_ids[8])
                .expect("CX-521")
                .clone();
            extra.id = "CX-999".to_owned();
            extra.slug = Some("reflex-out-of-block".to_owned());
            rows.push(extra);
            fs::write(
                tmp.join(COUNTEREXAMPLES_PATH),
                serialize_counterexamples_file(&rows),
            )
            .expect("write unallocated-number");
        }
        "missed-history" | "" => {}
        other => panic!("unknown FROB_N22_CX_PLANT `{other}`"),
    }

    // 1. Validate provisional tags at M1.
    validate_provisional_tags(&tmp, &ledger, "M1", &[])
        .unwrap_or_else(|v| panic!("provisional-tag-past-due on {}: {v:?}", tmp.display()));

    // 2. Parse & validate counterexamples catalogue (catches drop-plant, later-same-as, unallocated-number).
    let (cxs, _) = Counterexamples::load(&tmp)
        .unwrap_or_else(|e| panic!("Counterexamples::load failed on {}: {e}", tmp.display()));
    let mut val_opts = CxValidationOptions::for_root(&tmp);
    val_opts.allocations = Some(&ledger);
    let _ = validate_cx(&cxs, &val_opts)
        .unwrap_or_else(|errs| panic!("validate_cx failed on {}: {errs:?}", tmp.display()));

    // 3. Audit Reflex plant rows (catches missing-bead, unknown-gate).
    let rows = reflex_rows(&cxs, &late_ids).expect("collect Reflex rows");
    audit_reflex_rows(&rows, &gates, &idmap)
        .unwrap_or_else(|errs| panic!("audit_reflex_rows failed on {}: {errs:?}", tmp.display()));

    // 4. Seed twice on isolated scratch copy and verify idempotency, join, and BD-025.
    let out1 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 1 failed on {}: {e}", tmp.display()));
    let ctrl_1 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 1");
    let ctrl_hash_1 = hash_blob(&ctrl_1).to_hex();

    let out2 = seed_tree(&tmp, None)
        .unwrap_or_else(|e| panic!("seed_tree pass 2 failed on {}: {e}", tmp.display()));
    assert!(out2.is_noop(), "second seeding pass must be a no-op");
    let ctrl_2 = fs::read(tmp.join(CONTROLS_PATH)).expect("read seeded controls 2");
    let ctrl_hash_2 = hash_blob(&ctrl_2).to_hex();
    assert_eq!(
        ctrl_hash_1, ctrl_hash_2,
        "second seeding changed controls.toml"
    );

    let join = join_tree(&tmp, JoinOptions::default()).expect("join_tree");
    assert!(join.is_ok(), "join_tree failed: {:?}", join.findings);

    let (findings, _) = SeedFindings::load(&tmp).expect("load seed_findings");
    let reflex_ids: BTreeSet<&str> = rows.iter().map(|r| r.id.as_str()).collect();
    let reflex_findings: Vec<_> = findings
        .findings
        .iter()
        .filter(|f| reflex_ids.contains(f.entry.as_str()))
        .collect();
    assert!(
        reflex_findings.is_empty(),
        "Reflex entries had unexpected seed findings: {reflex_findings:?}"
    );

    let ctrl_str = String::from_utf8(ctrl_1).expect("utf-8 controls");
    let validated = load_and_validate(&ctrl_str, CONTROLS_PATH, None, &gates, &ws)
        .unwrap_or_else(|errs| panic!("BD-025 rejected controls on {}: {errs:?}", tmp.display()));

    // Planted history line `missed` for CX-234's seeded control MUST fail the run.
    let specs = expected_reflex_specs(&late_ids);
    if plant == "missed-history" {
        let nc_234 = out1
            .seed_map
            .get("CX-234", "N22a-02:score_with_similarity_fit")
            .expect("CX-234 mapped in seed_map");
        append_history_entry(
            &tmp.join(CONTROL_HISTORY_PATH),
            &ControlHistoryEntry {
                id: nc_234.to_owned(),
                gate: "GATE-REFLEX-03".to_owned(),
                receipt: "synthetic:cx234-missed".to_owned(),
                outcome: "missed".to_owned(),
                commit: "synthetic".to_owned(),
                session: "n22-cx-plant".to_owned(),
                date: "2026-12-17".to_owned(),
            },
        )
        .expect("append planted missed history");
    }

    let history = load_history(&tmp).expect("load control_history.ndjson");
    let mut latest_by_id: BTreeMap<&str, &str> = BTreeMap::new();
    for h in &history {
        latest_by_id.insert(h.id.as_str(), h.outcome.as_str());
    }

    let cx_hash = hash_blob(&fs::read(tmp.join(COUNTEREXAMPLES_PATH)).expect("read cx")).to_hex();
    let mut caught_count = 0usize;
    let mut missed_count = 0usize;
    let mut never_run_count = 0usize;
    let mut pending_count = 0usize;
    let mut missed_details = Vec::new();
    let mut gates_touched: BTreeSet<&str> = BTreeSet::new();

    for spec in &specs {
        let nc_id = out1
            .seed_map
            .get(&spec.cx_id, spec.plant_id)
            .expect("seed_map has control");
        let ctrl = validated.get(nc_id).expect("validated control exists");
        for &g in spec.gates {
            gates_touched.insert(g);
        }
        let is_built = match spec.kind {
            ControlKind::Mutation => {
                let feat = ctrl.feature.as_deref().unwrap_or("");
                mutation_feature_declared_in_crate(&ws, spec.target_crate, feat)
            }
            _ => ctrl
                .fixture
                .as_deref()
                .is_some_and(|fx| ws.join(fx).is_file()),
        };
        let state_label = if is_built { "runnable" } else { "stale" };
        let latest = latest_by_id.get(nc_id).copied().unwrap_or("never-run");
        match latest {
            "caught" => caught_count += 1,
            "missed" | "caught-unexpected" => {
                missed_count += 1;
                missed_details.push(format!("{}:{nc_id} ({latest})", spec.cx_id));
            }
            _ => {
                never_run_count += 1;
                if !is_built {
                    pending_count += 1;
                }
            }
        }
        let slug_val = spec.slug.unwrap_or("-");
        println!(
            "REFLEX_CX_CONTROL seed={} slug={} control={} plant={} bead={} milestone={} state={} latest={} gates={}",
            spec.cx_id,
            slug_val,
            nc_id,
            spec.plant_id,
            spec.planting_bead,
            spec.planting_milestone,
            state_label,
            latest,
            spec.gates.join(",")
        );
    }

    let gates_csv: Vec<&str> = gates_touched.into_iter().collect();
    println!(
        "REFLEX_CX_SUMMARY entries=21 plants=21 caught={} missed={} never_run={} pending={} gates={} cx_blake3={} ctrl1_blake3={} ctrl2_blake3={}",
        caught_count,
        missed_count,
        never_run_count,
        pending_count,
        gates_csv.join(","),
        cx_hash,
        ctrl_hash_1,
        ctrl_hash_2
    );
    assert!(
        missed_details.is_empty(),
        "control-missed: Reflex control history reported missed control(s): {}",
        missed_details.join(", ")
    );
}
