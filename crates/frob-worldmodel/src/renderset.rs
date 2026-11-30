//! Offline Render-Set Verification Engine (`UWM-12`, schema `frob.wm.renderset/1`, `FROB-REF-519`).
//!
//! Enforces the six ordered checks required by `NWM-REF` and `UWM-12`:
//! 1. `frame-count` — observed frame count matches plan frame count.
//! 2. `label-misaligned` — every label row matches its frame index and monotone timestamp.
//! 3. `missing-identity` — renderer identity (`browser`, `gpu_vendor`, `shader_hash`, `seed`) is non-empty.
//! 4. `asset-licence` — every referenced asset carries an admitted licence record.
//! 5. `digest-mismatch` — recomputed canonical frame-list digest matches declared `set_digest_hex`.
//! 6. `pair-noise-floor` — base frame rendered twice in one session (`same_host = true`) is byte-identical.
//!
//! Determinism D0; zero `unsafe`. A render set is data, never an observation (`ADR-WM-06`).

use frob_weights::domain_hash_hex;

use crate::WorldModelError;

/// Renderer identity metadata required on every offline render set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RendererIdentity {
    pub browser: String,
    pub gpu_vendor: String,
    pub shader_hash: String,
    pub seed: u64,
    pub same_host: bool,
}

/// One frame + label alignment record in a render set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderFrameLabel {
    pub frame_index: usize,
    pub timestamp_ms: u64,
    pub frame_digest_hex: String,
}

/// Asset licence attestation row (`assets.toml`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderAssetRecord {
    pub asset_id: String,
    pub licence_admitted: bool,
}

/// Input record checked by [`check_renderset`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSetRecord {
    pub plan_frame_count: usize,
    pub frames: Vec<RenderFrameLabel>,
    pub identity: RendererIdentity,
    pub assets: Vec<RenderAssetRecord>,
    pub declared_set_digest_hex: String,
    /// Optional paired base-frame re-render digests (`(first_hex, second_hex)`).
    pub pair_base_digests: Option<(String, String)>,
}

/// Verified receipt emitted when all six `FROB-REF-519` checks pass.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderSetCheckReceipt {
    pub frame_count: usize,
    pub computed_set_digest_hex: String,
    pub is_data_not_observation: bool,
}

/// Compute the deterministic D0 domain-separated digest of a render set's frame digests.
#[must_use]
pub fn compute_renderset_digest(frames: &[RenderFrameLabel]) -> String {
    let mut bytes = Vec::new();
    bytes.extend_from_slice(&(frames.len() as u64).to_le_bytes());
    for f in frames {
        bytes.extend_from_slice(&(f.frame_index as u64).to_le_bytes());
        bytes.extend_from_slice(&f.timestamp_ms.to_le_bytes());
        bytes.extend_from_slice(f.frame_digest_hex.as_bytes());
        bytes.push(0);
    }
    domain_hash_hex("frob.wm.renderset/1", &bytes)
}

/// Run all six `FROB-REF-519` checks in exact `NWM-REF` precedence order.
pub fn check_renderset(record: &RenderSetRecord) -> Result<RenderSetCheckReceipt, WorldModelError> {
    // 1. frame-count
    if record.frames.len() != record.plan_frame_count || record.plan_frame_count == 0 {
        let required = if record.plan_frame_count == 0 {
            "frames>=1".to_owned()
        } else {
            format!("frames={}", record.plan_frame_count)
        };
        return Err(WorldModelError::RenderSetInvalid {
            reason: "frame-count",
            pointer: "/renderset/frame_count".to_owned(),
            observed: format!("frames={}", record.frames.len()),
            required,
        });
    }

    // 2. label-misaligned
    let mut prev_ts: Option<u64> = None;
    for (idx, frame) in record.frames.iter().enumerate() {
        if frame.frame_index != idx {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/renderset/frames/{idx}/frame_index"),
                observed: format!("index={}", frame.frame_index),
                required: format!("index={idx}"),
            });
        }
        if let Some(prev) = prev_ts
            && frame.timestamp_ms <= prev
        {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "label-misaligned",
                pointer: format!("/renderset/frames/{idx}/timestamp_ms"),
                observed: format!("ts={}", frame.timestamp_ms),
                required: format!("ts>{prev}"),
            });
        }
        prev_ts = Some(frame.timestamp_ms);
    }

    // 3. missing-identity
    for (field, val) in [
        ("browser", record.identity.browser.as_str()),
        ("gpu_vendor", record.identity.gpu_vendor.as_str()),
        ("shader_hash", record.identity.shader_hash.as_str()),
    ] {
        if val.trim().is_empty() {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "missing-identity",
                pointer: format!("/renderset/identity/{field}"),
                observed: "empty".to_owned(),
                required: "non-empty renderer identity field".to_owned(),
            });
        }
    }

    // 4. asset-licence
    for asset in &record.assets {
        if !asset.licence_admitted {
            return Err(WorldModelError::RenderSetInvalid {
                reason: "asset-licence",
                pointer: format!("/renderset/assets/{}", asset.asset_id),
                observed: "unadmitted".to_owned(),
                required: "admitted licence record in assets.toml".to_owned(),
            });
        }
    }

    // 5. digest-mismatch
    let computed = compute_renderset_digest(&record.frames);
    if computed != record.declared_set_digest_hex {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "digest-mismatch",
            pointer: "/renderset/set_digest".to_owned(),
            observed: record.declared_set_digest_hex.clone(),
            required: computed,
        });
    }

    // 6. pair-noise-floor
    if let Some((first, second)) = &record.pair_base_digests
        && (!record.identity.same_host
            || first.trim().is_empty()
            || second.trim().is_empty()
            || first != second)
    {
        return Err(WorldModelError::RenderSetInvalid {
            reason: "pair-noise-floor",
            pointer: "/renderset/pair_noise_floor".to_owned(),
            observed: if !record.identity.same_host {
                "same_host=false".to_owned()
            } else if first.trim().is_empty() || second.trim().is_empty() {
                "empty-pair-digest".to_owned()
            } else {
                format!("{first}!={second}")
            },
            required: "same_host=true and non-empty byte-identical base-frame re-render".to_owned(),
        });
    }

    Ok(RenderSetCheckReceipt {
        frame_count: record.frames.len(),
        computed_set_digest_hex: computed,
        is_data_not_observation: true,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_plan_frame_count_reports_ge_1_and_empty_pair_digests_refuse() {
        let empty = RenderSetRecord {
            plan_frame_count: 0,
            frames: Vec::new(),
            identity: RendererIdentity {
                browser: "chromium-130".to_owned(),
                gpu_vendor: "apple-m5".to_owned(),
                shader_hash: "cc".repeat(32),
                seed: 1,
                same_host: true,
            },
            assets: Vec::new(),
            declared_set_digest_hex: String::new(),
            pair_base_digests: None,
        };
        let err = check_renderset(&empty).unwrap_err();
        assert!(matches!(
            err,
            WorldModelError::RenderSetInvalid {
                reason: "frame-count",
                ref observed,
                ref required,
                ..
            } if observed == "frames=0" && required == "frames>=1"
        ));

        let frames = vec![RenderFrameLabel {
            frame_index: 0,
            timestamp_ms: 0,
            frame_digest_hex: "aa".repeat(32),
        }];
        let digest = compute_renderset_digest(&frames);
        let empty_pair = RenderSetRecord {
            plan_frame_count: 1,
            frames,
            identity: empty.identity,
            assets: Vec::new(),
            declared_set_digest_hex: digest,
            pair_base_digests: Some((String::new(), String::new())),
        };
        let err_pair = check_renderset(&empty_pair).unwrap_err();
        assert!(matches!(
            err_pair,
            WorldModelError::RenderSetInvalid {
                reason: "pair-noise-floor",
                ref observed,
                ..
            } if observed == "empty-pair-digest"
        ));
    }
}
