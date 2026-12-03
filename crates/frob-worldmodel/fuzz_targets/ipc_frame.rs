//! Fuzz target for the bounded `frob.wm.ipc/1` length-prefixed frame reader (`UWM-01` §4, `N37-05`).

use crate::WorldModelError;
use crate::backend::decode_ipc_frame;

/// Decode arbitrary bytes through the bounded `frob.wm.ipc/1` frame decoder (1 MiB cap + JSON admission).
pub fn ipc_frame(input: &[u8]) -> Result<(), WorldModelError> {
    decode_ipc_frame(input).map(|_| ())
}
