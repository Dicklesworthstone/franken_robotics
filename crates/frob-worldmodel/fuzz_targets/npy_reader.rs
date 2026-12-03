//! Fuzz target for the bounded `.npy` reader (`UWM-01` §4, `N37-05`).

use crate::WorldModelError;
use crate::npy::NpyArray;

/// Decode arbitrary bytes through the bounded `.npy` reader (`<f4`/`<f8`, `BD-036` strides, finiteness).
pub fn npy_reader(input: &[u8]) -> Result<(), WorldModelError> {
    NpyArray::decode_npy(input).map(|_| ())
}
