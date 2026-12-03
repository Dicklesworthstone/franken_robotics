//! Fuzz target for the bounded stored-only `.npz` reader (`UWM-01` §4, `N37-05`).

use crate::WorldModelError;
use crate::npy::decode_npz;

/// Decode arbitrary bytes through the bounded stored-only `.npz` reader (ZIP64, CRC-32, member grammar).
pub fn npz_reader(input: &[u8]) -> Result<(), WorldModelError> {
    decode_npz(input).map(|_| ())
}
