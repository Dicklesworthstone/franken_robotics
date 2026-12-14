//! UWSP-02 focused bank phase. No store, model, or external evidence required.

use std::io::{self, Write};

use frob_core::id::hash_blob;
use frob_weights::linalg::Matrix;
use frob_weights::operators::{
    EditTargetScope, PatchContext, SurgicalOperator, WeightPatch, apply_surgical_patch,
    bisect_patches_with_bank, checkpoint_anchor_leakage, compose_patches,
    compose_patches_with_bank, max_pairwise_cosine_overlap,
};
use frob_weights::project::{AnchorBank, TikhonovProjector};
use frob_weights::safetensors::{SafeTensorsArchive, TensorData};
use frob_weights::ulp::check_ulp_fidelity;
use frob_weights::{TensorDtype, WeightsError};

// Independent fixed-shape encoder, also cross-checked with b3sum over Python
// struct.pack("<QQQQ7sQQdd", 1, 2, 1, 7, b"initial", 1, 2, x, y) after the prefix.
fn reference([x, y]: [f64; 2]) -> String {
    let mut bytes = b"frob.anchor_bank/2\0".to_vec();
    for word in [1_u64, 2, 1, 7] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(b"initial");
    for word in [1_u64, 2, x.to_bits(), y.to_bits()] {
        bytes.extend(word.to_le_bytes());
    }
    hash_blob(&bytes).to_hex()
}

fn rebuild([x, y]: [f64; 2]) -> AnchorBank {
    let mut bank = AnchorBank::new(1);
    bank.push_batch("initial", &[vec![x], vec![y]]).unwrap();
    bank
}

fn context(bank: &AnchorBank, limit: f64) -> PatchContext<'_> {
    PatchContext {
        target_scope: EditTargetScope::ActionHead,
        kill_wsp_brick_active: false,
        anchor_bank: Some(bank),
        tikhonov_lambda: 0.0,
        max_anchor_leakage: limit,
        symmetry: None,
        dormancy_receipt: None,
        cosmetic_failure_twins: None,
        physical_safe_twins: None,
        min_cosmetic_margin: 0.05,
    }
}

fn parent(values: &[f64], dtype: TensorDtype) -> SafeTensorsArchive {
    let tensor = TensorData::from_f64(vec![1, values.len()], values, dtype).unwrap();
    SafeTensorsArchive {
        tensors: [("w".to_owned(), tensor)].into(),
        metadata: Default::default(),
    }
}

fn rank_one(row: &[f64]) -> SurgicalOperator {
    SurgicalOperator::RankKCausalEdit {
        tensor: "w".to_owned(),
        u: Matrix::identity(1),
        sigma: vec![1.0],
        v: Matrix::from_vec(row.len(), 1, row.to_vec()).unwrap(),
    }
}

fn reopen(base: &SafeTensorsArchive, bank: &AnchorBank, patch: &WeightPatch) -> WeightPatch {
    let bytes = patch.to_safetensors_bytes().unwrap();
    let reopened =
        WeightPatch::read_measured(&bytes, &hash_blob(&bytes).to_hex(), base, bank).unwrap();
    assert_eq!(reopened.to_safetensors_bytes().unwrap(), bytes);
    assert_eq!(reopened.patch_id, patch.patch_id);
    assert_eq!(reopened.patched_weight_id, patch.patched_weight_id);
    assert_eq!(reopened.max_anchor_leakage, patch.max_anchor_leakage);
    reopened
}

#[test]
fn equal_gram_patch_binds_checked_samples_through_serialization() {
    let a = rebuild([1.0, 8.0]);
    let b = rebuild([4.0, 7.0]);
    let base = parent(&[0.0], TensorDtype::F64);
    let op = rank_one(&[1.0 / 512.0]);
    let apply = |bank: &AnchorBank| {
        let ctx = PatchContext {
            tikhonov_lambda: 32.5,
            ..context(bank, 8.0 / 1024.0)
        };
        apply_surgical_patch(&base, &op, &ctx).unwrap()
    };
    let (wa, pa) = apply(&a);
    let (wb, pb) = apply(&b);
    assert_eq!(wa, wb);
    assert_eq!(pa.patched_weight_id, pb.patched_weight_id);
    // b3sum over the anchored edit domain, NUL, and the colon-separated
    // weight IDs, operator name, modified count and independent bank digest.
    assert_eq!(
        pa.patch_id.as_str(),
        "wp:94e5c9cfa9a57d2827e8cf15e1fb4e849450c7f1d9b92fef8b99f1e82d16af98"
    );
    assert_eq!(
        pb.patch_id.as_str(),
        "wp:c67d8d6c9d7782c6a756aa705a69798ad8ebe4d91519b95ce8ce5de0fbfbd943"
    );
    assert_eq!(pa.max_anchor_leakage, 8.0 / 1024.0);
    assert_eq!(pb.max_anchor_leakage, 7.0 / 1024.0);
    let actual = SafeTensorsArchive::decode_and_verify(&wb.encode_canonical().unwrap()).unwrap();
    let original = checkpoint_anchor_leakage(&base, &actual, "w", &a).unwrap();
    let accepted = checkpoint_anchor_leakage(&base, &actual, "w", &b).unwrap();
    assert_eq!(original, pa.max_anchor_leakage);
    assert_eq!(accepted, pb.max_anchor_leakage);
    writeln!(
        io::stdout().lock(),
        "anchor_eval checkpoint={} original={} accepted={} bank={}",
        actual.compute_weight_id(),
        original,
        accepted,
        b.digest_hex()
    )
    .unwrap();
    pa.verify_anchor_bank(&rebuild([1.0, 8.0])).unwrap();
    let swapped = pa.verify_anchor_bank(&b).unwrap_err();
    assert_eq!(swapped.refusal_code(), "FROB-REF-503");
    let bytes = pa.to_safetensors_bytes().unwrap();
    assert_eq!(
        bytes,
        apply(&rebuild([1.0, 8.0]))
            .1
            .to_safetensors_bytes()
            .unwrap()
    );
    assert_ne!(bytes, pb.to_safetensors_bytes().unwrap());
    let pin = hash_blob(&bytes).to_hex();
    assert_eq!(reopen(&base, &a, &pa), pa);
    let wrong = parent(&[1.0], TensorDtype::F64);
    for rejected in [
        WeightPatch::read_measured(&bytes, &pin, &base, &b),
        WeightPatch::read_measured(&bytes, &pin, &wrong, &a),
        WeightPatch::read_measured(&pb.to_safetensors_bytes().unwrap(), &pin, &base, &b),
    ] {
        assert_eq!(rejected.unwrap_err().refusal_code(), "FROB-REF-503");
    }
    let decoded = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    let meta = &decoded.metadata["frob.weightpatch/1"];
    assert!(meta.contains(&format!(
        r#""anchor_bank_digest":"{}""#,
        reference([1.0, 8.0])
    )));
    assert!(meta.contains(pa.patch_id.as_str()));
    // A recomputed outer hash cannot make edited counters, a summary from
    // before limits were retained, or a different checkpoint valid.
    let historical = format!(
        r#"{{"anchor_bank_digest":"{}","operator_kind":"RankKCausalEdit","params_modified":1,"params_total":1,"parent_weight_id":"{}","patch_id":"{}","patched_weight_id":"{}"}}"#,
        a.digest_hex(),
        pa.parent_weight_id,
        pa.patch_id,
        pa.patched_weight_id
    );
    for changed in [
        historical,
        meta.replace(r#""params_modified":1"#, r#""params_modified":0"#),
        meta.replace(pa.patched_weight_id.as_str(), pa.parent_weight_id.as_str()),
        meta.replace(pa.patch_id.as_str(), pb.patch_id.as_str()),
    ] {
        assert_ne!(&changed, meta);
        let mut altered = decoded.clone();
        altered
            .metadata
            .insert("frob.weightpatch/1".to_owned(), changed);
        let file = altered.encode_canonical().unwrap();
        SafeTensorsArchive::decode_and_verify(&file).unwrap();
        assert_eq!(
            WeightPatch::read_measured(&file, &hash_blob(&file).to_hex(), &base, &a)
                .unwrap_err()
                .refusal_code(),
            "FROB-REF-503"
        );
    }
    let mut changed = decoded.clone();
    changed.tensors.insert(
        "delta.w".into(),
        TensorData::from_f64(vec![1, 1], &[1.0 / 2048.0], TensorDtype::F64).unwrap(),
    );
    let file = changed.encode_canonical().unwrap();
    assert_eq!(
        WeightPatch::read_measured(&file, &hash_blob(&file).to_hex(), &base, &a)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-503"
    );
    let mut crossed = pa.clone();
    crossed.anchor_bank_digest = pb.anchor_bank_digest;
    assert!(crossed.verify_anchor_bank(&b).is_err());
    assert!(crossed.to_safetensors_bytes().is_err());
    crossed.anchor_bank_digest = None;
    assert!(crossed.to_safetensors_bytes().is_err());

    let bare = PatchContext {
        anchor_bank: None,
        ..context(&a, 0.0)
    };
    let (_, legacy) = apply_surgical_patch(&base, &op, &bare).unwrap();
    assert!(legacy.verify_anchor_bank(&a).is_err());
    let original = format!(
        "{}:{}:RankKCausalEdit:1",
        legacy.parent_weight_id, legacy.patched_weight_id
    );
    let digest = frob_weights::domain_hash_hex("frob.weightpatch/1", original.as_bytes());
    assert_eq!(legacy.patch_id.as_str(), format!("wp:{digest}"));
    let decoded =
        SafeTensorsArchive::decode_and_verify(&legacy.to_safetensors_bytes().unwrap()).unwrap();
    assert!(!decoded.metadata["frob.weightpatch/1"].contains("anchor_bank_digest"));
}

#[test]
fn rank_k_causal_edit_and_neuron_steer_clamp_roundtrip() {
    let a = rebuild([1.0, 8.0]);
    let b = rebuild([4.0, 7.0]);
    let base = parent(&[1.0], TensorDtype::F64);
    let steer = |scale| SurgicalOperator::NeuronSteerClamp {
        tensor: "w".to_owned(),
        neuron_indices: vec![0],
        scale_factors: vec![scale],
    };
    let scale = 511.0 / 512.0;
    let limit = 15.0 / 2048.0;
    let ctx = PatchContext {
        tikhonov_lambda: 32.5,
        ..context(&b, limit)
    };
    let (written, patch) = apply_surgical_patch(&base, &steer(scale), &ctx).unwrap();
    let (ranked, rank) = apply_surgical_patch(&base, &rank_one(&[-1.0 / 512.0]), &ctx).unwrap();
    assert_eq!(written, ranked);
    assert_eq!(patch.max_anchor_leakage, 7.0 / 1024.0);
    assert_eq!(patch.anchor_bank_digest, rank.anchor_bank_digest);
    assert_ne!(patch.patch_id, rank.patch_id);
    patch.verify_anchor_bank(&b).unwrap();
    let swapped = patch.verify_anchor_bank(&a).unwrap_err();
    assert_eq!(swapped.refusal_code(), "FROB-REF-503");
    let refused = apply_surgical_patch(
        &base,
        &steer(scale),
        &PatchContext {
            anchor_bank: Some(&a),
            ..ctx
        },
    )
    .unwrap_err();
    assert_eq!(
        refused,
        WeightsError::AnchorLeakageExceeded {
            observed: 1.0 / 128.0,
            required: limit
        }
    );
    let bytes = patch.to_safetensors_bytes().unwrap();
    let decoded = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    assert!(decoded.metadata["frob.weightpatch/1"].contains(&reference([4.0, 7.0])));
    let delta = decoded.tensors["delta.w"].to_f64_vec().unwrap();
    assert_eq!(delta, [-1.0 / 1024.0]);
    let replay = parent(&[1.0 + delta[0]], TensorDtype::F64);
    assert_eq!(replay.compute_weight_id(), patch.patched_weight_id);
    assert_eq!(
        checkpoint_anchor_leakage(&base, &replay, "w", &b).unwrap(),
        patch.max_anchor_leakage
    );

    let raw = PatchContext {
        anchor_bank: None,
        ..ctx
    };
    let (unprotected, legacy) = apply_surgical_patch(&base, &steer(scale), &raw).unwrap();
    assert_eq!(unprotected.tensors["w"].to_f64_vec().unwrap(), [scale]);
    assert!(legacy.anchor_bank_digest.is_none());
    let original = format!(
        "{}:{}:NeuronSteerClamp:1",
        legacy.parent_weight_id, legacy.patched_weight_id
    );
    let hash = frob_weights::domain_hash_hex("frob.weightpatch/1", original.as_bytes());
    assert_eq!(legacy.patch_id.as_str(), format!("wp:{hash}"));

    // Projection gives [+d, -d]. In half precision only the second
    // component survives addition, breaking cancellation on [1, 1].
    let half = parent(&[1.0, 0.0], TensorDtype::F16);
    let mut pair = AnchorBank::new(2);
    pair.push_batch("pair", &[vec![1.0, 1.0]]).unwrap();
    let d = 1.0 / 8192.0;
    let op = steer(1.0 + 2.0 * d);
    let (stored, rounded) = apply_surgical_patch(&half, &op, &context(&pair, d)).unwrap();
    assert_eq!(stored.tensors["w"].to_f64_vec().unwrap(), [1.0, -d]);
    assert_eq!(rounded.max_anchor_leakage, d);
    assert_eq!(rounded.ulp_reports[0].zeroed_elements, 1);
    assert_eq!(
        apply_surgical_patch(&half, &op, &context(&pair, d.next_down())).unwrap_err(),
        WeightsError::AnchorLeakageExceeded {
            observed: d,
            required: d.next_down()
        }
    );
    assert_eq!(
        apply_surgical_patch(&half, &op, &raw)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-504"
    );
    writeln!(io::stdout().lock(),
        "anchor_clamp patch={} bank={} accepted={} limit={} refused={} substitution={} stored_f16={}",
        patch.patch_id, b.digest_hex(), patch.max_anchor_leakage, limit,
        refused.refusal_code(), swapped.refusal_code(), rounded.max_anchor_leakage).unwrap();
}

#[test]
fn checkpoint_measurement_rejects_omissions_and_malformed_slots() {
    let bank = rebuild([1.0, 1.0]);
    let base = parent(&[0.0], TensorDtype::F64);
    let slot = SurgicalOperator::SafeResidualSlot {
        slot_name: "r".to_owned(),
        trigger_weights: Matrix::from_vec(2, 1, vec![1.0, -1.0]).unwrap(),
        trigger_biases: vec![0.0, 0.0],
        action_deltas: Matrix::from_vec(1, 2, vec![0.25, 0.0]).unwrap(),
    };
    let (mut out, _) = apply_surgical_patch(&base, &slot, &context(&bank, 0.25)).unwrap();
    out.tensors.insert(
        "w".to_owned(),
        TensorData::from_f64(vec![1, 1], &[0.125], TensorDtype::F64).unwrap(),
    );
    let measure = |out: &SafeTensorsArchive| checkpoint_anchor_leakage(&base, out, "w", &bank);
    assert_eq!(measure(&out).unwrap(), 0.375);
    assert!(checkpoint_anchor_leakage(&base, &out, "w", &AnchorBank::new(1)).is_err());
    let mut extra = out.clone();
    extra
        .tensors
        .insert("other".to_owned(), base.tensors["w"].clone());
    assert!(measure(&extra).is_err());
    assert!(checkpoint_anchor_leakage(&extra, &out, "w", &bank).is_err());
    let mut malformed = out.clone();
    malformed
        .tensors
        .get_mut("residual_slot.r.trigger_weight")
        .unwrap()
        .shape = vec![1, 2];
    assert!(measure(&malformed).is_err());
    out.tensors.remove("residual_slot.r.action_delta");
    assert!(measure(&out).is_err());
}

#[test]
fn protected_stack_rejects_substitution_before_any_probe() {
    let a = rebuild([1.0, 8.0]);
    let b = rebuild([4.0, 7.0]);
    let base = parent(&[0.0], TensorDtype::F64);
    let edit = |bank| {
        let ctx = PatchContext {
            tikhonov_lambda: 32.5,
            ..context(bank, 1.0 / 128.0)
        };
        apply_surgical_patch(&base, &rank_one(&[1.0 / 512.0]), &ctx)
            .unwrap()
            .1
    };
    let pa = edit(&a);
    let pb = edit(&b);
    let one = std::slice::from_ref(&pa);
    let compose = |bank| compose_patches_with_bank(&base, one, 1.0, Some(bank));
    let (checked, merged) = compose(&a).unwrap();
    assert_eq!(checked.compute_weight_id(), pa.patched_weight_id);
    merged.verify_anchor_bank(&a).unwrap();
    let bytes = merged.to_safetensors_bytes().unwrap();
    let decoded = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    let meta = &decoded.metadata["frob.weightpatch/1"];
    assert!(meta.contains(&a.digest_hex()) && meta.contains(pa.patch_id.as_str()));
    let mut stripped = merged.clone();
    stripped.anchor_bank_digest = None;
    assert!(stripped.to_safetensors_bytes().is_err());
    for rejected in [
        compose(&b),
        compose_patches(&base, one, 1.0),
        compose_patches_with_bank(&parent(&[1.0], TensorDtype::F64), one, 1.0, Some(&a)),
        compose_patches_with_bank(&base, &[pa.clone(), pb.clone()], 1.0, Some(&a)),
    ] {
        assert_eq!(rejected.unwrap_err().refusal_code(), "FROB-REF-503");
    }
    let valid = bisect_patches_with_bank(&base, one, Some(&a), |cand| {
        cand.tensors["w"].to_f64_vec().unwrap()[0] <= 3.0 / 2048.0
    })
    .unwrap();
    assert_eq!(valid.offending_index, None);
    assert_eq!(valid.evaluations, 1);
    let swapped = bisect_patches_with_bank(&base, &[pa.clone(), pa, pb], Some(&a), |_| {
        panic!("a swapped tail must be rejected before the first prefix")
    });
    assert_eq!(swapped.unwrap_err().refusal_code(), "FROB-REF-503");
}

#[test]
fn protected_stack_checks_joint_action_and_excision() {
    let bank = rebuild([1.0, 1.0]);
    let base = SafeTensorsArchive {
        tensors: [(
            "w".to_owned(),
            TensorData::from_f64(vec![2, 1], &[0.0, 0.0], TensorDtype::F64).unwrap(),
        )]
        .into(),
        metadata: Default::default(),
    };
    let limit = 5.0_f64 / 32.0;
    let make = |u: [f64; 2], bound| {
        let ctx = PatchContext {
            tikhonov_lambda: 1.0,
            ..context(&bank, bound)
        };
        let op = SurgicalOperator::RankKCausalEdit {
            tensor: "w".to_owned(),
            u: Matrix::from_vec(2, 1, u.to_vec()).unwrap(),
            sigma: vec![1.0 / 16.0],
            v: Matrix::identity(1),
        };
        apply_surgical_patch(&base, &op, &ctx).unwrap().1
    };
    let patches = [make([3.0, 0.0], limit), make([0.0, 4.0], limit)];
    let compose = |stack: &[_]| compose_patches_with_bank(&base, stack, 0.0, Some(&bank));
    let (out, combined) = compose(&patches).unwrap();
    assert_eq!(
        out.tensors["w"].to_f64_vec().unwrap(),
        [3.0 / 32.0, 4.0 / 32.0]
    );
    assert_eq!(combined.max_anchor_leakage, limit);
    let (same, reversed) = compose(&[patches[1].clone(), patches[0].clone()]).unwrap();
    assert_eq!(out, same);
    assert_ne!(combined.patch_id, reversed.patch_id);
    let strict = [make([3.0, 0.0], limit.next_down()), patches[1].clone()];
    assert_eq!(strict[0].patch_id, patches[0].patch_id);
    assert_ne!(
        strict[0].to_safetensors_bytes().unwrap(),
        patches[0].to_safetensors_bytes().unwrap()
    );
    let loaded = patches.each_ref().map(|p| reopen(&base, &bank, p));
    assert_eq!(compose(&loaded).unwrap(), (out.clone(), combined.clone()));
    let loaded_strict = strict.each_ref().map(|p| reopen(&base, &bank, p));
    assert_eq!(
        compose(&loaded_strict).unwrap_err().refusal_code(),
        "FROB-REF-506"
    );
    let aggregate = reopen(&base, &bank, &combined);
    assert_eq!(compose(&[aggregate]).unwrap().0, out);
    let conflict = compose(&strict).unwrap_err();
    assert!(
        matches!(conflict, WeightsError::AnchorConflict { index: 1, observed, required }
        if observed == limit && required == limit.next_down())
    );
    let probe = |cand: &SafeTensorsArchive| cand.tensors["w"].to_f64_vec().unwrap()[1] == 0.0;
    let res = bisect_patches_with_bank(&base, &patches, Some(&bank), probe).unwrap();
    assert_eq!(
        bisect_patches_with_bank(&base, &loaded, Some(&bank), probe).unwrap(),
        res
    );
    assert_eq!(res.offending_index, Some(1));
    assert!(res.excision_restores_pass);
    writeln!(
        io::stdout().lock(),
        "anchor_stack patches={} bank={} max={} tighter={} offender={} excision={}",
        patches.len(),
        bank.digest_hex(),
        combined.max_anchor_leakage,
        conflict.refusal_code(),
        res.offending_index.unwrap(),
        res.excision_restores_pass
    )
    .unwrap();
}

#[test]
fn protected_stack_measures_stored_slots_and_rounded_sum() {
    let bank = rebuild([1.0, 1.0]);
    let base = parent(&[1.0], TensorDtype::F16);
    let ulp = 1.0 / 1024.0;
    let ctx = PatchContext {
        tikhonov_lambda: 1.0,
        ..context(&bank, 1.75 * ulp)
    };
    let slot = |name: &str, gain| {
        let op = SurgicalOperator::SafeResidualSlot {
            slot_name: name.to_owned(),
            trigger_weights: Matrix::identity(1),
            trigger_biases: vec![0.0],
            action_deltas: Matrix::from_vec(1, 1, vec![gain]).unwrap(),
        };
        apply_surgical_patch(&base, &op, &ctx).unwrap().1
    };
    let linear = apply_surgical_patch(&base, &rank_one(&[1.625 * ulp]), &ctx)
        .unwrap()
        .1;
    let compose = |pair: &[_]| compose_patches_with_bank(&base, pair, 1.0, Some(&bank));
    for pair in [
        [linear.clone(), linear.clone()],
        [linear, slot("b", ulp)],
        [slot("a", ulp), slot("b", ulp)],
    ] {
        assert_eq!(compose(&pair).unwrap_err().refusal_code(), "FROB-REF-506");
    }
    let (_, cancel) = compose(&[slot("a", ulp), slot("b", -ulp)]).unwrap();
    assert_eq!(cancel.max_anchor_leakage, 0.0);
    let loaded = [
        reopen(&base, &bank, &slot("a", ulp)),
        reopen(&base, &bank, &slot("b", -ulp)),
    ];
    assert_eq!(compose(&loaded).unwrap().1.patch_id, cancel.patch_id);
    reopen(&base, &bank, &cancel);
}

#[test]
fn measured_delta_roundtrips_without_a_second_rounding() {
    let bank = rebuild([1.0, 1.0]);
    for (dtype, bits) in [
        (TensorDtype::Bf16, 7),
        (TensorDtype::F16, 10),
        (TensorDtype::F32, 23),
    ] {
        let ulp = 2.0_f64.powi(-bits);
        let d = 0.5 * ulp + 0.125 * ulp * ulp;
        let base = parent(&[1.0], dtype);
        let ctx = PatchContext {
            tikhonov_lambda: 1.0,
            ..context(&bank, ulp)
        };
        let (checked, patch) = apply_surgical_patch(&base, &rank_one(&[2.0 * d]), &ctx).unwrap();
        let loaded = reopen(&base, &bank, &patch);
        assert_eq!(
            compose_patches_with_bank(&base, &[loaded], 1.0, Some(&bank))
                .unwrap()
                .0,
            checked
        );
        assert_eq!(checked.tensors["w"].to_f64_vec().unwrap(), [1.0 + ulp]);
        let encoded =
            SafeTensorsArchive::decode_and_verify(&patch.to_safetensors_bytes().unwrap()).unwrap();
        let delta = encoded.tensors["delta.w"].to_f64_vec().unwrap()[0];
        assert_eq!(delta, d);
        assert_eq!(
            parent(&[1.0 + delta], dtype).compute_weight_id(),
            patch.patched_weight_id
        );
        let rounded = TensorData::from_f64(vec![1], &[d], dtype)
            .unwrap()
            .to_f64_vec()
            .unwrap()[0];
        assert_eq!(parent(&[1.0 + rounded], dtype), base);
    }
}

#[test]
fn scaled_projection_retains_opposite_decisions_and_ulp_guard() {
    let a = rebuild([1.0, 8.0]);
    let b = rebuild([4.0, 7.0]);
    let base = parent(&[0.0], TensorDtype::F64);
    for exponent in [-600, 600] {
        let scale = 2.0_f64.powi(exponent);
        let limit = 15.0 / 2048.0 * scale;
        let op = rank_one(&[scale / 512.0]);
        let apply = |bank: &AnchorBank| {
            let ctx = PatchContext {
                tikhonov_lambda: 32.5,
                ..context(bank, limit)
            };
            apply_surgical_patch(&base, &op, &ctx)
        };
        assert_eq!(
            apply(&a).unwrap_err(),
            WeightsError::AnchorLeakageExceeded {
                observed: scale / 128.0,
                required: limit
            }
        );
        let (_, patch) = apply(&b).unwrap();
        assert_eq!(patch.max_anchor_leakage, 7.0 / 1024.0 * scale);
        assert_eq!(patch.frobenius_norm_delta, scale / 1024.0);
        assert_eq!(patch.ulp_reports[0].retained_ratio, 1.0);
        let parallel = [patch.clone(), patch];
        assert_eq!(max_pairwise_cosine_overlap(&parallel).unwrap(), 1.0);
        assert!(matches!(
            compose_patches_with_bank(&base, &parallel, 0.5, Some(&b)),
            Err(WeightsError::PatchConflictDetected {
                cosine_overlap: 1.0,
                ..
            })
        ));
    }
    let tiny = f64::from_bits(1);
    let scalar = Matrix::from_vec(1, 1, vec![tiny]).unwrap();
    let unit = rebuild([0.0, 1.0]);
    assert_eq!(unit.check_linear_leakage(&scalar, tiny).unwrap(), tiny);
    assert_eq!(
        unit.check_linear_leakage(&scalar, 0.0)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-505"
    );
    assert_eq!(
        check_ulp_fidelity("w", &[0.0], &[tiny], TensorDtype::F32)
            .unwrap_err()
            .refusal_code(),
        "FROB-REF-504"
    );
}

#[test]
fn nonfinite_trigger_is_not_a_silent_residual() {
    let mut bank = AnchorBank::new(1);
    bank.push_batch("initial", &[vec![f64::MAX]]).unwrap();
    let slot = SurgicalOperator::SafeResidualSlot {
        slot_name: "overflow".to_owned(),
        trigger_weights: Matrix::from_vec(1, 1, vec![-2.0]).unwrap(),
        trigger_biases: vec![0.0],
        action_deltas: Matrix::identity(1),
    };
    assert!(matches!(
        apply_surgical_patch(
            &parent(&[0.0], TensorDtype::F32),
            &slot,
            &context(&bank, 0.0)
        ),
        Err(WeightsError::NonFinite { .. })
    ));
}

#[test]
fn stored_effects_reject_new_leakage_after_rounding() {
    let mut bank = AnchorBank::new(2);
    bank.push_batch("initial", &[vec![1.0, 1.0]]).unwrap();
    let base = parent(&[1.0, 0.0], TensorDtype::F16);
    let d = 1.0 / 8192.0;
    let op = rank_one(&[d, -d]);
    let (written, patch) = apply_surgical_patch(&base, &op, &context(&bank, d)).unwrap();
    let weights = written.tensors["w"].to_f64_vec().unwrap();
    assert_eq!(weights, [1.0, -d]);
    assert_eq!(patch.ulp_reports[0].zeroed_elements, 1);
    let retained_f16 = patch.ulp_reports[0].retained_ratio;
    assert!(retained_f16 > 0.70);
    assert_eq!(patch.max_anchor_leakage, d);
    let err = apply_surgical_patch(&base, &op, &context(&bank, d.next_down())).unwrap_err();
    assert_eq!(
        err,
        WeightsError::AnchorLeakageExceeded {
            observed: d,
            required: d.next_down()
        }
    );

    let scalar = rebuild([0.0, 3.0]);
    let residual = SurgicalOperator::SafeResidualSlot {
        slot_name: "cancel".to_owned(),
        trigger_weights: Matrix::from_vec(1, 1, vec![1.0 / 3.0]).unwrap(),
        trigger_biases: vec![-1.0],
        action_deltas: Matrix::identity(1),
    };
    let leakage = 2.0_f64.powi(-25);
    let (slot, patch) = apply_surgical_patch(&base, &residual, &context(&scalar, leakage)).unwrap();
    let weight = slot.tensors["residual_slot.cancel.trigger_weight"]
        .to_f64_vec()
        .unwrap()[0];
    assert_eq!(3.0 * weight - 1.0, leakage);
    assert_eq!(patch.max_anchor_leakage, leakage);
    patch.verify_anchor_bank(&scalar).unwrap();
    let err = apply_surgical_patch(&base, &residual, &context(&scalar, 0.0)).unwrap_err();
    assert_eq!(
        err,
        WeightsError::AnchorLeakageExceeded {
            observed: leakage,
            required: 0.0
        }
    );
    writeln!(
        io::stdout().lock(),
        "stored_anchor_effect f16={d} retained_f16={retained_f16} f32={} refusal={}",
        patch.max_anchor_leakage,
        err.refusal_code()
    )
    .unwrap();
}

#[test]
fn rebuild_and_bind_final_leakage() {
    let rows_a = [1.0, 8.0];
    let rows_b = [4.0, 7.0];
    let a = rebuild(rows_a);
    let b = rebuild(rows_b);
    let id_a = reference(rows_a);
    let id_b = reference(rows_b);
    assert_eq!(
        id_a,
        "91785cb0c65ebc0556d617807177938d7d917352e468152c7fbda5fa36918c16"
    );
    assert_eq!(
        id_b,
        "492c1d561a0f4f6ec1ed156959a4cd2fa13d300e63bc3f0737aeb21910a67553"
    );
    let legacy = "b03d097843f80d718bb0add4f9e87cdf4f5aee91d09d6179d83d407f58fe507d";
    for (bank, rows, id) in [(&a, rows_a, &id_a), (&b, rows_b, &id_b)] {
        assert_eq!(bank.sample_count, 2);
        assert_eq!(bank.covariance().unwrap().data, [32.5]);
        assert_eq!(bank.legacy_covariance_digest_hex(), legacy);
        assert_eq!(
            bank.verify_digest(legacy).unwrap_err().refusal_code(),
            "FROB-REF-503"
        );
        assert_eq!(&bank.digest_hex(), id);
        rebuild(rows).verify_digest(id).unwrap();
    }
    let substitution = b.verify_digest(&id_a).unwrap_err();
    assert_eq!(substitution.refusal_code(), "FROB-REF-503");
    let projector = TikhonovProjector::from_anchor_bank(&a, 32.5, 0.0).unwrap();
    assert_eq!(
        projector,
        TikhonovProjector::from_anchor_bank(&b, 32.5, 0.0).unwrap()
    );
    let raw = Matrix::from_vec(1, 1, vec![1.0 / 512.0]).unwrap();
    let limit = 15.0 / 2048.0;
    let (delta, max_b) = projector.project_and_check(&raw, &b, limit).unwrap();
    assert_eq!(delta.data, [1.0 / 1024.0]);
    assert_eq!(max_b, 7.0 / 1024.0);
    let refusal = projector.project_and_check(&raw, &a, limit).unwrap_err();
    assert_eq!(refusal.refusal_code(), "FROB-REF-505");
    let max_a = a.check_linear_leakage(&delta, 8.0 / 1024.0).unwrap();
    assert_eq!(max_a, 8.0 / 1024.0);
    assert_eq!(
        refusal,
        WeightsError::AnchorLeakageExceeded {
            observed: max_a,
            required: limit
        }
    );

    // The final delta is exactly representable at and one ULP above the limit.
    let unit = rebuild([0.0, 1.0]);
    let p = TikhonovProjector::from_anchor_bank(&unit, 0.5, 0.0).unwrap();
    let probe = |x: f64| {
        let raw = Matrix::from_vec(1, 1, vec![2.0 * x]).unwrap();
        p.project_and_check(&raw, &unit, limit)
    };
    assert_eq!(probe(limit).unwrap().1, limit);
    assert_eq!(
        probe(limit.next_up()),
        Err(WeightsError::AnchorLeakageExceeded {
            observed: limit.next_up(),
            required: limit
        })
    );

    writeln!(
        io::stdout().lock(),
        "anchor_identity rows={} dim={} gram={} id_a={id_a} id_b={id_b} max_a={max_a} max_b={max_b} limit={limit} leakage={} substitution={} reality=no-claim execution_authorized=false hardware_safety_signoff=false sim_to_real_certified=false",
        a.sample_count, a.dim, a.covariance().unwrap().data[0] * a.sample_count as f64,
        refusal.refusal_code(), substitution.refusal_code()
    ).unwrap();
}
