#![deny(unsafe_code)]

//! Mutation-control routing, manifest feature verification, and `cargo test`
//! invocation (`N38b-04`).
//!
//! Enforces:
//! - A `mutation` control is built with **exactly** the feature its record names
//!   (`cx-262` for a seeded control, `nc-<nnnn>` for one registered directly),
//!   one control per build.
//! - A control whose target is a law suite (`crates/<crate>/tests/laws_c<nn>.rs`)
//!   is built in its owning crate via `cargo test -p <crate> --features <feature> --test laws_c<nn>`
//!   (the `frob-conformance` and `frob-cert` crates also require `gauntlet-mutations`).
//! - CX-106 selects exactly the unknown-kind regression in the certificate schema suite.
//! - A control whose target names an annex workspace is routed through `DRIVERS`
//!   (or reported `stale` if none is registered).
//! - Always invokes `cargo` through PATH (`rch` build offload), never by absolute path.

use std::collections::BTreeSet;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use frob_core::testkit::prop::MAX_SHRINK_STEPS;
use frob_core::testkit::registry::{Control, RelationRow, Relations};

use super::{ControlEval, ControlLine, ControlStatus, detect_annex_workspace};
use crate::relations;
use crate::tiers::{GauntletReceipt, Tier, read_and_verify_receipt};

/// Set only on the Cargo invocation that reruns a tier's entries under a mutant.
pub(crate) const MUTATION_CHILD: &str = "FROB_MUTATION_CHILD";

/// Resolved execution route for one `mutation` control.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MutationRoute {
    /// Build a tier target of `frob-conformance` with `--features gauntlet-mutations,<crate>/<feature>`.
    WorkspaceTier {
        crate_name: String,
        feature: String,
        tier_target: String,
        gate_filter: String,
    },
    /// Build a law suite `tests/laws_c<nn>.rs` in its owning crate without `gauntlet-mutations`
    /// (unless `crate_name == "frob-conformance"`).
    LawSuite {
        crate_name: String,
        feature: String,
        test_target: String,
        test_name: Option<String>,
    },
    /// Target belongs to an annex workspace dispatched through `control_runner::DRIVERS`.
    Annex { workspace: String, target: String },
    /// M0 host stand-in inside `frob-conformance` before the owning M1 crate exists.
    HostStandIn { crate_name: String, feature: String },
}

/// Parsed law-suite target descriptor (`crates/<crate>/tests/laws_c<nn>.rs[::test_fn]`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LawSuiteSpec {
    pub crate_name: String,
    pub test_target: String,
    pub test_name: Option<String>,
}

/// Parse a law-suite target path or module reference into `(crate_name, test_target, test_name)`.
///
/// Accepts:
/// - `crates/<crate>/tests/laws_c<nn>.rs`
/// - `crates/<crate>/tests/laws_c<nn>.rs::<test_fn>`
/// - `<crate>::tests::laws_c<nn>` or `<crate>::tests::laws_c<nn>::<test_fn>`
#[must_use]
pub fn parse_law_suite_target(target: &str) -> Option<LawSuiteSpec> {
    let trimmed = target.trim();

    if let Some(rest) = trimmed.strip_prefix("crates/") {
        let (path_part, test_name) = match rest.split_once("::") {
            Some((p, t)) => (
                p.trim(),
                Some(t.trim().to_owned()).filter(|s| !s.is_empty()),
            ),
            None => (rest, None),
        };
        let (crate_dir, tail) = path_part.split_once("/tests/")?;
        let stem = tail.strip_suffix(".rs")?;
        if is_law_suite_stem(stem) && !crate_dir.is_empty() {
            return Some(LawSuiteSpec {
                crate_name: crate_dir.replace('_', "-"),
                test_target: stem.to_owned(),
                test_name,
            });
        }
        return None;
    }

    let segs: Vec<&str> = trimmed.split("::").collect();
    if segs.len() >= 3 && segs[1] == "tests" && is_law_suite_stem(segs[2]) {
        let test_name = if segs.len() >= 4 {
            Some(segs[3..].join("::"))
        } else {
            None
        };
        return Some(LawSuiteSpec {
            crate_name: segs[0].trim().replace('_', "-"),
            test_target: segs[2].to_owned(),
            test_name,
        });
    }

    None
}

fn is_law_suite_stem(stem: &str) -> bool {
    let Some(digits) = stem.strip_prefix("laws_c") else {
        return false;
    };
    !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
}

/// Resolve the exact `(crate_name, feature_name)` pair from a control's `target` and `feature`.
///
/// Preserves the exact feature spelling written in `control.feature` (e.g. `cx-262`
/// or `nc-0399`); never rewrites a plant feature name to `nc-<nnnn>`.
pub fn resolve_crate_and_feature(control: &Control) -> Result<(String, String), String> {
    let raw_feat = control
        .feature
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| format!("mutation control `{}` lacks `feature` field", control.id))?;

    if let Some((c, f)) = raw_feat.split_once('/') {
        let cn = c.trim().replace('_', "-");
        let fnm = f.trim().to_owned();
        if cn.is_empty() || fnm.is_empty() {
            return Err(format!(
                "malformed crate/feature `{raw_feat}` on control `{}`",
                control.id
            ));
        }
        return Ok((cn, fnm));
    }

    // CX-037 retains the original port construction's unqualified plant.
    if control.target == "SPEC-C-12:cx-037" && raw_feat == "cx-037" {
        return Ok(("frob-design".to_owned(), raw_feat.to_owned()));
    }
    // These catalogue targets name mechanisms in prose. Route the exact
    // plant, including its original feature, without rewriting seeded rows.
    let owner = match (control.seed.as_str(), raw_feat, control.target.as_str()) {
        ("CX-200", "sched-every-13th", target)
            if target.starts_with("frob-sensorium clock contract (BD-078)") =>
        {
            Some("frob-sense")
        }
        ("CX-368", "normalizer-in-segment", "the observation normalizer")
        | ("CX-372", "chol-scale-by-ten", "the diagonal scaling K-scale") => {
            Some("frob-conformance")
        }
        ("CX-371", "sequential-stream", "the stream keying of frob-core") => Some("frob-core"),
        _ => None,
    };
    if let Some(owner) = owner {
        return Ok((owner.to_owned(), raw_feat.to_owned()));
    }
    if let Some(law) = parse_law_suite_target(&control.target) {
        return Ok((law.crate_name, raw_feat.to_owned()));
    }

    let target_crate = control
        .target
        .split("::")
        .next()
        .unwrap_or("")
        .trim()
        .replace('_', "-");
    if target_crate.is_empty() || target_crate.contains(':') {
        return Err(format!(
            "cannot infer owning crate from target `{}` on control `{}`",
            control.target, control.id
        ));
    }
    Ok((target_crate, raw_feat.to_owned()))
}

/// Resolve the execution route for a `mutation` control.
pub fn resolve_mutation_route(
    workspace_root: &Path,
    control: &Control,
    gate_id: &str,
    tier_target: &str,
    allow_m0_host_standin: bool,
) -> Result<MutationRoute, String> {
    if let Some(ws) = detect_annex_workspace(&control.target) {
        return Ok(MutationRoute::Annex {
            workspace: ws,
            target: control.target.clone(),
        });
    }

    let (crate_name, feature) = resolve_crate_and_feature(control)?;

    if gate_id == relations::GATE {
        let (rows, _) = Relations::load(workspace_root).map_err(|e| e.to_string())?;
        let mut parents = rows.all().iter().filter(|r| {
            r.mutations
                .iter()
                .any(|m| m.control == control.id && m.feature == feature)
        });
        let row = parents
            .next()
            .ok_or_else(|| format!("reason=control-without-relation {}", control.id))?;
        if parents.next().is_some() {
            return Err(format!("ambiguous G3 plant {}", control.id));
        }
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g3_metamorphic".to_owned(),
            gate_filter: format!("mutant:{}", row.id),
        });
    }

    // The same projector is covered from multiple tiers and gates.
    // Re-run the labelled G1 oracle even for a caller in G0 or G3.
    if crate_name == "frob-conformance"
        && matches!(
            (control.target.as_str(), feature.as_str()),
            ("SPEC-C-09:ka-067", "ka-067") | ("N13-14:cx-122", "cx-122") | ("N13-18:M8", "M8")
        )
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g1_known_answers".to_owned(),
            gate_filter: "GATE-MARROW-02".to_owned(),
        });
    }

    // The plants keep their catalogue identifiers. The law targets are
    // separate from the G0/G1/G3 known-answer carriers.
    if crate_name == "frob-algebra"
        && matches!(feature.as_str(), "ka-043" | "ka-044" | "ka-045" | "ka-046")
        && control.target == format!("SPEC-C-03:{feature}")
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c03".to_owned(),
            test_name: None,
        });
    }
    if crate_name == "frob-algebra"
        && matches!(
            feature.as_str(),
            "ka-066" | "ka-068" | "ka-069" | "ka-070" | "ka-071" | "cx-032"
        )
        && control.target == format!("SPEC-C-09:{feature}")
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c09".to_owned(),
            test_name: None,
        });
    }

    if crate_name == "frob-algebra" && control.target == format!("SPEC-C-06:{feature}") {
        let test = match feature.as_str() {
            "ka-055" | "cx-026" => "s7_pyramid_excess",
            "ka-056" => "s1_projection_three_cases_exact",
            "negative-curvature" => "s4_hessian_psd",
            "ka-057" => "s6_factor_reuse_bound",
            _ => return Err(format!("unknown C-06 control {feature}")),
        };
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "laws_c06".to_owned(),
            test_name: Some(test.to_owned()),
        });
    }

    if crate_name == "frob-design" {
        let test = match (control.target.as_str(), feature.as_str()) {
            ("N10a-11:ka-077", "ka-077") => Some("b3_divergent_loop"),
            ("N10a-11:ka-079", "ka-079") => Some("b6_controls"),
            ("N10a-11:ka-080", "ka-080") => Some("b5_two_finger_bus"),
            ("SPEC-C-12:cx-037", "cx-037") => Some("b8_hash_only_reuse_refused"),
            _ => None,
        };
        if let Some(name) = test {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: "laws_c12_budget".to_owned(),
                test_name: Some(name.to_owned()),
            });
        }
    }

    // CX-106 lives in the schema integration suite, outside the G0 law suites.
    if control.target == "frob-cert::tests::schema::unknown_kind_consistent_hashes_rejects"
        && crate_name == "frob-cert"
        && feature == "shortcut-accept-on-hashes"
    {
        return Ok(MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target: "schema".to_owned(),
            test_name: Some("unknown_kind_consistent_hashes_rejects".to_owned()),
        });
    }
    if let Some(law) = parse_law_suite_target(&control.target) {
        return Ok(MutationRoute::LawSuite {
            crate_name: law.crate_name,
            feature,
            test_target: law.test_target,
            test_name: law.test_name,
        });
    }

    // Thesis known-answer mutations (`N00-33`, `KA-009`..`KA-016`): target the exact
    // row inside `g1_known_answers` with `-- <KA-nnn>`.
    if crate_name == "frob-conformance"
        && control
            .target
            .starts_with("frob-conformance::thesis::calc::")
        && control.seed.starts_with("KA-")
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g1_known_answers".to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // N38b-30 Conventions, Lemma, Marrow, and Skeleton controls (NC-1871..NC-1908):
    // route `frob-cert` mutations to their exact auditor test suites, `frob-lie` mutations
    // (`cx-100`, `group-inverse`) to `g0_laws`, and `frob-conformance` mutations to their
    // row's exact tier (`g0_laws`, `g1_known_answers`, or `g3_metamorphic`).
    if crate_name == "frob-cert" {
        let cert_route = match (control.seed.as_str(), feature.as_str()) {
            ("KA-222", "nc-skip-key-order") => {
                Some(("json_and_rational", Some("json_canonical_roundtrip")))
            }
            ("KA-223", "nc-blake3-fixed-counter") => {
                Some(("blake3_vectors", Some("blake3_vectors")))
            }
            ("KA-225", "nc-interval-mul-nearest") => {
                Some(("arithmetic_and_intervals", Some("interval_encloses_exact")))
            }
            _ => None,
        };
        if let Some((test_target, test_name)) = cert_route {
            return Ok(MutationRoute::LawSuite {
                crate_name,
                feature,
                test_target: test_target.to_owned(),
                test_name: test_name.map(str::to_owned),
            });
        }
    }
    if crate_name == "frob-lie"
        && matches!(
            (control.seed.as_str(), feature.as_str()),
            ("KA-196", "cx-100") | ("KA-239", "group-inverse")
        )
    {
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: "g0_laws".to_owned(),
            gate_filter: control.seed.clone(),
        });
    }
    if crate_name == "frob-conformance"
        && (control
            .target
            .starts_with("frob-conformance::known_answers::conventions_to_skeleton_controls::")
            || control.target == "frob-conformance::tiers::builtins::check_level_series_exact"
            || (control.seed == "KA-204" && control.target == "N13-06:closed-closed"))
        && control.seed.starts_with("KA-")
    {
        let resolved_tier = match control.seed.as_str() {
            "KA-198" | "KA-226" | "KA-240" | "KA-241" | "KA-246" | "KA-250" | "KA-255"
            | "KA-257" => "g0_laws",
            "KA-290" => "g2_parity",
            "KA-287" | "KA-288" => "g3_metamorphic",
            "KA-292" => "g4_chaos",
            "KA-203" => "g5_determinism",
            _ => "g1_known_answers",
        };
        return Ok(MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target: resolved_tier.to_owned(),
            gate_filter: control.seed.clone(),
        });
    }

    // M0 host stand-in for NC-0412 (`cx-262`) before `crates/frob-actuate` exists.
    if allow_m0_host_standin
        && control.id == "NC-0412"
        && crate_name == "frob-actuate"
        && feature == "cx-262"
        && find_crate_manifest(workspace_root, "frob-actuate").is_none()
        && find_crate_manifest(workspace_root, "frob-conformance").is_some()
    {
        return Ok(MutationRoute::HostStandIn {
            crate_name: "frob-conformance".to_owned(),
            feature,
        });
    }

    Ok(MutationRoute::WorkspaceTier {
        crate_name,
        feature,
        tier_target: tier_target.to_owned(),
        gate_filter: gate_id.to_owned(),
    })
}

/// Check that `crates/<crate_name>/Cargo.toml` exists under `workspace_root` and
/// declares the exact feature key `exact_feature` under `[features]`.
pub fn check_manifest_declares_feature(
    workspace_root: &Path,
    crate_name: &str,
    exact_feature: &str,
) -> Result<(), String> {
    let manifest_path = find_crate_manifest(workspace_root, crate_name).ok_or_else(|| {
        format!(
            "crate `{crate_name}` manifest not found under `{}` for mutation feature `{exact_feature}`",
            workspace_root.display()
        )
    })?;
    let content = fs::read_to_string(&manifest_path)
        .map_err(|e| format!("failed to read `{}`: {e}", manifest_path.display()))?;
    let declared = parse_manifest_feature_names(&content);
    if declared.contains(exact_feature) {
        Ok(())
    } else {
        Err(format!(
            "mutation feature `{exact_feature}` is not declared in `{}` (declared: {:?})",
            manifest_path.display(),
            declared
        ))
    }
}

/// Inspect the exact `cargo` argument vector for `route` (one control per build).
#[must_use]
pub fn inspect_cargo_args(
    workspace_root: &Path,
    route: &MutationRoute,
    offline: bool,
) -> Vec<String> {
    let manifest = workspace_root.join("Cargo.toml");
    let mut args = vec![
        "test".to_owned(),
        "--manifest-path".to_owned(),
        manifest.to_string_lossy().into_owned(),
    ];
    if offline {
        args.push("--offline".to_owned());
    }
    match route {
        MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            tier_target,
            gate_filter,
        } => {
            args.push("-p".to_owned());
            args.push("frob-conformance".to_owned());
            args.push("--features".to_owned());
            if crate_name == "frob-conformance" {
                args.push(format!("gauntlet-mutations,{feature}"));
            } else {
                args.push(format!("gauntlet-mutations,{crate_name}/{feature}"));
            }
            args.push("--test".to_owned());
            args.push(tier_target.clone());
            if !gate_filter.is_empty() {
                args.push("--".to_owned());
                args.push(gate_filter.clone());
            }
        }
        MutationRoute::LawSuite {
            crate_name,
            feature,
            test_target,
            test_name,
        } => {
            args.push("-p".to_owned());
            args.push(crate_name.clone());
            args.push("--features".to_owned());
            if crate_name == "frob-conformance" || crate_name == "frob-cert" {
                args.push(format!("gauntlet-mutations,{feature}"));
            } else {
                args.push(feature.clone());
            }
            args.push("--test".to_owned());
            args.push(test_target.clone());
            if let Some(tn) = test_name {
                args.push("--".to_owned());
                if crate_name == "frob-cert" {
                    args.push("--exact".to_owned());
                }
                args.push(tn.clone());
            }
        }
        MutationRoute::HostStandIn {
            crate_name,
            feature,
        } => {
            args.push("-p".to_owned());
            args.push(crate_name.clone());
            args.push("--features".to_owned());
            args.push(format!("gauntlet-mutations,{feature}"));
            args.push("--test".to_owned());
            args.push("control_runner".to_owned());
            args.push("--".to_owned());
            args.push("wheel_loop_host_standin_row".to_owned());
        }
        MutationRoute::Annex { .. } => {}
    }
    args
}

// A tier process lasts one selector. For an isolated E2E run, keep the
// compiled dependencies across selectors, never the result of a test.
// Require the run's own target, not a user's global Cargo directory.
fn mutation_target() -> PathBuf {
    if let Ok(run) = env::var("E2E_RUN_ID")
        && !run.is_empty()
        && let Some(parent) = env::var_os("CARGO_TARGET_DIR").map(PathBuf::from)
        && parent.is_absolute()
        && parent
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| name.ends_with(&format!("-{run}")))
        && env::var_os("CARGO_BUILD_BUILD_DIR").is_none_or(|dir| Path::new(&dir) == parent)
    {
        return parent.join("control-runner");
    }
    let base = env::var_os("RCH_TARGET_BASE")
        .or_else(|| env::var_os("TMPDIR"))
        .map(PathBuf::from)
        .unwrap_or_else(env::temp_dir);
    base.join(format!("frob-control-runner-{}", std::process::id()))
}

/// Construct a `std::process::Command` invoking PATH `cargo` (never an absolute path)
/// with an isolated `CARGO_TARGET_DIR`.
#[must_use]
pub fn build_cargo_command(
    workspace_root: &Path,
    route: &MutationRoute,
    target_dir: Option<&Path>,
    offline: bool,
) -> Command {
    let args = inspect_cargo_args(workspace_root, route, offline);
    let mut cmd = Command::new("cargo");
    cmd.args(&args).current_dir(workspace_root);
    let isolated_target = target_dir
        .map(PathBuf::from)
        .unwrap_or_else(mutation_target);
    // E2E lanes set both directories. Inheriting the parent's build directory
    // can block the child on a lock held by the Cargo process waiting for it.
    cmd.env("CARGO_TARGET_DIR", &isolated_target)
        .env("CARGO_BUILD_BUILD_DIR", &isolated_target)
        .env("CARGO_TERM_COLOR", "never");
    if matches!(route, MutationRoute::WorkspaceTier { .. }) {
        cmd.env(MUTATION_CHILD, "1");
    }
    cmd
}

/// Execute a single `mutation` control by building and running its route with `cargo test`.
#[must_use]
pub fn run_mutation_control(
    workspace_root: &Path,
    control: &Control,
    gate_id: &str,
    tier_target: &str,
    target_dir: Option<&Path>,
    offline: bool,
    allow_m0_host_standin: bool,
) -> ControlEval {
    let route = match resolve_mutation_route(
        workspace_root,
        control,
        gate_id,
        tier_target,
        allow_m0_host_standin,
    ) {
        Ok(r) => r,
        Err(why) => return ControlEval::Stale { detail: why },
    };

    match &route {
        MutationRoute::Annex { workspace, .. } => {
            return ControlEval::Stale {
                detail: format!("annex workspace `{workspace}` must run via DRIVERS"),
            };
        }
        MutationRoute::WorkspaceTier {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::LawSuite {
            crate_name,
            feature,
            ..
        }
        | MutationRoute::HostStandIn {
            crate_name,
            feature,
        } => {
            if let Err(why) = check_manifest_declares_feature(workspace_root, crate_name, feature) {
                return ControlEval::Stale { detail: why };
            }
        }
    }

    let mut cmd = build_cargo_command(workspace_root, &route, target_dir, offline);
    let output = match cmd.output() {
        Ok(o) => o,
        Err(e) => {
            return ControlEval::Stale {
                detail: format!("failed to spawn cargo for `{}`: {e}", control.id),
            };
        }
    };

    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    if output.status.success() {
        // A libtest binary whose filter matched zero tests exits 0 with
        // `running 0 tests`; never mistake an empty filter match for a
        // mutant that passed every entry.
        if stdout.lines().any(|line| line.trim() == "running 0 tests") {
            return ControlEval::Stale {
                detail: format!(
                    "mutant build `{}` matched 0 tests under route {route:?} (empty test filter match)",
                    control.id
                ),
            };
        }
        return ControlEval::DidNotFail {
            detail: format!(
                "mutant build `{}` passed all entries under route {route:?}",
                control.id
            ),
        };
    }

    // An unsuccessful build can quote the expected value in a compiler
    // diagnostic. Only a failing test executable can catch the mutation.
    let test_failed = stderr
        .lines()
        .any(|line| line.starts_with("error: test failed"))
        || stdout
            .lines()
            .any(|line| line.starts_with("test result: FAILED."));
    if !test_failed || stderr.contains("empty selection for filter") {
        return ControlEval::Stale {
            detail: format!(
                "mutant {} did not run its test: {stdout}\n{stderr}",
                control.id
            ),
        };
    }

    if let MutationRoute::WorkspaceTier { gate_filter, .. } = &route
        && let Some(id) = gate_filter.strip_prefix("mutant:")
    {
        let Some(filename) = stdout
            .lines()
            .rev()
            .find_map(|s| s.strip_prefix("receipt: "))
            .and_then(|s| Path::new(s).file_name())
        else {
            return ControlEval::Stale {
                detail: format!("reason=mutation-stale {id} missing G3 receipt"),
            };
        };
        // Resolve only the content address beneath the child's configured
        // receipt directory. Never follow a directory printed by a test.
        let directory = env::var_os("FROB_GAUNTLET_RECEIPTS_DIR")
            .filter(|d| !d.is_empty())
            .map_or_else(|| PathBuf::from("target/gauntlet/receipts"), PathBuf::from);
        let (rows, _) = match Relations::load(workspace_root) {
            Ok(registry) => registry,
            Err(e) => {
                return ControlEval::Stale {
                    detail: format!("reason=mutation-stale {id} {e}"),
                };
            }
        };
        let Some(row) = rows.get(id) else {
            return ControlEval::Stale {
                detail: format!("reason=mutation-stale {id} missing relation"),
            };
        };
        return match read_and_verify_receipt(&workspace_root.join(directory).join(filename)) {
            Ok((receipt, _)) => relation_verdict(control, row, &receipt),
            Err(e) => ControlEval::Stale {
                detail: format!("reason=mutation-stale {id} {e}"),
            },
        };
    }

    // Keep runtime panic output from harness=false tiers, excluding build
    // warnings and Cargo's own rerun command from the observable.
    let runtime = stderr
        .rsplit_once("Running ")
        .and_then(|(_, invocation)| invocation.split_once('\n'))
        .map_or(stderr.as_ref(), |(_, rest)| rest)
        .split("error: test failed")
        .next()
        .unwrap_or_default();
    ControlEval::Failed {
        observed: format!("{stdout}\n{runtime}").trim().to_owned(),
    }
}

/// Classify a verified G3 child receipt against its registered plant and sites.
/// Catalogue controls can have several gates and free-form expectations.
#[must_use]
pub fn relation_verdict(
    control: &Control,
    row: &RelationRow,
    receipt: &GauntletReceipt,
) -> ControlEval {
    let id = &row.id;
    let stale = || ControlEval::Stale {
        detail: format!("reason=mutation-stale {id} {}", control.id),
    };
    let Some(feature) = control.feature.as_deref() else {
        return stale();
    };
    if receipt.tier != Tier::G3Metamorphic
        || receipt.filter != format!("mutant:{id}")
        || !receipt.controls.is_empty()
        || !row
            .mutations
            .iter()
            .any(|m| m.control == control.id && m.feature == feature)
    {
        return stale();
    }
    let mut caught = None;
    let mut survived = None;
    let mut missing: BTreeSet<_> = row.sites.iter().map(String::as_str).collect();
    if missing.len() != row.sites.len() {
        return stale();
    }
    for entry in &receipt.entries {
        let site = entry.site.as_str();
        if !missing.remove(site)
            || entry.id != format!("mr:{id}@{site}")
            || entry.synthetic != relations::synthetic_campaign(id)
            || entry.outcome != "fail"
        {
            return stale();
        }
        let Some(count) = entry
            .measured
            .as_ref()
            .filter(|m| {
                m.name == "relation_scenarios"
                    && m.unit == "scenarios"
                    && m.threshold == "violations == 0"
                    && m.parity.is_none()
            })
            .and_then(|m| m.value.parse::<u64>().ok())
            .filter(|&n| n <= relations::MUTATION_LIMIT)
        else {
            return stale();
        };
        let Some(diff) = entry.first_diff.as_deref() else {
            return stale();
        };
        if count > 0
            && diff == format!("reason=mutation-survived {id} feature={feature} scenarios={count}")
        {
            survived = Some(diff);
        } else if let Some(witness) = diff.strip_prefix(&format!(
            "{id} reports at least one violation feature={feature} "
        )) {
            // relations::run counts fresh cases up to and including the
            // violation. Only replay of a saved case can precede case zero.
            let Some((location, detail)) = witness.split_once(": ") else {
                return stale();
            };
            let valid = if count == 0 {
                location
                    .strip_prefix("regression=")
                    .is_some_and(|s| s.parse::<usize>().is_ok())
            } else {
                location
                    .strip_prefix(&format!("case={} shrink_steps=", count - 1))
                    .is_some_and(|s| s.parse::<usize>().is_ok_and(|n| n <= MAX_SHRINK_STEPS))
            };
            if !valid || detail.trim().is_empty() {
                return stale();
            }
            caught = Some(diff);
        } else {
            return stale();
        }
    }
    // One site's result cannot stand for another site's missing run.
    if !missing.is_empty() {
        return stale();
    }
    if let Some(diff) = survived {
        return ControlEval::DidNotFail {
            detail: diff.to_owned(),
        };
    }
    match caught {
        Some(diff) => ControlEval::DriverLine(ControlLine::new(
            control,
            relations::GATE,
            ControlStatus::Caught,
            diff,
            "registered G3 violation",
        )),
        None => stale(),
    }
}

/// Locate `crates/<crate_name>/Cargo.toml` (or workspace member manifest with `[package].name`).
#[must_use]
pub fn find_crate_manifest(workspace_root: &Path, crate_name: &str) -> Option<PathBuf> {
    let direct = workspace_root
        .join("crates")
        .join(crate_name)
        .join("Cargo.toml");
    if direct.is_file() {
        return Some(direct);
    }
    let root_manifest = workspace_root.join("Cargo.toml");
    if root_manifest.is_file()
        && let Ok(txt) = fs::read_to_string(&root_manifest)
        && parse_manifest_package_name(&txt).as_deref() == Some(crate_name)
    {
        return Some(root_manifest);
    }
    let crates_dir = workspace_root.join("crates");
    let rd = fs::read_dir(crates_dir).ok()?;
    let mut dirs: Vec<_> = rd.flatten().map(|e| e.path()).collect();
    dirs.sort();
    for dir in dirs {
        let m = dir.join("Cargo.toml");
        if !m.is_file() {
            continue;
        }
        if let Ok(txt) = fs::read_to_string(&m)
            && parse_manifest_package_name(&txt).as_deref() == Some(crate_name)
        {
            return Some(m);
        }
    }
    None
}

pub(crate) fn parse_manifest_package_name(content: &str) -> Option<String> {
    let mut in_pkg = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_pkg = line == "[package]";
            continue;
        }
        if in_pkg
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == "name"
        {
            return Some(v.trim().trim_matches('"').trim_matches('\'').to_owned());
        }
    }
    None
}

pub(crate) fn parse_manifest_feature_names(content: &str) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    let mut in_features = false;
    for raw in content.lines() {
        let line = strip_toml_comment(raw).trim();
        if line.is_empty() {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            in_features = line == "[features]";
            continue;
        }
        if in_features && let Some((k, _)) = line.split_once('=') {
            let key = k.trim().trim_matches('"').trim_matches('\'');
            if !key.is_empty() {
                names.insert(key.to_owned());
            }
        }
    }
    names
}

pub(crate) fn strip_toml_comment(line: &str) -> &str {
    let (mut in_dq, mut in_sq, mut esc) = (false, false, false);
    for (i, b) in line.bytes().enumerate() {
        if esc {
            esc = false;
            continue;
        }
        if in_dq {
            if b == b'\\' {
                esc = true;
            } else if b == b'"' {
                in_dq = false;
            }
        } else if in_sq {
            if b == b'\'' {
                in_sq = false;
            }
        } else if b == b'"' {
            in_dq = true;
        } else if b == b'\'' {
            in_sq = true;
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}
