#![forbid(unsafe_code)]

//! Self-healing RaptorQ/GF(256) Cauchy MDS + BLAKE3 Merkle PoR durability tests (`RCB-20`, Lever M15).

use frob_chronicle::raptorq_por::{DEFAULT_FRUN_DATA_BLOCKS, DurabilityError, FrunProtectedChunk};
use frob_core::id::hash_blob;

#[test]
fn raptorq_por_verifies_subchunk_heals_1_5_pct_and_fails_closed_at_10_pct() {
    // 64 KiB deterministic synthetic .frun payload
    let payload: Vec<u8> = (0..65_536usize)
        .map(|i| ((i.wrapping_mul(131) ^ (i >> 3)) & 0xff) as u8)
        .collect();
    let expected_digest = hash_blob(&payload);

    let encoded = FrunProtectedChunk::encode("run-rcb20", 0, &payload, DEFAULT_FRUN_DATA_BLOCKS)
        .expect("encode protected .frun chunk");
    assert_eq!(encoded.chunk.data_blocks, 64);
    assert!(encoded.chunk.parity_blocks >= 2);

    // 1. O(log N) sub-chunk Merkle PoR verification
    let proof_17 = encoded.block_por(17).expect("merkle proof for block 17");
    assert!(proof_17.siblings.len() <= 7);
    assert!(encoded.verify_block_por(&encoded.chunk.blocks[17], &proof_17));

    // Negative sub-chunk tamper check
    let mut bad_blk = encoded.chunk.blocks[17].clone();
    bad_blk[0] ^= 0x80;
    assert!(!encoded.verify_block_por(&bad_blk, &proof_17));

    // 2. Corrupt 1 block (~1.56% of 64 data blocks) -> bit-exact self-healing
    let mut mild = encoded.clone();
    for b in &mut mild.chunk.blocks[5] {
        *b ^= 0x5A;
    }
    let healed = mild
        .verify_and_heal()
        .expect("1.5% corruption must self-heal");
    assert_eq!(healed.healed_blocks, vec![5]);
    assert_eq!(hash_blob(&healed.payload), expected_digest);
    assert_eq!(healed.payload, payload);

    // 3. Negative control: corrupt 7 blocks (>10% of 64 data blocks) -> fail closed with exact indices
    let mut severe = encoded;
    for idx in [0usize, 4, 11, 19, 27, 41, 58] {
        severe.chunk.blocks[idx][0] ^= 0xFF;
    }
    match severe
        .verify_and_heal()
        .expect_err("10% severe corruption must fail closed")
    {
        DurabilityError::UnrepairableCorruption {
            corrupted_blocks,
            max_repairable,
            merkle_root_hex,
        } => {
            assert_eq!(corrupted_blocks, vec![0, 4, 11, 19, 27, 41, 58]);
            assert_eq!(max_repairable, severe.chunk.parity_blocks);
            assert_eq!(merkle_root_hex.len(), 64);
        }
        other => panic!("expected UnrepairableCorruption, got {other:?}"),
    }
}
