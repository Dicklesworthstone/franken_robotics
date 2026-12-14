//! UWSP-02 focused bank phase. No store, model, or external evidence required.

use std::io::{self, Write};

use frob_core::id::hash_blob;
use frob_weights::linalg::Matrix;
use frob_weights::operators::{
    EditTargetScope, PatchContext, SurgicalOperator, apply_surgical_patch,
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
    let decoded = SafeTensorsArchive::decode_and_verify(&bytes).unwrap();
    let meta = &decoded.metadata["frob.weightpatch/1"];
    assert!(meta.contains(&format!(
        r#""anchor_bank_digest":"{}""#,
        reference([1.0, 8.0])
    )));
    assert!(meta.contains(pa.patch_id.as_str()));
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
