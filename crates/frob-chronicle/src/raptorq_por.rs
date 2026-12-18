#![deny(unsafe_code)]

//! Self-healing `.frun` Chronicle durability wrapper composing Layer-0
//! `frob_core::raptorq_por` GF(256) Cauchy MDS erasure coding with BLAKE3 Merkle
//! Proof-of-Retrievability (`RCB-20`, Lever M15 Recipe A, `docs/provenance/LEGAL.md`).
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr (rule L-7).

pub use frob_core::raptorq_por::{
    DurabilityError, MAX_TOTAL_BLOCKS, MerklePorProof, ProtectedChunk, RecoveryReport, hex_32,
    verify_merkle_por,
};

/// Default systematic block count yielding exact `>= 2%` parity overhead (`2` parity blocks per `64` data blocks).
pub const DEFAULT_FRUN_DATA_BLOCKS: usize = 64;

/// Content-addressed self-healing `.frun` chunk envelope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrunProtectedChunk {
    pub run_id: String,
    pub chunk_index: u64,
    pub chunk: ProtectedChunk,
}

impl FrunProtectedChunk {
    /// Encode raw `.frun` chunk bytes with systematic + `>= 2%` GF(256) repair blocks
    /// committed under a BLAKE3 Merkle PoR tree.
    pub fn encode(
        run_id: impl Into<String>,
        chunk_index: u64,
        payload: &[u8],
        target_data_blocks: usize,
    ) -> Result<Self, DurabilityError> {
        let chunk = ProtectedChunk::encode(payload, target_data_blocks)?;
        Ok(Self {
            run_id: run_id.into(),
            chunk_index,
            chunk,
        })
    }

    /// Generate an `O(log N)` BLAKE3 Merkle Proof-of-Retrievability for one sub-block.
    pub fn block_por(&self, block_index: usize) -> Result<MerklePorProof, DurabilityError> {
        self.chunk.merkle_proof(block_index)
    }

    /// Verify a single sub-block against its `O(log N)` Merkle PoR without downloading the full chunk.
    #[must_use]
    pub fn verify_block_por(&self, block_data: &[u8], proof: &MerklePorProof) -> bool {
        verify_merkle_por(block_data, proof, &self.chunk.merkle_root)
    }

    /// Audit all blocks against committed Merkle leaf hashes and self-heal up to `parity_blocks`
    /// corrupted blocks bit-identically; fails closed on unrepairable corruption.
    pub fn verify_and_heal(&self) -> Result<RecoveryReport, DurabilityError> {
        self.chunk.verify_and_recover()
    }

    /// Hex-encoded 32-byte BLAKE3 Merkle root of this protected `.frun` chunk.
    #[must_use]
    pub fn merkle_root_hex(&self) -> String {
        hex_32(&self.chunk.merkle_root)
    }
}
