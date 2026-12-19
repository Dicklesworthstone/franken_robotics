#![deny(unsafe_code)]

//! Owned integration & negative-control test suite for `RCB-20` (Lever M15 Recipe A):
//! Clean-room GF(256) Cauchy MDS `2%` repair + `O(log N)` BLAKE3 Merkle PoR self-healing
//! (bit-exact healing at `1.5%` loss; fail-closed diagnostics at `10%` unrepairable corruption).

use frob_core::raptorq_por::{DurabilityError, ProtectedChunk, verify_merkle_por};

#[test]
fn heals_1_5_percent_corruption_bit_exact_and_verifies_merkle_por() {
    // 100 data blocks * 64 bytes = 6,400-byte .frun payload -> 2% parity = 2 repair blocks (2.0%)
    let payload: Vec<u8> = (0..6400usize)
        .map(|i| ((i.wrapping_mul(73).wrapping_add(19)) & 0xff) as u8)
        .collect();
    let chunk = ProtectedChunk::encode(&payload, 100).expect("encode 100-block chunk");
    assert_eq!(chunk.data_blocks, 100);
    assert_eq!(chunk.parity_blocks, 2);

    // O(log N) Merkle PoR verification on random blocks (depth = ceil(log2(102)) = 7)
    for idx in [0usize, 17, 50, 99, 101] {
        let proof = chunk.merkle_proof(idx).expect("merkle proof");
        assert!(proof.siblings.len() <= 8, "proof must be O(log N)");
        assert!(verify_merkle_por(
            &chunk.blocks[idx],
            &proof,
            &chunk.merkle_root
        ));
        // Flipping 1 bit breaks Merkle PoR verification immediately
        let mut tampered = chunk.blocks[idx].clone();
        tampered[0] ^= 0x01;
        assert!(!verify_merkle_por(&tampered, &proof, &chunk.merkle_root));
    }

    // Corrupt 2 blocks (2.0% > 1.5% required threshold!) — one data block + one data block
    let mut damaged = chunk.clone();
    damaged.blocks[13][0] ^= 0xff;
    damaged.blocks[77][11] ^= 0xaa;

    let report = damaged
        .verify_and_recover()
        .expect("2% repair symbols MUST heal 2 corrupted blocks bit-for-bit");
    assert_eq!(report.payload, payload);
    assert_eq!(report.healed_blocks, vec![13, 77]);
}

#[test]
fn negative_control_10_percent_unrepairable_corruption_fails_closed_with_block_diagnostics() {
    let payload: Vec<u8> = (0..5000usize).map(|i| (i & 0xff) as u8).collect();
    let mut chunk = ProtectedChunk::encode(&payload, 100).expect("encode");
    // Corrupt 10 data blocks (10% >> 2% repair capacity)
    let bad_indices = [2usize, 11, 23, 34, 45, 56, 67, 78, 89, 95];
    for &idx in &bad_indices {
        chunk.blocks[idx][0] ^= 0x55;
    }

    let err = chunk
        .verify_and_recover()
        .expect_err("10% corruption MUST fail closed");
    match err {
        DurabilityError::UnrepairableCorruption {
            corrupted_blocks,
            max_repairable,
            merkle_root_hex,
        } => {
            assert_eq!(corrupted_blocks, bad_indices);
            assert_eq!(max_repairable, 2);
            assert_eq!(merkle_root_hex.len(), 64);
        }
        other => panic!("expected UnrepairableCorruption, got {other:?}"),
    }
}

#[test]
fn crafted_invalid_chunk_geometry_fails_closed() {
    let valid = ProtectedChunk::encode(b"payload-bytes-1234", 4).expect("encode");

    let mut zero_k = valid.clone();
    zero_k.data_blocks = 0;
    zero_k.parity_blocks = 0;
    zero_k.blocks.clear();
    zero_k.leaf_hashes.clear();
    assert!(matches!(
        zero_k.verify_and_recover(),
        Err(DurabilityError::InvalidGeometry { .. })
    ));

    let mut oversized_len = valid.clone();
    oversized_len.original_len = oversized_len.data_blocks * oversized_len.block_size + 1;
    assert!(matches!(
        oversized_len.verify_and_recover(),
        Err(DurabilityError::InvalidGeometry { .. })
    ));

    let mut zero_bs = valid;
    zero_bs.block_size = 0;
    assert!(matches!(
        zero_bs.verify_and_recover(),
        Err(DurabilityError::InvalidGeometry { .. })
    ));
}
