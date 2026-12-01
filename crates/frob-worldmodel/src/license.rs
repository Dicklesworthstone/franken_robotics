//! License admission, manifest validation, and zero-PII privacy quarantine (`UWM-01`, `ADR-WM-02`, `ADR-WM-05`).
//!
//! Enforces:
//! - `FROB-REF-511`: `model_license.toml` presence, approved license class, and file BLAKE3 checksums.
//! - `FROB-REF-512`: `model_manifest.toml` (`frob.worldmodel/1`) schema and constant-`false` authorization flags.
//! - `FROB-REF-518`: Zero-PII / raw-frame / absolute host-path quarantine on `private:*`-scoped datasets
//!   (and NEVER echoes leaked PII or paths in the refusal message!).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use frob_core::registry::toml::{self, Fields, Value};
use frob_weights::{WeightId, domain_hash_hex};

use crate::WorldModelError;

/// Allowed SPDX or partner research license classes admitted by default.
pub const DEFAULT_ADMITTED_LICENSES: &[&str] = &[
    "MIT",
    "Apache-2.0",
    "BSD-3-Clause",
    "CC-BY-4.0",
    "CC-BY-NC-4.0",
    "Nexar-Open-Research-1.0",
    "Synthetic-Test-Only",
];

/// Dataset privacy scope governing export redaction (`FROB-REF-518`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DatasetScope {
    Synthetic,
    Public,
    Private(String),
}

impl DatasetScope {
    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        if raw == "synthetic" {
            Ok(Self::Synthetic)
        } else if raw == "public" {
            Ok(Self::Public)
        } else if let Some(ns) = raw.strip_prefix("private:") {
            if ns.trim().is_empty() {
                return Err(WorldModelError::ManifestCorrupt {
                    detail:
                        "private dataset_scope must name a non-empty namespace `private:<name>`"
                            .to_owned(),
                });
            }
            Ok(Self::Private(ns.to_owned()))
        } else {
            Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "invalid dataset_scope `{raw}`; expected `synthetic`, `public`, or `private:<name>`"
                ),
            })
        }
    }

    #[must_use]
    pub fn as_str(&self) -> String {
        match self {
            Self::Synthetic => "synthetic".to_owned(),
            Self::Public => "public".to_owned(),
            Self::Private(ns) => format!("private:{ns}"),
        }
    }

    #[must_use]
    pub const fn is_private(&self) -> bool {
        matches!(self, Self::Private(_))
    }
}

/// Verified `model_license.toml` record (`FROB-REF-511`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelLicense {
    pub model_id: String,
    pub license_id: String,
    pub commercial_ok: bool,
    pub redistribution_ok: bool,
    pub source_ref: String,
    pub file_digests: BTreeMap<String, String>,
}

/// Verified `model_manifest.toml` record (`schema = "frob.worldmodel/1"`, `FROB-REF-512`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldModelManifest {
    pub schema: String,
    pub model_id: String,
    pub backend_hint: String,
    pub num_frames: usize,
    pub fps_num: u32,
    pub fps_den: u32,
    pub frame_width: u32,
    pub frame_height: u32,
    pub latent_dim: usize,
    pub has_decoder: bool,
    pub tap_layers: Vec<String>,
    pub execution_authorized: bool,
    pub hardware_safety_signoff: bool,
    pub sim_to_real_certified: bool,
}

/// Loaded and verified world-model checkpoint bundle ready for inference.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadedWorldModel {
    pub bundle_dir: PathBuf,
    pub model_weight_id: WeightId,
    pub license: ModelLicense,
    pub manifest: WorldModelManifest,
}

/// Load and verify a world-model checkpoint directory (`wm.load`), enforcing `FROB-REF-511`
/// (license & BLAKE3 file checksums) and `FROB-REF-512` (manifest schema & constant-`false` auth).
pub fn load_and_verify_bundle(
    bundle_dir: impl AsRef<Path>,
    admitted_licenses: &[&str],
) -> Result<LoadedWorldModel, WorldModelError> {
    let dir = bundle_dir.as_ref();
    let license_path = dir.join("model_license.toml");
    let license_bytes =
        fs::read(&license_path).map_err(|_| WorldModelError::LicenseUnverified {
            detail: "missing required `model_license.toml` in model bundle directory".to_owned(),
        })?;

    let lic_tbl = toml::parse(&license_bytes).map_err(|e| WorldModelError::LicenseUnverified {
        detail: format!("malformed `model_license.toml`: {e}"),
    })?;
    let mut lf = Fields::new(lic_tbl, "model_license.toml");
    let lic_model_id =
        lf.require_str("model_id")
            .map_err(|e| WorldModelError::LicenseUnverified {
                detail: e.to_string(),
            })?;
    let license_id =
        lf.require_str("license_id")
            .map_err(|e| WorldModelError::LicenseUnverified {
                detail: e.to_string(),
            })?;
    let commercial_ok =
        lf.require_bool("commercial_ok")
            .map_err(|e| WorldModelError::LicenseUnverified {
                detail: e.to_string(),
            })?;
    let redistribution_ok =
        lf.require_bool("redistribution_ok")
            .map_err(|e| WorldModelError::LicenseUnverified {
                detail: e.to_string(),
            })?;
    let source_ref =
        lf.require_str("source_ref")
            .map_err(|e| WorldModelError::LicenseUnverified {
                detail: e.to_string(),
            })?;
    let files_tbl = lf
        .require_table("files")
        .map_err(|e| WorldModelError::LicenseUnverified {
            detail: e.to_string(),
        })?;
    lf.finish()
        .map_err(|e| WorldModelError::LicenseUnverified {
            detail: e.to_string(),
        })?;

    if !admitted_licenses.iter().any(|&a| a == license_id) {
        return Err(WorldModelError::LicenseUnverified {
            detail: format!("license_id `{license_id}` is not in admitted license list"),
        });
    }

    if files_tbl.is_empty() {
        return Err(WorldModelError::LicenseUnverified {
            detail: "model_license.toml `[files]` checksum table cannot be empty".to_owned(),
        });
    }

    let mut file_digests = BTreeMap::new();
    let mut root_preimage = String::new();
    for (rel_name, sp) in files_tbl.iter() {
        let expected_hex = match &sp.value {
            Value::Str(s) => s.as_str(),
            other => {
                return Err(WorldModelError::LicenseUnverified {
                    detail: format!(
                        "files.{rel_name} must be a digest string, found {}",
                        other.type_name()
                    ),
                });
            }
        };
        if rel_name.is_empty()
            || rel_name.contains('\0')
            || rel_name.contains('\\')
            || rel_name.contains("..")
            || Path::new(rel_name).is_absolute()
        {
            return Err(WorldModelError::LicenseUnverified {
                detail: format!("files entry `{rel_name}` must be a relative path inside bundle"),
            });
        }
        let target_path = dir.join(rel_name);
        let meta =
            fs::symlink_metadata(&target_path).map_err(|_| WorldModelError::LicenseUnverified {
                detail: format!("checksum-pinned file `{rel_name}` is missing from bundle"),
            })?;
        if meta.file_type().is_symlink() || !meta.file_type().is_file() {
            return Err(WorldModelError::LicenseUnverified {
                detail: format!(
                    "checksum-pinned file `{rel_name}` must be a regular non-symlink file"
                ),
            });
        }
        let file_bytes =
            fs::read(&target_path).map_err(|_| WorldModelError::LicenseUnverified {
                detail: format!("checksum-pinned file `{rel_name}` is missing from bundle"),
            })?;
        let actual_hex = domain_hash_hex("frob.wm.file/1", &file_bytes);
        let expected_clean = expected_hex.strip_prefix("b3:").unwrap_or(expected_hex);
        if actual_hex != expected_clean {
            return Err(WorldModelError::LicenseUnverified {
                detail: format!(
                    "BLAKE3 checksum mismatch for `{rel_name}`: expected {expected_clean}, observed {actual_hex}"
                ),
            });
        }
        root_preimage.push_str(rel_name);
        root_preimage.push(':');
        root_preimage.push_str(&actual_hex);
        root_preimage.push('\n');
        file_digests.insert(rel_name.clone(), format!("b3:{actual_hex}"));
    }

    // Parse & validate model_manifest.toml (`FROB-REF-512`).
    let manifest_path = dir.join("model_manifest.toml");
    let manifest_bytes =
        fs::read(&manifest_path).map_err(|_| WorldModelError::ManifestCorrupt {
            detail: "missing required `model_manifest.toml`".to_owned(),
        })?;
    let man_tbl = toml::parse(&manifest_bytes).map_err(|e| WorldModelError::ManifestCorrupt {
        detail: format!("malformed `model_manifest.toml`: {e}"),
    })?;
    let mut mf = Fields::new(man_tbl, "model_manifest.toml");
    let schema = mf
        .require_str("schema")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    if schema != "frob.worldmodel/1" {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: format!("expected schema `frob.worldmodel/1`, observed `{schema}`"),
        }));
    }
    let model_id = mf
        .require_str("model_id")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    if model_id != lic_model_id {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: format!(
                "manifest model_id `{model_id}` disagrees with license model_id `{lic_model_id}`"
            ),
        }));
    }
    let backend_hint =
        mf.require_str("backend_hint")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let num_frames_raw =
        mf.require_int("num_frames")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let Ok(num_frames) = usize::try_from(num_frames_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "num_frames must be positive".to_owned(),
        }));
    };
    let fps_num_raw = mf
        .require_int("fps_num")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let Ok(fps_num) = u32::try_from(fps_num_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "fps_num must be positive".to_owned(),
        }));
    };
    let fps_den_raw = mf
        .require_int("fps_den")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let Ok(fps_den) = u32::try_from(fps_den_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "fps_den must be positive".to_owned(),
        }));
    };
    let frame_width_raw =
        mf.require_int("frame_width")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let Ok(frame_width) = u32::try_from(frame_width_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "frame_width must be positive".to_owned(),
        }));
    };
    let frame_height_raw =
        mf.require_int("frame_height")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let Ok(frame_height) = u32::try_from(frame_height_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "frame_height must be positive".to_owned(),
        }));
    };
    let latent_dim_raw =
        mf.require_int("latent_dim")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let Ok(latent_dim) = usize::try_from(latent_dim_raw) else {
        return Err(mf.fail(WorldModelError::ManifestCorrupt {
            detail: "latent_dim must be positive".to_owned(),
        }));
    };
    let has_decoder =
        mf.require_bool("has_decoder")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let tap_arr = mf
        .require_array("tap_layers")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let mut tap_layers = Vec::with_capacity(tap_arr.len());
    for sp in tap_arr {
        match sp.value {
            Value::Str(s) => tap_layers.push(s),
            other => {
                return Err(mf.fail(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "tap_layers must contain strings, found {}",
                        other.type_name()
                    ),
                }));
            }
        }
    }
    let auth_tbl =
        mf.require_table("authorization")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("missing [authorization] block: {e}"),
            })?;
    mf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
        detail: e.to_string(),
    })?;

    if num_frames == 0
        || fps_num == 0
        || fps_den == 0
        || frame_width == 0
        || frame_height == 0
        || latent_dim == 0
    {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "window dimensions, fps, and latent_dim must all be > 0".to_owned(),
        });
    }

    let mut af = Fields::new(auth_tbl, "authorization");
    let execution_authorized =
        af.require_bool("execution_authorized")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    let hardware_safety_signoff = af.require_bool("hardware_safety_signoff").map_err(|e| {
        WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        }
    })?;
    let sim_to_real_certified =
        af.require_bool("sim_to_real_certified")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    af.finish().map_err(|e| WorldModelError::ManifestCorrupt {
        detail: e.to_string(),
    })?;

    if execution_authorized || hardware_safety_signoff || sim_to_real_certified {
        return Err(WorldModelError::ManifestCorrupt {
            detail: "frob.authorization/1 requires all three authorization flags to be false"
                .to_owned(),
        });
    }

    let root_hex = domain_hash_hex("frob.worldmodel.root/1", root_preimage.as_bytes());
    let model_weight_id = WeightId::from_hex_str(&root_hex).expect("64 hex");

    Ok(LoadedWorldModel {
        bundle_dir: dir.to_path_buf(),
        model_weight_id,
        license: ModelLicense {
            model_id: lic_model_id,
            license_id,
            commercial_ok,
            redistribution_ok,
            source_ref,
            file_digests,
        },
        manifest: WorldModelManifest {
            schema,
            model_id,
            backend_hint,
            num_frames,
            fps_num,
            fps_den,
            frame_width,
            frame_height,
            latent_dim,
            has_decoder,
            tap_layers,
            execution_authorized,
            hardware_safety_signoff,
            sim_to_real_certified,
        },
    })
}

/// Sensitive metadata keys forbidden inside unredacted `private:*` exports (`FROB-REF-518`).
const FORBIDDEN_PRIVATE_KEYS: &[&str] = &[
    "raw_frame",
    "raw_frames",
    "frame_bytes",
    "frame_blob",
    "image_base64",
    "gps",
    "gps_lat",
    "gps_lon",
    "latitude",
    "longitude",
    "exif",
    "license_plate",
    "vin",
    "media_path",
    "host_path",
];

/// Inspect a map of metadata fields for `private:*` privacy violations (`FROB-REF-518`).
///
/// Crucially, the returned `WorldModelError::PrivacyFrameLeak` NEVER echoes the offending
/// value (PII, GPS coordinate, or host path) — only the structural pointer and category.
pub fn enforce_privacy_quarantine(
    scope: &DatasetScope,
    metadata: &BTreeMap<String, String>,
    contains_raw_frames: bool,
) -> Result<(), WorldModelError> {
    if !scope.is_private() {
        return Ok(());
    }
    if contains_raw_frames {
        return Err(WorldModelError::PrivacyFrameLeak {
            pointer: "/export/raw_frames".to_owned(),
            category: "private-frame-blob".to_owned(),
        });
    }
    for (k, v) in metadata {
        let lower_k = k.to_ascii_lowercase();
        if FORBIDDEN_PRIVATE_KEYS
            .iter()
            .any(|&bad| lower_k == bad || lower_k.contains(bad))
        {
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: format!("/export/metadata/{k}"),
                category: "private-pii-field".to_owned(),
            });
        }
        if looks_like_host_path(v) {
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: format!("/export/metadata/{k}"),
                category: "private-host-path".to_owned(),
            });
        }
    }
    Ok(())
}

/// Strip disallowed metadata fields and host paths when `--redact-private` is explicitly requested.
#[must_use]
pub fn redact_private_metadata(metadata: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in metadata {
        let lower_k = k.to_ascii_lowercase();
        if FORBIDDEN_PRIVATE_KEYS
            .iter()
            .any(|&bad| lower_k == bad || lower_k.contains(bad))
        {
            continue;
        }
        if looks_like_host_path(v) {
            let d_hex = domain_hash_hex("frob.wm.redacted_path/1", v.as_bytes());
            out.insert(k.clone(), format!("<redacted:b3:{}>", &d_hex[..16]));
        } else {
            out.insert(k.clone(), v.clone());
        }
    }
    out
}

fn looks_like_host_path(v: &str) -> bool {
    const UNIX_PREFIXES: &[&str] = &["/Users/", "/home/", "/Volumes/", "/data/", "/tmp/", "/var/"];
    if UNIX_PREFIXES.iter().any(|p| v.contains(p)) {
        return true;
    }
    let bytes = v.as_bytes();
    bytes
        .windows(3)
        .any(|w| w[0].is_ascii_alphabetic() && w[1] == b':' && w[2] == b'\\')
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static LICENSE_TEST_SEQ: AtomicU64 = AtomicU64::new(0);

    fn write_bundle(tag: &str, manifest_body: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "frob-wm-lic-{tag}-{}-{}",
            std::process::id(),
            LICENSE_TEST_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&dir).expect("create bundle dir");
        let w_bytes = b"dummy-weights";
        let w_hex = domain_hash_hex("frob.wm.file/1", w_bytes);
        fs::write(dir.join("weights.bin"), w_bytes).expect("write weights.bin");
        let lic = format!(
            "model_id = \"wm-test\"\nlicense_id = \"MIT\"\ncommercial_ok = true\nredistribution_ok = true\nsource_ref = \"synthetic\"\n\n[files]\n\"weights.bin\" = \"b3:{w_hex}\"\n"
        );
        fs::write(dir.join("model_license.toml"), lic).expect("write license");
        fs::write(dir.join("model_manifest.toml"), manifest_body).expect("write manifest");
        dir
    }

    #[test]
    fn manifest_errors_return_512_without_fields_drop_panic() {
        let base_manifest = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"wm-test\"\n",
            "backend_hint = \"synthetic\"\n",
            "num_frames = 16\n",
            "fps_num = 5\n",
            "fps_den = 1\n",
            "frame_width = 64\n",
            "frame_height = 64\n",
            "latent_dim = 8\n",
            "has_decoder = false\n",
            "tap_layers = [\"enc/0\"]\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
        );

        let d_bad_schema = write_bundle(
            "bad-schema",
            &base_manifest.replace("frob.worldmodel/1", "frob.worldmodel/999"),
        );
        let e1 = load_and_verify_bundle(&d_bad_schema, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(e1.refusal_code(), "FROB-REF-512");

        let d_bad_id = write_bundle("bad-id", &base_manifest.replace("wm-test", "wm-other"));
        let e2 = load_and_verify_bundle(&d_bad_id, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(e2.refusal_code(), "FROB-REF-512");

        let d_neg_frames = write_bundle(
            "neg-frames",
            &base_manifest.replace("num_frames = 16", "num_frames = -4"),
        );
        let e3 = load_and_verify_bundle(&d_neg_frames, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(e3.refusal_code(), "FROB-REF-512");

        let d_bad_tap = write_bundle(
            "bad-tap",
            &base_manifest.replace("tap_layers = [\"enc/0\"]", "tap_layers = [123]"),
        );
        let e4 = load_and_verify_bundle(&d_bad_tap, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(e4.refusal_code(), "FROB-REF-512");
    }
}
