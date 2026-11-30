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

use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use frob_core::json::{Limits, admit};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;
use crate::license::{DatasetScope, enforce_privacy_quarantine, redact_private_metadata};
use crate::physics_audit::PhysicsLawfulnessScore;
use crate::probe::{LatentProbeReport, YawEquivarianceReport};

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

/// Materialized canonical `frob.nexar.audit/1` bundle with BLAKE3 integrity digest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedAuditBundle {
    pub bundle_digest_hex: String,
    pub json_body: String,
    pub markdown_report: String,
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
}

/// Build a canonical, privacy-safe `frob.nexar.audit/1` bundle.
///
/// Refuses unredacted `private:*` frame blobs, EXIF/GPS keys, or host paths with `FROB-REF-518`.
pub fn build_partner_audit_bundle(
    input: &PartnerAuditBundleInput,
) -> Result<ExportedAuditBundle, WorldModelError> {
    let clean_meta = if input.dataset_scope.is_private() {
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
        if input.redact_private {
            redact_private_metadata(&input.metadata)
        } else {
            enforce_privacy_quarantine(
                &input.dataset_scope,
                &input.metadata,
                input.contains_raw_frames,
            )?;
            input.metadata.clone()
        }
    } else {
        input.metadata.clone()
    };

    let total_scenarios = input.physics_scores.len();
    let impossible_stop_count = input
        .physics_scores
        .iter()
        .filter(|s| s.impossible_stop)
        .count();
    let phantom_cornering_count = input
        .physics_scores
        .iter()
        .filter(|s| s.phantom_cornering)
        .count();
    let ackermann_infeasible_count = input
        .physics_scores
        .iter()
        .filter(|s| s.ackermann_infeasible)
        .count();

    for s in &input.physics_scores {
        if !(s.max_curvature_violation_inv_m.is_finite()
            && s.max_friction_violation_mps2.is_finite()
            && s.mu.is_finite()
            && s.stopping_distance_shortfall_m.is_finite())
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "non-finite physics audit metric in scenario `{}`",
                    s.trajectory_id
                ),
            });
        }
    }
    for p in &input.probe_reports {
        if !(p.best_alpha.is_finite()
            && p.held_out_r2.is_finite()
            && p.held_out_rmse.is_finite()
            && p.shuffled_control_r2.is_finite())
        {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "non-finite probe metric in `{}` / `{}`",
                    p.layer_name, p.variable_name
                ),
            });
        }
    }
    if let Some(t1) = &input.yaw_t1_report
        && !(t1.normalized_residual.is_finite() && t1.yaw_delta_deg.is_finite())
    {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!("non-finite T1 yaw metric in layer `{}`", t1.layer_name),
        });
    }

    let clean_zero = |v: f64| if v == 0.0 { 0.0 } else { v };

    let scores_json: Vec<String> = input
        .physics_scores
        .iter()
        .map(|s| {
            format!(
                r#"{{"ackermann_infeasible":{},"impossible_stop":{},"max_curvature_violation_inv_m":{:.6},"max_friction_violation_mps2":{:.6},"mu":{:.4},"phantom_cornering":{},"stopping_distance_shortfall_m":{:.6},"trajectory_id":"{}"}}"#,
                s.ackermann_infeasible,
                s.impossible_stop,
                clean_zero(s.max_curvature_violation_inv_m),
                clean_zero(s.max_friction_violation_mps2),
                clean_zero(s.mu),
                s.phantom_cornering,
                clean_zero(s.stopping_distance_shortfall_m),
                esc(&s.trajectory_id),
            )
        })
        .collect();

    let probes_json: Vec<String> = input
        .probe_reports
        .iter()
        .map(|p| {
            format!(
                r#"{{"best_alpha":{:.6},"held_out_r2":{:.6},"held_out_rmse":{:.6},"layer":"{}","shuffled_control_r2":{:.6},"test_clips":{},"train_clips":{},"unit":"{}","variable":"{}"}}"#,
                clean_zero(p.best_alpha),
                clean_zero(p.held_out_r2),
                clean_zero(p.held_out_rmse),
                esc(&p.layer_name),
                clean_zero(p.shuffled_control_r2),
                p.test_clips,
                p.train_clips,
                esc(&p.unit),
                esc(&p.variable_name),
            )
        })
        .collect();

    let t1_json = match &input.yaw_t1_report {
        Some(t1) => format!(
            r#"{{"layer":"{}","normalized_residual":{:.6},"verdict":"{:?}","yaw_delta_deg":{:.3}}}"#,
            esc(&t1.layer_name),
            clean_zero(t1.normalized_residual),
            t1.verdict,
            clean_zero(t1.yaw_delta_deg)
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

    let json_body = format!(
        concat!(
            "{{",
            "\"authorization\":{{\"execution_authorized\":false,\"hardware_safety_signoff\":false,\"sim_to_real_certified\":false}},",
            "\"claim_product\":{{\"determinism\":\"D0\",\"evidence\":\"Tested\",\"reality\":\"no-claim\"}},",
            "\"dataset_scope\":\"{}\",",
            "\"latent_decodability_matrix\":[{}],",
            "\"license_id\":\"{}\",",
            "\"linked_wsp_patches\":[{}],",
            "\"metadata\":{{{}}},",
            "\"model_id\":\"{}\",",
            "\"model_weight_id\":\"{}\",",
            "\"physics_lawfulness_summary\":{{\"ackermann_infeasible_count\":{},\"impossible_stop_count\":{},\"phantom_cornering_count\":{},\"scenarios\":[{}],\"total_scenarios\":{}}},",
            "\"schema\":\"frob.nexar.audit/1\",",
            "\"tail_hypothesis_t1_yaw_residual\":{}",
            "}}"
        ),
        esc(&input.dataset_scope.as_str()),
        probes_json.join(","),
        esc(&input.license_id),
        patches_json.join(","),
        meta_json.join(","),
        esc(&input.model_id),
        esc(input.model_weight_id.as_str()),
        ackermann_infeasible_count,
        impossible_stop_count,
        phantom_cornering_count,
        scores_json.join(","),
        total_scenarios,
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
    if !input.physics_scores.is_empty() {
        md.push_str("| Scenario | mu | Max Friction Viol (m/s^2) | Max Curv Viol (1/m) | Impossible Stop | Phantom Cornering |\n");
        md.push_str("|---|---:|---:|---:|---|---|\n");
        for s in &input.physics_scores {
            md.push_str(&format!(
                "| `{}` | {:.2} | {:.4} | {:.4} | {} | {} |\n",
                s.trajectory_id,
                s.mu,
                s.max_friction_violation_mps2,
                s.max_curvature_violation_inv_m,
                s.impossible_stop,
                s.phantom_cornering
            ));
        }
        md.push('\n');
    }

    if !input.probe_reports.is_empty() {
        md.push_str("## Latent Physics Decodability (Clip-Grouped SVD Ridge)\n\n");
        md.push_str("| Layer | Variable | Unit | Held-Out R^2 | RMSE | Shuffled Control R^2 |\n");
        md.push_str("|---|---|---|---:|---:|---:|\n");
        for p in &input.probe_reports {
            md.push_str(&format!(
                "| `{}` | `{}` | `{}` | {:.4} | {:.4} | {:.4} |\n",
                p.layer_name,
                p.variable_name,
                p.unit,
                p.held_out_r2,
                p.held_out_rmse,
                p.shuffled_control_r2
            ));
        }
        md.push('\n');
    }

    if let Some(t1) = &input.yaw_t1_report {
        md.push_str("## Tail Hypothesis T1 (Local Yaw Equivariance)\n\n");
        md.push_str(&format!(
            "- Layer `{}` at `{:.1} deg`: normalized Procrustes residual = **{:.4}** (`{:?}`)\n",
            t1.layer_name, t1.yaw_delta_deg, t1.normalized_residual, t1.verdict
        ));
    }

    Ok(ExportedAuditBundle {
        bundle_digest_hex,
        json_body,
        markdown_report: md,
        execution_authorized: false,
        hardware_safety_signoff: false,
        sim_to_real_certified: false,
    })
}

/// Write an `ExportedAuditBundle` to `out_dir` (`audit.json`, `REPORT.md`, `manifest.b3`).
pub fn write_bundle_to_dir(
    bundle: &ExportedAuditBundle,
    out_dir: impl AsRef<Path>,
) -> Result<(), WorldModelError> {
    let dir = out_dir.as_ref();
    fs::create_dir_all(dir).map_err(|e| WorldModelError::Io {
        context: format!("create export dir {}", dir.display()),
        detail: e.to_string(),
    })?;
    fs::write(dir.join("audit.json"), bundle.json_body.as_bytes()).map_err(|e| {
        WorldModelError::Io {
            context: "write audit.json".to_owned(),
            detail: e.to_string(),
        }
    })?;
    fs::write(dir.join("REPORT.md"), bundle.markdown_report.as_bytes()).map_err(|e| {
        WorldModelError::Io {
            context: "write REPORT.md".to_owned(),
            detail: e.to_string(),
        }
    })?;
    fs::write(
        dir.join("manifest.b3"),
        format!("b3:{}  audit.json\n", bundle.bundle_digest_hex).as_bytes(),
    )
    .map_err(|e| WorldModelError::Io {
        context: "write manifest.b3".to_owned(),
        detail: e.to_string(),
    })?;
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
