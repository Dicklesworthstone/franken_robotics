//! UWSP-02 focused bank phase. No store, model, or external evidence required.

use std::io::{self, Write};

use frob_core::id::hash_blob;
use frob_weights::WeightsError;
use frob_weights::linalg::Matrix;
use frob_weights::project::{AnchorBank, TikhonovProjector};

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
