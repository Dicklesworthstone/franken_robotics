//! File-in, file-out real-data admission lane (`INV-GROUND-07`, `RCB-09`).

use frob_core::id::{Blake3, hash_blob};

use crate::GroundResult;

/// Admitted hardware-log dataset digest & episode count (strictly file-in, zero live I/O).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AdmittedDataset {
    pub dataset_name: String,
    pub content_digest: Blake3,
    pub byte_len: usize,
    pub episode_count: usize,
}

/// Admit raw hardware log bytes into the Ground lane via deterministic BLAKE3 hashing (`D0`).
#[must_use]
pub fn admit_dataset_bytes(
    dataset_name: impl Into<String>,
    raw_bytes: &[u8],
    episode_count: usize,
) -> GroundResult<AdmittedDataset> {
    GroundResult::estimated(
        AdmittedDataset {
            dataset_name: dataset_name.into(),
            content_digest: hash_blob(raw_bytes),
            byte_len: raw_bytes.len(),
            episode_count,
        },
        &[],
    )
}
