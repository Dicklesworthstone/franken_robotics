//! Bounded-reader fuzz targets in `N37-05`'s form (`UWM-01` §4).
//!
//! Each target takes raw untrusted bytes `&[u8]` and returns `Result<(), WorldModelError>` where
//! every `Err` carries a registered `FROB-REF-511..519` refusal code, with zero panics and
//! memory strictly bounded by `WmReadLimits`.

pub mod ipc_frame;
pub mod manifest_reader;
pub mod npy_reader;
pub mod npz_reader;

pub use ipc_frame::ipc_frame;
pub use manifest_reader::manifest_reader;
pub use npy_reader::npy_reader;
pub use npz_reader::npz_reader;
