//! Content-addressed Ground calibration seal binding dataset + model digests (`RCB-09`).

use frob_core::auth::NoAuthorization;
use frob_core::id::{Blake3, hash_blob};

use crate::GroundResult;

/// Sealed Ground calibration artifact digest (always `Estimated` + `NoAuthorization`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroundSeal {
    pub seal_digest: Blake3,
    pub dataset_digest: Blake3,
    pub model_digest: Blake3,
    pub authorization: NoAuthorization,
}

/// Bind a dataset digest and model digest into an immutable `GroundSeal` (`D0`).
#[must_use]
pub fn seal_calibration(dataset_digest: Blake3, model_digest: Blake3) -> GroundResult<GroundSeal> {
    let mut pre = Vec::with_capacity(80);
    pre.extend_from_slice(b"frob.ground-seal/1\0");
    pre.extend_from_slice(dataset_digest.as_bytes());
    pre.extend_from_slice(model_digest.as_bytes());
    GroundResult::estimated(
        GroundSeal {
            seal_digest: hash_blob(&pre),
            dataset_digest,
            model_digest,
            authorization: NoAuthorization::VALUE,
        },
        &[],
    )
}
