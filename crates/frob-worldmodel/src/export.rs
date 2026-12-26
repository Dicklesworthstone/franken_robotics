//! Canonical Partner Audit Bundle Exporter (`UWM-02`, schema `frob.nexar.audit/1`).
//!
//! Exports a reproducible, privacy-safe JSON + Markdown audit bundle combining:
//! - Model identity (`WeightId`) and license record
//! - Physics-lawfulness audit results across scenarios
//! - Latent-physics SVD/ridge decodability matrix + shuffled null control
//! - Tail Hypothesis T1 local yaw equivariance verdict
//! - Optional linked `.fwpatch` surgical patch IDs
//! - Constant-`false` `frob.authorization/1` flags (`FROB-REF-512`)
//! - Strict `private:*` zero-PII / zero-raw-frame enforcement (`FROB-REF-518`)
//!
//! Determinism D0; zero `unsafe`.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use frob_core::json::{Limits, admit};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;
use crate::license::{
    DatasetScope, WmMark, enforce_privacy_quarantine, private_text_category,
    redact_private_metadata, redact_private_text,
};
use crate::physics_audit::PhysicsLawfulnessScore;
use crate::probe::{LatentProbeReport, YawEquivarianceReport};

/// Pilot pre-registration summary embedded in `frob.nexar.audit/1` (`UWM-02` §3/§5).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportPilotSummary {
    pub id: String,
    pub protocol_blake3: String,
    pub verdict: String,
}

/// Scalar columns available to an export. The registered wm.audit-physics
/// result reports a stop flag but no stopping-distance measurement.
#[derive(Debug, Clone)]
pub struct ExportPhysicsScenario {
    pub trajectory_id: String,
    pub mu: f64,
    pub max_friction_violation_mps2: f64,
    pub max_curvature_violation_inv_m: f64,
    pub stopping_distance_shortfall_m: Option<f64>,
    pub impossible_stop: bool,
    pub phantom_cornering: bool,
    pub ackermann_infeasible: bool,
}

impl From<&PhysicsLawfulnessScore> for ExportPhysicsScenario {
    fn from(score: &PhysicsLawfulnessScore) -> Self {
        Self {
            trajectory_id: score.trajectory_id.clone(),
            mu: score.mu,
            max_friction_violation_mps2: score.max_friction_violation_mps2,
            max_curvature_violation_inv_m: score.max_curvature_violation_inv_m,
            stopping_distance_shortfall_m: Some(score.stopping_distance_shortfall_m),
            impossible_stop: score.impossible_stop,
            phantom_cornering: score.phantom_cornering,
            ackermann_infeasible: score.ackermann_infeasible,
        }
    }
}

/// Interim export-door options checked in `N37-18` door order (`UWM-02` §5):
/// authorization flags (`FROB-REF-512`) BEFORE privacy content screen (`FROB-REF-518`).
#[derive(Debug, Clone, Default)]
pub struct ExportDoorOptions {
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
    pub pilot: Option<ExportPilotSummary>,
    pub controls: BTreeMap<String, String>,
    pub lineage_notes: Vec<String>,
    /// Report rows supplied instead of complete in-process physics scores.
    pub reported_scenarios: Vec<ExportPhysicsScenario>,
}

/// Input descriptor for `wm.export-audit` (`frob.nexar.audit/1`).
#[derive(Debug, Clone)]
pub struct PartnerAuditBundleInput {
    pub model_id: String,
    pub model_weight_id: WeightId,
    pub license_id: String,
    pub dataset_scope: DatasetScope,
    pub physics_scores: Vec<PhysicsLawfulnessScore>,
    pub probe_reports: Vec<LatentProbeReport>,
    pub yaw_t1_report: Option<YawEquivarianceReport>,
    pub linked_patch_ids: Vec<String>,
    pub metadata: BTreeMap<String, String>,
    pub contains_raw_frames: bool,
    pub contains_derived_tensors: bool,
    pub redact_private: bool,
}

impl PartnerAuditBundleInput {
    /// Display labels can become digest tokens. Replacing identities would
    /// change the provenance of the report, so refuse those in either mode.
    fn display_label<'a>(
        &self,
        text: &'a str,
        pointer: &str,
    ) -> Result<Cow<'a, str>, WorldModelError> {
        if self.dataset_scope.is_private()
            && let Some(category) = private_text_category(text)
        {
            if self.redact_private {
                return Ok(Cow::Owned(redact_private_text(text)));
            }
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: pointer.to_owned(),
                category: category.to_owned(),
            });
        }
        Ok(Cow::Borrowed(text))
    }

    fn check_private_identities(&self, opts: &ExportDoorOptions) -> Result<(), WorldModelError> {
        let check = |text: &str, pointer: &str| {
            if let Some(category) = private_text_category(text) {
                return Err(WorldModelError::PrivacyFrameLeak {
                    pointer: pointer.to_owned(),
                    category: category.to_owned(),
                });
            }
            Ok(())
        };
        if let Some(ns) = self.dataset_scope.private_namespace() {
            check(ns, "/export/dataset_scope")?;
        }
        check(&self.model_id, "/export/model_id")?;
        check(&self.license_id, "/export/license_id")?;
        for id in &self.linked_patch_ids {
            check(id, "/export/linked_wsp_patches")?;
        }
        if let Some(p) = &opts.pilot {
            check(&p.id, "/export/pilot/id")?;
            check(&p.protocol_blake3, "/export/pilot/protocol_blake3")?;
        }
        Ok(())
    }
}

/// Materialized canonical `frob.nexar.audit/1` bundle with BLAKE3 integrity digest and lineage mark.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedAuditBundle {
    pub bundle_digest_hex: String,
    pub json_body: String,
    pub markdown_report: String,
    pub mark: WmMark,
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
}

/// Build a canonical, privacy-safe `frob.nexar.audit/1` bundle with default door options.
///
/// Refuses unredacted `private:*` frame blobs, EXIF/GPS keys, host paths, or private-lineage
/// derived tensors with `FROB-REF-518`.
pub fn build_partner_audit_bundle(
    input: &PartnerAuditBundleInput,
) -> Result<ExportedAuditBundle, WorldModelError> {
    build_partner_audit_bundle_with_options(input, &ExportDoorOptions::default())
}

/// Build a canonical, privacy-safe `frob.nexar.audit/1` bundle enforcing `N37-18` interim door order:
/// 1. Authorization flags must all be `false` (`FROB-REF-512`), checked FIRST.
/// 2. Privacy quarantine screen (`FROB-REF-518`), checked SECOND.
pub fn build_partner_audit_bundle_with_options(
    input: &PartnerAuditBundleInput,
    opts: &ExportDoorOptions,
) -> Result<ExportedAuditBundle, WorldModelError> {
    // Door-order check #1: authorization flags (`FROB-REF-512`) MUST run before privacy (`FROB-REF-518`).
    if opts.execution_authorized || opts.hardware_safety_signoff || opts.sim_to_real_certified {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "frob.authorization/1 requires execution_authorized=false, hardware_safety_signoff=false, sim_to_real_certified=false".to_owned(),
        });
    }

    let bundle_mark = WmMark::from_scope_and_licence(&input.dataset_scope, Some(&input.license_id));

    // Door-order check #2: privacy content screen (`FROB-REF-518`).
    let mut clean_meta = Cow::Borrowed(&input.metadata);
    let mut clean_controls = Cow::Borrowed(&opts.controls);
    if input.dataset_scope.is_private() {
        if input.contains_raw_frames {
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: "/export/raw_frames".to_owned(),
                category: "private-frame-blob".to_owned(),
            });
        }
        if input.contains_derived_tensors {
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: "/export/redaction".to_owned(),
                category: "private-derived-tensor".to_owned(),
            });
        }
        input.check_private_identities(opts)?;
        if input.redact_private {
            clean_meta = Cow::Owned(redact_private_metadata(&input.metadata));
            clean_controls = Cow::Owned(redact_private_metadata(&opts.controls));
        } else {
            enforce_privacy_quarantine(&input.dataset_scope, &input.metadata, false)?;
            enforce_privacy_quarantine(&input.dataset_scope, &opts.controls, false)?;
        }
    }
    let clean_lineage_notes = opts
        .lineage_notes
        .iter()
        .map(|note| input.display_label(note, "/export/lineage_notes"))
        .collect::<Result<Vec<_>, _>>()?;
    let pilot = match &opts.pilot {
        Some(p) => Some((p, input.display_label(&p.verdict, "/export/pilot/verdict")?)),
        None => None,
    };

    let physics: Cow<'_, [ExportPhysicsScenario]> = if input.physics_scores.is_empty() {
        Cow::Borrowed(&opts.reported_scenarios)
    } else if opts.reported_scenarios.is_empty() {
        Cow::Owned(
            input
                .physics_scores
                .iter()
                .map(ExportPhysicsScenario::from)
                .collect(),
        )
    } else {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "conflicting physics scores and reported scenarios".to_owned(),
        });
    };
    let total_scenarios = physics.len();
    let impossible_stop_count = physics.iter().filter(|s| s.impossible_stop).count();
    let phantom_cornering_count = physics.iter().filter(|s| s.phantom_cornering).count();
    let ackermann_infeasible_count = physics.iter().filter(|s| s.ackermann_infeasible).count();

    // JSON and Markdown must use the same screened labels. Borrow the
    // scalar records so private probe weights never need to be copied.
    let mut scenarios = Vec::with_capacity(total_scenarios);
    for s in physics.iter() {
        let id = input.display_label(&s.trajectory_id, "/export/physics_scores/trajectory_id")?;
        let nonnegative = |v: f64| v.is_finite() && v >= 0.0;
        if id.trim().is_empty()
            || !s.mu.is_finite()
            || s.mu <= 0.0
            || !nonnegative(s.max_curvature_violation_inv_m)
            || !nonnegative(s.max_friction_violation_mps2)
            || !s.stopping_distance_shortfall_m.is_none_or(nonnegative)
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "invalid physics scenario identifier or measurement".to_owned(),
            });
        }
        scenarios.push((s, id));
    }
    let mut probes = Vec::with_capacity(input.probe_reports.len());
    for p in &input.probe_reports {
        let layer = input.display_label(&p.layer_name, "/export/probe_reports/layer")?;
        let variable = input.display_label(&p.variable_name, "/export/probe_reports/variable")?;
        let unit = input.display_label(&p.unit, "/export/probe_reports/unit")?;
        if !(p.best_alpha.is_finite()
            && p.held_out_r2.is_finite()
            && p.held_out_rmse.is_finite()
            && p.shuffled_control_r2.is_finite())
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("non-finite probe metric in `{layer}` / `{variable}`"),
            });
        }
        probes.push((p, layer, variable, unit));
    }
    let yaw = if let Some(t1) = &input.yaw_t1_report {
        let layer = input.display_label(&t1.layer_name, "/export/yaw_t1_report/layer")?;
        if !(t1.normalized_residual.is_finite() && t1.yaw_delta_deg.is_finite()) {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("non-finite T1 yaw metric in layer `{layer}`"),
            });
        }
        Some((t1, layer))
    } else {
        None
    };

    let fmt_dec = |v: f64, prec: usize| -> String {
        let s = format!("{v:.prec$}");
        // Strip negative sign from formatted zeros (e.g. `-1e-9` formatted as `-0.000000`),
        // because canonical JSON admission (`frob_core::json::admit`) forbids `-0`.
        if let Some(rest) = s.strip_prefix('-')
            && rest.bytes().all(|b| b == b'0' || b == b'.')
        {
            rest.to_owned()
        } else {
            s
        }
    };

    let scores_json: Vec<String> = scenarios
        .iter()
        .map(|(s, id)| {
            format!(
                r#"{{"ackermann_infeasible":{},"impossible_stop":{},"max_curvature_violation_inv_m":{},"max_friction_violation_mps2":{},"mu":{},"phantom_cornering":{},"stopping_distance_shortfall_m":{},"trajectory_id":"{}"}}"#,
                s.ackermann_infeasible,
                s.impossible_stop,
                fmt_dec(s.max_curvature_violation_inv_m, 6),
                fmt_dec(s.max_friction_violation_mps2, 6),
                fmt_dec(s.mu, 4),
                s.phantom_cornering,
                s.stopping_distance_shortfall_m.map_or_else(|| "null".to_owned(), |v| fmt_dec(v, 6)),
                esc(id),
            )
        })
        .collect();

    let probes_json: Vec<String> = probes
        .iter()
        .map(|(p, layer, variable, unit)| {
            format!(
                r#"{{"best_alpha":{},"held_out_r2":{},"held_out_rmse":{},"layer":"{}","shuffled_control_r2":{},"test_clips":{},"train_clips":{},"unit":"{}","variable":"{}"}}"#,
                fmt_dec(p.best_alpha, 6),
                fmt_dec(p.held_out_r2, 6),
                fmt_dec(p.held_out_rmse, 6),
                esc(layer),
                fmt_dec(p.shuffled_control_r2, 6),
                p.test_clips,
                p.train_clips,
                esc(unit),
                esc(variable),
            )
        })
        .collect();

    let t1_json = match &yaw {
        Some((t1, layer)) => format!(
            r#"{{"layer":"{}","normalized_residual":{},"verdict":"{:?}","yaw_delta_deg":{}}}"#,
            esc(layer),
            fmt_dec(t1.normalized_residual, 6),
            t1.verdict,
            fmt_dec(t1.yaw_delta_deg, 3)
        ),
        None => "null".to_owned(),
    };

    let patches_json: Vec<String> = input
        .linked_patch_ids
        .iter()
        .map(|p| format!("\"{}\"", esc(p)))
        .collect();

    let meta_json: Vec<String> = clean_meta
        .iter()
        .map(|(k, v)| format!("\"{}\":\"{}\"", esc(k), esc(v)))
        .collect();

    let controls_json: Vec<String> = clean_controls
        .iter()
        .map(|(k, v)| format!("\"{}\":\"{}\"", esc(k), esc(v)))
        .collect();

    let lineage_json: Vec<String> = clean_lineage_notes
        .iter()
        .map(|n| format!("\"{}\"", esc(n)))
        .collect();

    let mark_lics: Vec<String> = bundle_mark
        .licences
        .iter()
        .map(|l| format!("\"{}\"", esc(l)))
        .collect();
    let mark_priv: Vec<String> = bundle_mark
        .private_namespaces
        .iter()
        .map(|ns| format!("\"{}\"", esc(ns)))
        .collect();
    let mark_json = format!(
        r#"{{"licences":[{}],"private_namespaces":[{}]}}"#,
        mark_lics.join(","),
        mark_priv.join(",")
    );

    let pilot_json = match &pilot {
        Some((p, verdict)) => format!(
            r#"{{"id":"{}","protocol_blake3":"{}","verdict":"{}"}}"#,
            esc(&p.id),
            esc(&p.protocol_blake3),
            esc(verdict)
        ),
        None => "null".to_owned(),
    };

    let json_body = format!(
        concat!(
            "{{",
            "\"authorization\":{{\"execution_authorized\":false,\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}},",
            "\"claim_product\":{{\"determinism\":\"D0\",\"evidence\":\"Tested\",\"reality\":\"no-claim\"}},",
            "\"controls\":{{{}}},",
            "\"dataset_scope\":\"{}\",",
            "\"latent_decodability_matrix\":[{}],",
            "\"license_id\":\"{}\",",
            "\"lineage_notes\":[{}],",
            "\"linked_wsp_patches\":[{}],",
            "\"mark\":{},",
            "\"metadata\":{{{}}},",
            "\"model_id\":\"{}\",",
            "\"model_weight_id\":\"{}\",",
            "\"physics_lawfulness_summary\":{{\"ackermann_infeasible_count\":{},\"impossible_stop_count\":{},\"phantom_cornering_count\":{},\"scenarios\":[{}],\"total_scenarios\":{}}},",
            "\"pilot\":{},",
            "\"schema\":\"frob.nexar.audit/1\",",
            "\"tail_hypothesis_t1_yaw_residual\":{}",
            "}}"
        ),
        controls_json.join(","),
        esc(&input.dataset_scope.as_str()),
        probes_json.join(","),
        esc(&input.license_id),
        lineage_json.join(","),
        patches_json.join(","),
        mark_json,
        meta_json.join(","),
        esc(&input.model_id),
        esc(input.model_weight_id.as_str()),
        ackermann_infeasible_count,
        impossible_stop_count,
        phantom_cornering_count,
        scores_json.join(","),
        total_scenarios,
        pilot_json,
        t1_json,
    );

    // Self-verify JSON admission before returning.
    admit(json_body.as_bytes(), &Limits::default()).map_err(|e| {
        WorldModelError::ManifestCorrupt {
            detail: format!("exported audit JSON failed admission: {e}"),
        }
    })?;

    let bundle_digest_hex = domain_hash_hex("frob.nexar.audit/1", json_body.as_bytes());

    let mut md = String::new();
    md.push_str("# FrankenRobotics World-Model Physics & Latent Audit (`frob.nexar.audit/1`)\n\n");
    md.push_str(&format!("- **Model ID:** `{}`\n", input.model_id));
    md.push_str(&format!(
        "- **Model WeightId:** `{}`\n",
        input.model_weight_id.as_str()
    ));
    md.push_str(&format!("- **License:** `{}`\n", input.license_id));
    md.push_str(&format!(
        "- **Dataset Scope:** `{}`\n",
        input.dataset_scope.as_str()
    ));
    md.push_str(&format!("- **Bundle BLAKE3:** `b3:{bundle_digest_hex}`\n"));
    md.push_str("- **Authorization:** `execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`\n\n");

    md.push_str("## Physics-Lawfulness Summary\n\n");
    md.push_str(&format!(
        "- Scenarios audited: **{total_scenarios}** | Impossible stops: **{impossible_stop_count}** | Phantom cornering: **{phantom_cornering_count}** | Ackermann infeasible: **{ackermann_infeasible_count}**\n\n"
    ));
    if !scenarios.is_empty() {
        md.push_str("| Scenario | mu | Max Friction Viol (m/s^2) | Max Curv Viol (1/m) | Impossible Stop | Phantom Cornering | Ackermann Infeasible | Stop Shortfall (m) |\n");
        md.push_str("|---|---:|---:|---:|---|---|---|---:|\n");
        for (s, id) in &scenarios {
            md.push_str(&format!(
                "| `{}` | {:.2} | {:.4} | {:.4} | {} | {} | {} | {} |\n",
                id,
                s.mu,
                s.max_friction_violation_mps2,
                s.max_curvature_violation_inv_m,
                s.impossible_stop,
                s.phantom_cornering,
                s.ackermann_infeasible,
                s.stopping_distance_shortfall_m
                    .map_or_else(|| "n/a".to_owned(), |v| format!("{v:.4}"))
            ));
        }
        md.push('\n');
    }

    if !probes.is_empty() {
        md.push_str("## Latent Physics Decodability (Clip-Grouped SVD Ridge)\n\n");
        md.push_str("| Layer | Variable | Unit | Held-Out R^2 | RMSE | Shuffled Control R^2 |\n");
        md.push_str("|---|---|---|---:|---:|---:|\n");
        for (p, layer, variable, unit) in &probes {
            md.push_str(&format!(
                "| `{}` | `{}` | `{}` | {:.4} | {:.4} | {:.4} |\n",
                layer, variable, unit, p.held_out_r2, p.held_out_rmse, p.shuffled_control_r2
            ));
        }
        md.push('\n');
    }

    if let Some((t1, layer)) = &yaw {
        md.push_str("## Tail Hypothesis T1 (Local Yaw Equivariance)\n\n");
        md.push_str(&format!(
            "- Layer `{}` at `{:.1} deg`: normalized Procrustes residual = **{:.4}** (`{:?}`)\n\n",
            layer, t1.yaw_delta_deg, t1.normalized_residual, t1.verdict
        ));
    }

    if pilot.is_some() || !clean_controls.is_empty() {
        md.push_str("## Pilot Pre-Registration & Controls\n\n");
        if let Some((p, verdict)) = &pilot {
            md.push_str(&format!(
                "- **Pilot:** `{}` (`{}`) — verdict: `{}`\n",
                p.id, p.protocol_blake3, verdict
            ));
        }
        for (k, v) in clean_controls.iter() {
            md.push_str(&format!("- **{k}:** `{v}`\n"));
        }
        md.push('\n');
    }

    if !clean_lineage_notes.is_empty() {
        md.push_str("## Lineage Notes\n\n");
        for note in &clean_lineage_notes {
            md.push_str(&format!("- {note}\n"));
        }
        md.push('\n');
    }

    Ok(ExportedAuditBundle {
        bundle_digest_hex,
        json_body,
        markdown_report: md,
        mark: bundle_mark,
        execution_authorized: false,
        hardware_safety_signoff: false,
        sim_to_real_certified: false,
    })
}

fn write_regular_no_symlink(
    path: &Path,
    bytes: &[u8],
    context: &str,
) -> Result<(), WorldModelError> {
    if let Ok(meta) = fs::symlink_metadata(path)
        && (meta.file_type().is_symlink() || !meta.file_type().is_file())
    {
        return Err(WorldModelError::Io {
            context: context.to_owned(),
            detail: format!(
                "refusing to overwrite symlink or non-regular path `{}`",
                path.display()
            ),
        });
    }
    fs::write(path, bytes).map_err(|e| WorldModelError::Io {
        context: context.to_owned(),
        detail: e.to_string(),
    })
}

/// Write an `ExportedAuditBundle` to `out_dir` (`audit.json`, `REPORT.md`, `manifest.b3`),
/// refusing to follow symlinks on `out_dir` or any output file.
pub fn write_bundle_to_dir(
    bundle: &ExportedAuditBundle,
    out_dir: impl AsRef<Path>,
) -> Result<(), WorldModelError> {
    let dir = out_dir.as_ref();
    if let Ok(meta) = fs::symlink_metadata(dir)
        && (meta.file_type().is_symlink() || !meta.file_type().is_dir())
    {
        return Err(WorldModelError::Io {
            context: format!("create export dir {}", dir.display()),
            detail: format!(
                "refusing to write export bundle into symlink or non-directory `{}`",
                dir.display()
            ),
        });
    }
    fs::create_dir_all(dir).map_err(|e| WorldModelError::Io {
        context: format!("create export dir {}", dir.display()),
        detail: e.to_string(),
    })?;
    write_regular_no_symlink(
        &dir.join("audit.json"),
        bundle.json_body.as_bytes(),
        "write audit.json",
    )?;
    write_regular_no_symlink(
        &dir.join("REPORT.md"),
        bundle.markdown_report.as_bytes(),
        "write REPORT.md",
    )?;
    write_regular_no_symlink(
        &dir.join("manifest.b3"),
        format!("b3:{}  audit.json\n", bundle.bundle_digest_hex).as_bytes(),
        "write manifest.b3",
    )?;
    Ok(())
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                use std::fmt::Write as _;
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn export_audit_bundle_normalizes_tiny_negative_values_without_negative_zero_admission_error() {
        let wid = WeightId::from_hex_str(&"ab".repeat(32)).unwrap();
        let input = PartnerAuditBundleInput {
            model_id: "wm:test".to_owned(),
            model_weight_id: wid,
            license_id: "Nexar-Open-Research-1.0".to_owned(),
            dataset_scope: DatasetScope::Synthetic,
            physics_scores: Vec::new(),
            probe_reports: vec![LatentProbeReport {
                layer_name: "blocks.11".to_owned(),
                variable_name: "speed".to_owned(),
                unit: "m/s".to_owned(),
                train_clips: 4,
                test_clips: 2,
                train_samples: 16,
                test_samples: 8,
                best_alpha: 1.0,
                held_out_r2: 0.92,
                held_out_rmse: 0.1,
                // Tiny negative R^2 formats as `-0.000000` if not normalized after rounding.
                shuffled_control_r2: -1e-9,
                weights: Vec::new(),
                intercept: 0.0,
            }],
            yaw_t1_report: None,
            linked_patch_ids: Vec::new(),
            metadata: BTreeMap::new(),
            contains_raw_frames: false,
            contains_derived_tensors: false,
            redact_private: false,
        };
        let bundle = build_partner_audit_bundle(&input).expect("tiny negative R^2 must admit");
        assert!(!bundle.json_body.contains("-0.000000"));
        assert!(
            bundle
                .json_body
                .contains("\"shuffled_control_r2\":0.000000")
        );
        assert!(bundle.json_body.contains("\"mark\":"));
    }

    fn private_probe_audit() -> PartnerAuditBundleInput {
        let wid = WeightId::from_hex_str(&"cd".repeat(32)).unwrap();
        PartnerAuditBundleInput {
            model_id: "badas-3.0".to_owned(),
            model_weight_id: wid,
            license_id: "Apache-2.0".to_owned(),
            dataset_scope: DatasetScope::Private("dashcam".to_owned()),
            physics_scores: Vec::new(),
            probe_reports: vec![LatentProbeReport {
                layer_name: "pool".to_owned(),
                variable_name: "v".to_owned(),
                unit: "m/s".to_owned(),
                train_clips: 10,
                test_clips: 4,
                train_samples: 40,
                test_samples: 16,
                best_alpha: 1.0,
                held_out_r2: 0.85,
                held_out_rmse: 0.4,
                shuffled_control_r2: 0.01,
                weights: vec![0.1, 0.2],
                intercept: 0.5,
            }],
            yaw_t1_report: None,
            linked_patch_ids: Vec::new(),
            metadata: BTreeMap::new(),
            contains_raw_frames: false,
            contains_derived_tensors: false,
            redact_private: false,
        }
    }

    #[test]
    fn export_audit_refuses_private_derived_tensor_518() {
        let mut unredacted = private_probe_audit();
        let meta = &mut unredacted.metadata;
        meta.insert("probe_weights".to_owned(), "[0.11, -0.22, 0.33]".to_owned());
        meta.insert("latent".to_owned(), "[1.2, 3.4]".to_owned());
        meta.insert("delta_z".to_owned(), "[0.05, -0.05]".to_owned());
        meta.insert("stratum".to_owned(), "highway".to_owned());
        let err = build_partner_audit_bundle(&unredacted).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-518");
        assert!(err.to_string().contains("private-derived-tensor"));
        assert!(!err.to_string().contains("0.11"));

        // With --redact-private, tensors are stripped to digest tokens while scalar summaries stay
        // and the bundle's `mark` lists the private namespace.
        let mut redacted = unredacted;
        redacted.redact_private = true;
        let bundle = build_partner_audit_bundle(&redacted).unwrap();
        assert!(bundle.mark.private_namespaces.contains("private:dashcam"));
        assert!(bundle.json_body.contains("\"held_out_r2\":0.850000"));
        assert!(bundle.json_body.contains("\"private:dashcam\""));
        assert!(!bundle.json_body.contains("0.11"));
        assert!(!bundle.json_body.contains("1.2"));
    }

    fn private_pilot() -> ExportDoorOptions {
        ExportDoorOptions {
            pilot: Some(ExportPilotSummary {
                id: "PILOT-WMPROBE-01".to_owned(),
                protocol_blake3: "ab".repeat(32),
                verdict: "registered".to_owned(),
            }),
            ..ExportDoorOptions::default()
        }
    }

    #[test]
    fn export_audit_distinguishes_unreported_and_measured_shortfall() {
        use crate::{
            STANDARD_GRAVITY_MPS2, VehicleKinematics, audit_trajectory, sample_circular_arc,
        };

        let mut input = private_probe_audit();
        let score = audit_trajectory(
            "arc",
            &sample_circular_arc(30.0, 5.0, 0.1, 8),
            &VehicleKinematics::passenger_car(),
            0.85,
            STANDARD_GRAVITY_MPS2,
        )
        .unwrap();
        let mut reported = ExportPhysicsScenario::from(&score);
        input.physics_scores.push(score);
        let measured = build_partner_audit_bundle(&input).unwrap();
        assert!(
            measured
                .json_body
                .contains("\"stopping_distance_shortfall_m\":0.000000")
        );
        assert!(measured.markdown_report.contains("| 0.0000 |\n"));
        reported.stopping_distance_shortfall_m = None;
        let mut opts = ExportDoorOptions {
            reported_scenarios: vec![reported],
            ..ExportDoorOptions::default()
        };
        let err = build_partner_audit_bundle_with_options(&input, &opts).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
        input.physics_scores.clear();
        let missing = build_partner_audit_bundle_with_options(&input, &opts).unwrap();
        assert!(
            missing
                .json_body
                .contains("\"stopping_distance_shortfall_m\":null")
        );
        assert!(missing.markdown_report.contains("| n/a |\n"));
        assert_ne!(missing.bundle_digest_hex, measured.bundle_digest_hex);
        for value in [f64::NAN, f64::INFINITY, -1.0] {
            opts.reported_scenarios[0].stopping_distance_shortfall_m = Some(value);
            let err = build_partner_audit_bundle_with_options(&input, &opts).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-512");
        }
    }

    #[test]
    fn export_audit_private_labels_are_screened_once_for_both_formats() {
        use crate::{
            STANDARD_GRAVITY_MPS2, VehicleKinematics, audit_trajectory, sample_circular_arc,
        };

        let mut clean = private_probe_audit();
        clean.physics_scores.push(
            audit_trajectory(
                "bend",
                &sample_circular_arc(30.0, 5.0, 0.1, 8),
                &VehicleKinematics::passenger_car(),
                0.85,
                STANDARD_GRAVITY_MPS2,
            )
            .unwrap(),
        );
        clean.yaw_t1_report = Some(YawEquivarianceReport {
            layer_name: "blocks.1".to_owned(),
            yaw_delta_deg: 2.0,
            normalized_residual: 0.04,
            verdict: crate::TailHypothesisVerdict::Promote,
        });
        let safe = build_partner_audit_bundle_with_options(&clean, &private_pilot()).unwrap();
        assert!(safe.json_body.contains("\"unit\":\"m/s\""));
        assert!(safe.markdown_report.contains("m/s"));
        assert!(!safe.json_body.contains("<redacted"));
        for field in ["scenario", "layer", "variable", "unit", "yaw", "verdict"] {
            let mut input = clean.clone();
            let mut opts = private_pilot();
            let label = match field {
                "scenario" => &mut input.physics_scores[0].trajectory_id,
                "layer" => &mut input.probe_reports[0].layer_name,
                "variable" => &mut input.probe_reports[0].variable_name,
                "unit" => &mut input.probe_reports[0].unit,
                "yaw" => &mut input.yaw_t1_report.as_mut().unwrap().layer_name,
                _ => &mut opts.pilot.as_mut().unwrap().verdict,
            };
            *label = if field == "verdict" {
                "review GPS=private-sentinel".to_owned()
            } else {
                "/home/private-sentinel/clip".to_owned()
            };
            let err = build_partner_audit_bundle_with_options(&input, &opts).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-518", "{field}");
            assert!(!err.to_string().contains("private-sentinel"));
            input.redact_private = true;
            let bundle = build_partner_audit_bundle_with_options(&input, &opts).unwrap();
            assert_eq!(bundle.mark, safe.mark);
            assert!(bundle.json_body.contains("\"held_out_r2\":0.850000"));
            for text in [&bundle.json_body, &bundle.markdown_report] {
                assert!(text.contains("<redacted:b3:"), "{field}");
                assert!(!text.contains("private-sentinel"), "{field}");
            }
            let again = build_partner_audit_bundle_with_options(&input, &opts).unwrap();
            assert_eq!(bundle, again);
        }
    }

    #[test]
    fn export_audit_private_identity_cannot_be_relabelled_by_redaction() {
        for field in [
            "model",
            "licence",
            "namespace",
            "patch",
            "pilot",
            "protocol",
        ] {
            let mut input = private_probe_audit();
            let mut opts = private_pilot();
            let path = "/mnt/private-sentinel/record".to_owned();
            match field {
                "model" => input.model_id = path,
                "licence" => input.license_id = path,
                "namespace" => input.dataset_scope = DatasetScope::Private(path),
                "patch" => input.linked_patch_ids.push(path),
                "pilot" => opts.pilot.as_mut().unwrap().id = path,
                _ => opts.pilot.as_mut().unwrap().protocol_blake3 = path,
            }
            for redact in [false, true] {
                input.redact_private = redact;
                let err = build_partner_audit_bundle_with_options(&input, &opts).unwrap_err();
                assert_eq!(err.refusal_code(), "FROB-REF-518", "{field}");
                assert!(!err.to_string().contains("private-sentinel"));
            }
            opts.execution_authorized = true;
            let err = build_partner_audit_bundle_with_options(&input, &opts).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-512");
        }
    }

    #[test]
    fn export_audit_private_text_rules_leave_public_and_synthetic_reports_unchanged() {
        for scope in [DatasetScope::Public, DatasetScope::Synthetic] {
            let mut input = private_probe_audit();
            input.dataset_scope = scope;
            input.probe_reports[0].layer_name = "/tmp/synthetic-label".to_owned();
            let before = build_partner_audit_bundle(&input).unwrap();
            assert!(before.json_body.contains("/tmp/synthetic-label"));
            assert!(before.markdown_report.contains("/tmp/synthetic-label"));
            input.redact_private = true;
            assert_eq!(build_partner_audit_bundle(&input).unwrap(), before);
        }
    }

    #[test]
    fn export_audit_interim_checks_in_door_order() {
        let wid = WeightId::from_hex_str(&"ef".repeat(32)).unwrap();
        let input = PartnerAuditBundleInput {
            model_id: "badas-3.0".to_owned(),
            model_weight_id: wid,
            license_id: "Apache-2.0".to_owned(),
            dataset_scope: DatasetScope::Private("dashcam".to_owned()),
            physics_scores: Vec::new(),
            probe_reports: Vec::new(),
            yaw_t1_report: None,
            linked_patch_ids: Vec::new(),
            metadata: BTreeMap::new(),
            contains_raw_frames: true,
            contains_derived_tensors: false,
            redact_private: false,
        };
        // Both true authorization flag AND raw private frame -> FROB-REF-512 FIRST!
        let bad_auth = ExportDoorOptions {
            execution_authorized: true,
            ..ExportDoorOptions::default()
        };
        let err1 = build_partner_audit_bundle_with_options(&input, &bad_auth).unwrap_err();
        assert_eq!(err1.refusal_code(), "FROB-REF-512");

        // Fixing authorization flags -> now reaches privacy screen -> FROB-REF-518!
        let ok_auth = ExportDoorOptions::default();
        let err2 = build_partner_audit_bundle_with_options(&input, &ok_auth).unwrap_err();
        assert_eq!(err2.refusal_code(), "FROB-REF-518");

        // Private lineage_notes and metadata values containing GPS PII must refuse unredacted
        // and redact cleanly when requested.
        let mut clean_input = input;
        clean_input.contains_raw_frames = false;
        clean_input.metadata.insert(
            "site_tag".to_owned(),
            "exif_cam gps=37.7749,-122.4194".to_owned(),
        );
        let err_meta_pii =
            build_partner_audit_bundle_with_options(&clean_input, &ExportDoorOptions::default())
                .unwrap_err();
        assert_eq!(err_meta_pii.refusal_code(), "FROB-REF-518");
        assert!(!err_meta_pii.to_string().contains("37.7749"));

        clean_input.metadata.remove("site_tag");
        let pii_opts = ExportDoorOptions {
            lineage_notes: vec!["clip gps_lat=37.7749".to_owned()],
            ..ExportDoorOptions::default()
        };
        let err_pii = build_partner_audit_bundle_with_options(&clean_input, &pii_opts).unwrap_err();
        assert_eq!(err_pii.refusal_code(), "FROB-REF-518");
        assert!(!err_pii.to_string().contains("37.7749"));

        clean_input.redact_private = true;
        clean_input
            .metadata
            .insert("site_tag".to_owned(), "gps_lon=-122.4194".to_owned());
        let red_bundle = build_partner_audit_bundle_with_options(&clean_input, &pii_opts).unwrap();
        assert!(!red_bundle.json_body.contains("37.7749"));
        assert!(!red_bundle.json_body.contains("-122.4194"));
        assert!(!red_bundle.markdown_report.contains("37.7749"));
        assert!(red_bundle.markdown_report.contains("<redacted:b3:"));

        #[cfg(unix)]
        {
            let tmp = std::env::temp_dir().join(format!(
                "frob_wm_export_symlink_test_{}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&tmp);
            fs::create_dir_all(&tmp).unwrap();
            let victim = tmp.join("victim.txt");
            fs::write(&victim, b"do-not-clobber").unwrap();
            let out_dir = tmp.join("out");
            fs::create_dir_all(&out_dir).unwrap();
            std::os::unix::fs::symlink(&victim, out_dir.join("audit.json")).unwrap();
            assert!(write_bundle_to_dir(&red_bundle, &out_dir).is_err());
            assert_eq!(fs::read_to_string(&victim).unwrap(), "do-not-clobber");
            let _ = fs::remove_dir_all(&tmp);
        }
    }
}
