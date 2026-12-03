//! Fuzz target for the bounded `model_manifest.toml` and `model_license.toml` readers (`UWM-01` §4, `N37-05`).

use crate::WorldModelError;
use crate::license::{parse_model_license_toml, parse_world_model_manifest_toml};

/// Decode arbitrary bytes through both bounded TOML readers (`frob.worldmodel/1` + `model_license.toml`).
pub fn manifest_reader(input: &[u8]) -> Result<(), WorldModelError> {
    let man_res = parse_world_model_manifest_toml(input);
    let lic_res = parse_model_license_toml(input);
    match (man_res, lic_res) {
        (Ok(_), _) | (_, Ok(_)) => Ok(()),
        (Err(e), _) => Err(e),
    }
}
