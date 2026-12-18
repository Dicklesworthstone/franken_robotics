#![forbid(unsafe_code)]

//! `.frun` canonical manifest integrity, Persistent Union-Find fork equivalence,
//! and zero-alloc `HindsightRing` anomaly flush tests (`RCB-07C`, `RCB-T06`).

use frob_chronicle::frontier::{HindsightRing, PersistentUnionFind};
use frob_chronicle::m0::Manifest;
use frob_chronicle::raptorq_por::FrunProtectedChunk;
use frob_core::stack::BUILT_UNDER;

#[test]
fn frun_manifest_puf_64_body_fork_and_hindsight_flush_pass() {
    // 1. Canonical .frun manifest digest determinism & tamper sensitivity
    let m1 = Manifest {
        model_id: "m:cart-75",
        foundation_pin: "08e9195c6faea3363377b7fdfb6d6b07f5b552f3",
        steps: 960,
        seed: 2026,
        perturbed: false,
        stack: BUILT_UNDER,
    };
    let m2 = Manifest {
        perturbed: true,
        ..m1
    };
    let d1 = m1.digest().expect("digest m1");
    let d1_repeat = m1.digest().expect("digest m1 repeat");
    let d2 = m2.digest().expect("digest m2");
    assert_eq!(d1, d1_repeat);
    assert_ne!(d1, d2);

    let row = m1.run_row("run-frun-puf", "completed").expect("run row");
    assert!(row.as_str().contains("\"execution_authorized\":false"));

    // Protected .frun chunk rejects single-byte tamper at Merkle leaf verification
    let protected = FrunProtectedChunk::encode("run-frun-puf", 0, row.as_bytes(), 8).expect("enc");
    let proof = protected.block_por(0).expect("proof");
    assert!(protected.verify_block_por(&protected.chunk.blocks[0], &proof));
    let mut tampered = protected.chunk.blocks[0].clone();
    tampered[0] ^= 0x01;
    assert!(!protected.verify_block_por(&tampered, &proof));

    // 2. Persistent Union-Find 64-body contact-island fork equivalence (RCB-T06)
    let mut puf = PersistentUnionFind::new(64);
    for i in 0..20usize {
        assert_eq!(puf.union(i, i + 1), Some(true));
    }
    let baseline_clone = puf.clone();
    let tick_400_ckpt = puf.snapshot();

    // Mutate counterfactual branch B heavily
    for i in 20..50usize {
        puf.union(i, i + 1);
    }
    assert!(puf.connected(0, 50));
    assert!(!baseline_clone.connected(0, 50));

    // Rollback restores branch A bit-identically to independent clone
    puf.rollback(tick_400_ckpt);
    assert_eq!(puf.components(), baseline_clone.components());
    for a in 0..64usize {
        for b in 0..64usize {
            assert_eq!(puf.connected(a, b), baseline_clone.connected(a, b));
        }
    }

    // 3. HindsightRing fixed-capacity pre-anomaly flush
    let mut ring: HindsightRing<(u64, i32), 16> = HindsightRing::new();
    for tick in 0..400u64 {
        ring.push((tick, (tick % 7) as i32));
    }
    assert_eq!(ring.total_pushed(), 400);
    assert_eq!(ring.len(), 16);
    let snap = ring.snapshot_chronological();
    assert_eq!(snap.len(), 16);
    assert_eq!(snap[0].0, 384);
    assert_eq!(snap[15].0, 399);
}
