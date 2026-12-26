//! License admission, `frob.worldmodel/1` release-fact manifest validation, and
//! privacy/licence lineage lattice (`UWM-01`, `ADR-WM-02`, `ADR-WM-05`).
//!
//! Enforces:
//! - `FROB-REF-511`: `model_license.toml` presence (<= 1 MiB), approved license class, and
//!   streaming BLAKE3 file checksums (64 KiB buffer; handles multi-GiB checkpoints in O(1) RAM).
//! - `FROB-REF-512`: `model_manifest.toml` (`frob.worldmodel/1`, <= 1 MiB) release facts with
//!   mandatory `[source]` entries, `ReleaseFacts::require("<path>")` pre-launch guards,
//!   fail-closed `unknown` lineage rules, and constant-`false` `frob.authorization/1` flags.
//! - `FROB-REF-518`: Zero-PII / raw-frame / host-path / derived-tensor (`private-derived-tensor`)
//!   quarantine via monotone `WmMark` / `Marked<T>` lineage (NEVER echoes leaked PII or values!).

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use frob_core::canon::CanonWriter;
use frob_core::json::{Limits, admit};
use frob_core::registry::toml::{self, Fields, Value};
use frob_weights::{WeightId, domain_hash_hex, domain_hash_reader_hex};

use crate::WorldModelError;

/// Maximum byte size accepted for `model_license.toml` and `model_manifest.toml` (`1 MiB`, `UWM-01` §4).
pub const MAX_MANIFEST_BYTES: usize = 1024 * 1024;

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

    #[must_use]
    pub fn private_namespace(&self) -> Option<&str> {
        match self {
            Self::Private(ns) => Some(ns.as_str()),
            Self::Synthetic | Self::Public => None,
        }
    }
}

/// Kind of prediction or action head declared in `[[head]]` (`UWM-01` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeadKind {
    Speed,
    EgoPath,
    CollisionRisk,
    Trajectories,
    Action,
    Other,
}

impl HeadKind {
    pub fn parse(raw: &str) -> Result<Self, WorldModelError> {
        match raw {
            "speed" => Ok(Self::Speed),
            "ego-path" => Ok(Self::EgoPath),
            "collision-risk" => Ok(Self::CollisionRisk),
            "trajectories" => Ok(Self::Trajectories),
            "action" => Ok(Self::Action),
            "other" => Ok(Self::Other),
            other => Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "invalid head kind `{other}`; expected speed|ego-path|collision-risk|trajectories|action|other"
                ),
            }),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Speed => "speed",
            Self::EgoPath => "ego-path",
            Self::CollisionRisk => "collision-risk",
            Self::Trajectories => "trajectories",
            Self::Action => "action",
            Self::Other => "other",
        }
    }
}

/// One declared output head in `model_manifest.toml` (`[[head]]`, `UWM-01` §2).
#[derive(Debug, Clone, PartialEq)]
pub struct HeadSpec {
    pub name: String,
    pub kind: HeadKind,
    pub output_shape: Vec<usize>,
    pub unit: String,
    pub frame: String,
    pub horizon_s: f64,
    pub dt_s: f64,
}

/// Tri-state lineage truth value (`yes | no | unknown`, fail-closed on `unknown`, `UWM-01` §2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriState {
    Yes,
    No,
    Unknown,
}

impl TriState {
    pub fn parse(raw: &str, field: &str) -> Result<Self, WorldModelError> {
        match raw {
            "yes" => Ok(Self::Yes),
            "no" => Ok(Self::No),
            "unknown" => Ok(Self::Unknown),
            other => Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "invalid lineage value `{other}` for `{field}`; expected yes|no|unknown"
                ),
            }),
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Yes => "yes",
            Self::No => "no",
            Self::Unknown => "unknown",
        }
    }

    /// Fail-closed interpretation (`yes` or `unknown` returns `true`).
    #[must_use]
    pub const fn is_fail_closed_true(self) -> bool {
        matches!(self, Self::Yes | Self::Unknown)
    }
}

/// Reference to a matched self-supervised checkpoint (`[lineage].ssl_checkpoint`, `UWM-01` §2).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SslCheckpointRef {
    pub kind: String,
    pub reference: String,
    pub blake3: String,
}

/// Typed release-fact value returned by [`ReleaseFacts::require`].
#[derive(Debug, Clone, PartialEq)]
pub enum FactValue {
    Str(String),
    Int(i64),
    Bool(bool),
    StrList(Vec<String>),
    Head(HeadSpec),
    Ssl(SslCheckpointRef),
}

/// Structured release-fact store with per-fact provenance (`[source]`) and `require` guard (`UWM-01` §2).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ReleaseFacts {
    pub facts: BTreeMap<String, FactValue>,
    pub sources: BTreeMap<String, String>,
    pub heads: Vec<HeadSpec>,
    pub write_taps: Vec<String>,
    pub token_layout: Option<String>,
    pub frame_stride: Option<u32>,
    pub resize_mode: Option<String>,
    pub backbone_cotrained_with_heads: Option<TriState>,
    pub cotrained_heads: Vec<String>,
    pub ssl_checkpoint: Option<SslCheckpointRef>,
    pub example_clips_in_training: Option<TriState>,
    pub worker_script_blake3: Option<String>,
    pub supports_random_init: Option<bool>,
    pub licence_id: Option<String>,
}

impl ReleaseFacts {
    /// Require a named release fact by dotted path (`UWM-01` §2).
    ///
    /// Refuses with `FROB-REF-512` citing `/manifest/<path>` and `observed: "absent"` when missing.
    pub fn require(&self, path: &str) -> Result<&FactValue, WorldModelError> {
        self.facts
            .get(path)
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: format!(
                    "pointer=/manifest/{path} observed=absent: required release fact `{path}` is absent from model_manifest.toml"
                ),
            })
    }

    /// Look up a declared head by name.
    #[must_use]
    pub fn head(&self, name: &str) -> Option<&HeadSpec> {
        self.heads.iter().find(|h| h.name == name)
    }

    /// Look up the first declared head of a given kind.
    #[must_use]
    pub fn head_of_kind(&self, kind: HeadKind) -> Option<&HeadSpec> {
        self.heads.iter().find(|h| h.kind == kind)
    }

    /// Fail-closed check: `yes` or `unknown` (or absent) means backbone co-training is assumed
    /// so variables predicted by co-trained heads are NEVER reported as emergent (`UWM-01` §2).
    #[must_use]
    pub fn backbone_cotrained_fail_closed(&self) -> bool {
        self.backbone_cotrained_with_heads
            .is_none_or(TriState::is_fail_closed_true)
    }

    /// Fail-closed check for whether a specific head/variable is co-trained with the backbone.
    #[must_use]
    pub fn is_head_cotrained_fail_closed(&self, head_name: &str) -> bool {
        match self.backbone_cotrained_with_heads {
            Some(TriState::No) => false,
            Some(TriState::Unknown) | None => true,
            Some(TriState::Yes) => {
                self.cotrained_heads.is_empty()
                    || self.cotrained_heads.iter().any(|h| h == head_name)
            }
        }
    }

    /// Fail-closed check: `yes` or `unknown` (or absent) keeps released example clips out of
    /// held-out test/validation splits (`UWM-01` §2, `UWM-02`).
    #[must_use]
    pub fn example_clips_excluded_from_heldout(&self) -> bool {
        self.example_clips_in_training
            .is_none_or(TriState::is_fail_closed_true)
    }

    /// Pre-flight check enforcing the needed-fields table of `UWM-01` §2 BEFORE any worker starts.
    pub fn require_for_verb(
        &self,
        verb: &str,
        needs_read_taps: bool,
    ) -> Result<(), WorldModelError> {
        match verb {
            "wm.infer" => {
                for p in [
                    "input.num_frames",
                    "input.fps_num",
                    "input.fps_den",
                    "input.frame_stride",
                    "input.width",
                    "input.height",
                    "input.resize",
                ] {
                    self.require(p)?;
                }
                if needs_read_taps {
                    self.require("taps.read")?;
                }
                Ok(())
            }
            "wm.audit-physics" => {
                let audit_head = self.heads.iter().find(|h| {
                    matches!(
                        h.kind,
                        HeadKind::Speed | HeadKind::EgoPath | HeadKind::Trajectories
                    )
                });
                let Some(h) = audit_head else {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "pointer=/manifest/head observed=absent: wm.audit-physics requires at least one declared head of kind speed, ego-path, or trajectories".to_owned(),
                    });
                };
                if h.unit.is_empty() || h.frame.is_empty() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "pointer=/manifest/head.{} observed=absent: audit head requires unit and frame",
                            h.name
                        ),
                    });
                }
                if matches!(h.kind, HeadKind::EgoPath | HeadKind::Trajectories)
                    && (!(h.horizon_s.is_finite() && h.horizon_s > 0.0)
                        || !(h.dt_s.is_finite() && h.dt_s > 0.0))
                {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "pointer=/manifest/head.{} observed=absent: spatial head requires positive horizon_s and dt_s",
                            h.name
                        ),
                    });
                }
                Ok(())
            }
            "wm.probe-latent" => {
                for p in [
                    "taps.read",
                    "input.num_frames",
                    "input.fps_num",
                    "input.fps_den",
                    "input.frame_stride",
                    "input.width",
                    "input.height",
                    "lineage.backbone_cotrained_with_heads",
                    "lineage.example_clips_in_training",
                ] {
                    self.require(p)?;
                }
                Ok(())
            }
            "wm.probe-latent:random-init" => {
                self.require_for_verb("wm.probe-latent", true)?;
                self.require("worker.supports_random_init")?;
                Ok(())
            }
            "wm.probe-latent:causal" => {
                self.require("taps.write")?;
                if self.write_taps.is_empty() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "pointer=/manifest/taps.write observed=empty: causal probing requires non-empty taps.write".to_owned(),
                    });
                }
                if self.heads.is_empty() {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: "pointer=/manifest/head observed=absent: causal probing requires declared heads".to_owned(),
                    });
                }
                Ok(())
            }
            "wm.decode-check" => {
                self.require("decoder.has_video_decoder")?;
                Ok(())
            }
            "wm.export-audit" => {
                self.require("licence.license_id")?;
                Ok(())
            }
            other => Err(WorldModelError::ManifestCorrupt {
                detail: format!("unknown verb `{other}` for ReleaseFacts::require_for_verb"),
            }),
        }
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
#[derive(Debug, Clone, PartialEq)]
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
    pub release_facts: ReleaseFacts,
}

/// Loaded and verified world-model checkpoint bundle ready for inference.
#[derive(Debug, Clone, PartialEq)]
pub struct LoadedWorldModel {
    pub bundle_dir: PathBuf,
    pub model_weight_id: WeightId,
    pub license: ModelLicense,
    pub manifest: WorldModelManifest,
}

impl LoadedWorldModel {
    /// Lineage mark of this loaded world model (`UWM-01` §5).
    #[must_use]
    pub fn mark(&self) -> WmMark {
        WmMark::from_model_license(&self.license)
    }
}

/// Monotone privacy & licence lineage mark (`UWM-01` §5, restriction of `N37-17`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WmMark {
    pub private_namespaces: BTreeSet<String>,
    pub licences: BTreeSet<String>,
}

impl WmMark {
    /// Construct a mark from a verified clip [`DatasetScope`] and optional clip-set licence.
    #[must_use]
    pub fn from_scope_and_licence(scope: &DatasetScope, licence: Option<&str>) -> Self {
        let mut private_namespaces = BTreeSet::new();
        if let Some(ns) = scope.private_namespace() {
            private_namespaces.insert(format!("private:{ns}"));
        }
        let mut licences = BTreeSet::new();
        if let Some(lic) = licence
            && !lic.trim().is_empty()
        {
            licences.insert(lic.to_owned());
        }
        Self {
            private_namespaces,
            licences,
        }
    }

    /// Construct a mark from a verified [`ModelLicense`].
    #[must_use]
    pub fn from_model_license(license: &ModelLicense) -> Self {
        let mut licences = BTreeSet::new();
        if !license.license_id.trim().is_empty() {
            licences.insert(license.license_id.clone());
        }
        Self {
            private_namespaces: BTreeSet::new(),
            licences,
        }
    }

    /// Join (monotone union) across parent marks: neither set can ever shrink along derivation.
    #[must_use]
    pub fn join(parents: &[&WmMark]) -> Self {
        let mut private_namespaces = BTreeSet::new();
        let mut licences = BTreeSet::new();
        for p in parents {
            private_namespaces.extend(p.private_namespaces.iter().cloned());
            licences.extend(p.licences.iter().cloned());
        }
        Self {
            private_namespaces,
            licences,
        }
    }

    /// True iff any ancestor carried a `private:*` namespace.
    #[must_use]
    pub fn is_private(&self) -> bool {
        !self.private_namespaces.is_empty()
    }

    /// Serialize canonical `<key>.mark.json` sidecar (`schema = "frob.wm.mark/1"`, `UWM-01` §5).
    pub fn to_sidecar_json(&self, parent_digests: &[String]) -> Result<String, WorldModelError> {
        let mut sorted_parents: Vec<&str> = parent_digests.iter().map(String::as_str).collect();
        sorted_parents.sort_unstable();
        let mut writer = CanonWriter::new();
        writer
            .value()
            .and_then(|v| {
                v.object(|o| {
                    o.array("licences", |a| {
                        for lic in &self.licences {
                            a.push_str(lic);
                        }
                        Ok(())
                    })?;
                    o.array("parent_digests", |a| {
                        for pd in &sorted_parents {
                            a.push_str(pd);
                        }
                        Ok(())
                    })?;
                    o.array("private_namespaces", |a| {
                        for ns in &self.private_namespaces {
                            a.push_str(ns);
                        }
                        Ok(())
                    })?;
                    o.str("schema", "frob.wm.mark/1")?;
                    Ok(())
                })
            })
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("failed encoding frob.wm.mark/1 sidecar: {e}"),
            })?;
        let canon = writer
            .finish()
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("failed finalizing frob.wm.mark/1 sidecar: {e}"),
            })?;
        Ok(String::from_utf8(canon.into_bytes()).expect("canonical JSON is UTF-8"))
    }

    /// Parse and validate a `<key>.mark.json` sidecar (`schema = "frob.wm.mark/1"`).
    pub fn from_sidecar_json(bytes: &[u8]) -> Result<(Self, Vec<String>), WorldModelError> {
        if bytes.len() > MAX_MANIFEST_BYTES {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "frob.wm.mark/1 sidecar exceeds cap ({} > {MAX_MANIFEST_BYTES})",
                    bytes.len()
                ),
            });
        }
        let admitted =
            admit(bytes, &Limits::default()).map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("malformed frob.wm.mark/1 sidecar JSON: {e}"),
            })?;
        let root = admitted.value();
        let schema = root.get("schema").and_then(|v| v.as_str()).ok_or_else(|| {
            WorldModelError::ManifestCorrupt {
                detail: "frob.wm.mark/1 sidecar missing `schema`".to_owned(),
            }
        })?;
        if schema != "frob.wm.mark/1" {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!("expected frob.wm.mark/1 sidecar schema, observed `{schema}`"),
            });
        }
        let mut private_namespaces = BTreeSet::new();
        for item in root
            .get("private_namespaces")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "frob.wm.mark/1 sidecar missing `private_namespaces` array".to_owned(),
            })?
        {
            let s = item
                .as_str()
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "frob.wm.mark/1 `private_namespaces` entries must be strings"
                        .to_owned(),
                })?;
            private_namespaces.insert(s.to_owned());
        }
        let mut licences = BTreeSet::new();
        for item in root
            .get("licences")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "frob.wm.mark/1 sidecar missing `licences` array".to_owned(),
            })?
        {
            let s = item
                .as_str()
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "frob.wm.mark/1 `licences` entries must be strings".to_owned(),
                })?;
            licences.insert(s.to_owned());
        }
        let mut parent_digests = Vec::new();
        for item in root
            .get("parent_digests")
            .and_then(|v| v.as_array())
            .ok_or_else(|| WorldModelError::ManifestCorrupt {
                detail: "frob.wm.mark/1 sidecar missing `parent_digests` array".to_owned(),
            })?
        {
            let s = item
                .as_str()
                .ok_or_else(|| WorldModelError::ManifestCorrupt {
                    detail: "frob.wm.mark/1 `parent_digests` entries must be strings".to_owned(),
                })?;
            parent_digests.push(s.to_owned());
        }
        Ok((
            Self {
                private_namespaces,
                licences,
            },
            parent_digests,
        ))
    }
}

/// Wrapper enforcing that derived values carry the monotone join of their parents' marks (`UWM-01` §5).
///
/// Intentionally has NO public constructor that accepts an arbitrary hand-crafted [`WmMark`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Marked<T> {
    value: T,
    mark: WmMark,
}

impl<T> Marked<T> {
    /// Introduce a root clip artifact stamped directly from its verified [`DatasetScope`].
    #[must_use]
    pub fn from_clip_scope(value: T, scope: &DatasetScope, clip_licence: Option<&str>) -> Self {
        Self {
            value,
            mark: WmMark::from_scope_and_licence(scope, clip_licence),
        }
    }

    /// Introduce a root model artifact stamped directly from its verified [`ModelLicense`].
    #[must_use]
    pub fn from_model_license(value: T, license: &ModelLicense) -> Self {
        Self {
            value,
            mark: WmMark::from_model_license(license),
        }
    }

    /// Derive a new marked value whose mark is strictly `WmMark::join(parents)`.
    #[must_use]
    pub fn derive<U>(parents: &[&WmMark], f: impl FnOnce() -> U) -> Marked<U> {
        Marked {
            value: f(),
            mark: WmMark::join(parents),
        }
    }

    #[must_use]
    pub const fn value(&self) -> &T {
        &self.value
    }

    #[must_use]
    pub const fn mark(&self) -> &WmMark {
        &self.mark
    }

    #[must_use]
    pub fn into_parts(self) -> (T, WmMark) {
        (self.value, self.mark)
    }
}

/// Classes of tensor-valued derived artifacts governed by `private-derived-tensor` (`UWM-01` §5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DerivedTensorClass {
    Frame,
    Latent,
    Activation,
    AnchorCovariance,
    DeltaZ,
    HeadWeights,
}

impl DerivedTensorClass {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Frame => "frame",
            Self::Latent => "latent",
            Self::Activation => "activation",
            Self::AnchorCovariance => "anchor-covariance",
            Self::DeltaZ => "delta-z",
            Self::HeadWeights => "head-weights",
        }
    }
}

/// Enforce `FROB-REF-518` (`private-derived-tensor`) on any tensor-valued field carrying a private mark.
pub fn enforce_derived_tensor_quarantine(
    mark: &WmMark,
    class: DerivedTensorClass,
    pointer: &str,
) -> Result<(), WorldModelError> {
    if !mark.is_private() {
        return Ok(());
    }
    let category = match class {
        DerivedTensorClass::Frame => "private-frame-blob",
        DerivedTensorClass::Latent
        | DerivedTensorClass::Activation
        | DerivedTensorClass::AnchorCovariance
        | DerivedTensorClass::DeltaZ
        | DerivedTensorClass::HeadWeights => "private-derived-tensor",
    };
    Err(WorldModelError::PrivacyFrameLeak {
        pointer: pointer.to_owned(),
        category: category.to_owned(),
    })
}

fn read_bounded_regular_file(
    path: &Path,
    cap: usize,
    err_fn: impl Fn(String) -> WorldModelError,
) -> Result<Vec<u8>, WorldModelError> {
    let meta = fs::symlink_metadata(path).map_err(|_| {
        err_fn(format!(
            "missing required file `{}`",
            path.file_name().and_then(|n| n.to_str()).unwrap_or("file")
        ))
    })?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return Err(err_fn("file must be a regular non-symlink file".to_owned()));
    }
    if meta.len() > cap as u64 {
        return Err(err_fn(format!(
            "file size {} exceeds bounded cap {cap}",
            meta.len()
        )));
    }
    let file = fs::File::open(path).map_err(|e| err_fn(format!("failed opening file: {e}")))?;
    let mut out = Vec::with_capacity(meta.len() as usize);
    file.take(cap as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|e| err_fn(format!("failed reading file: {e}")))?;
    if out.len() > cap {
        return Err(err_fn(format!("file grew past bounded cap {cap}")));
    }
    Ok(out)
}

/// Bounded pure-slice parser for `model_license.toml` (`FROB-REF-511`, <= 1 MiB, fuzz-target ready).
pub fn parse_model_license_toml(bytes: &[u8]) -> Result<ModelLicense, WorldModelError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(WorldModelError::LicenseUnverified {
            detail: format!(
                "model_license.toml size {} exceeds cap {MAX_MANIFEST_BYTES}",
                bytes.len()
            ),
        });
    }
    let lic_tbl = toml::parse(bytes).map_err(|e| WorldModelError::LicenseUnverified {
        detail: format!("malformed `model_license.toml`: {e}"),
    })?;
    let mut lf = Fields::new(lic_tbl, "model_license.toml");
    let model_id = lf
        .require_str("model_id")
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

    if files_tbl.is_empty() {
        return Err(WorldModelError::LicenseUnverified {
            detail: "model_license.toml `[files]` checksum table cannot be empty".to_owned(),
        });
    }
    let mut file_digests = BTreeMap::new();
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
        if !is_safe_bundle_relative_path(rel_name) {
            return Err(WorldModelError::LicenseUnverified {
                detail: format!("files entry `{rel_name}` must be a relative path inside bundle"),
            });
        }
        file_digests.insert(rel_name.clone(), expected_hex.to_owned());
    }

    Ok(ModelLicense {
        model_id,
        license_id,
        commercial_ok,
        redistribution_ok,
        source_ref,
        file_digests,
    })
}

fn parse_decimal_value(v: &Value, field: &str) -> Result<f64, WorldModelError> {
    match v {
        Value::Int(i) => Ok(*i as f64),
        Value::Str(s) => {
            let parsed: f64 = s.parse().map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("invalid decimal string `{s}` for `{field}`: {e}"),
            })?;
            if !parsed.is_finite() {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("non-finite decimal `{s}` for `{field}`"),
                });
            }
            Ok(parsed)
        }
        other => Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "`{field}` must be an integer or exact decimal string, found {}",
                other.type_name()
            ),
        }),
    }
}

fn parse_str_array(
    arr: Vec<frob_core::registry::toml::Spanned<Value>>,
    field: &str,
) -> Result<Vec<String>, WorldModelError> {
    let mut out = Vec::with_capacity(arr.len());
    for sp in arr {
        match sp.value {
            Value::Str(s) => out.push(s),
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "`{field}` must contain strings, found {}",
                        other.type_name()
                    ),
                });
            }
        }
    }
    Ok(out)
}

fn parse_usize_array(
    arr: Vec<frob_core::registry::toml::Spanned<Value>>,
    field: &str,
) -> Result<Vec<usize>, WorldModelError> {
    let mut out = Vec::with_capacity(arr.len());
    for sp in arr {
        match sp.value {
            Value::Int(i) if i >= 0 => {
                let d = usize::try_from(i).map_err(|_| WorldModelError::ManifestCorrupt {
                    detail: format!("`{field}` dimension {i} overflows usize"),
                })?;
                out.push(d);
            }
            other => {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "`{field}` must contain non-negative integers, found {}",
                        other.type_name()
                    ),
                });
            }
        }
    }
    Ok(out)
}

fn parse_authorization_table(auth_tbl: toml::Table) -> Result<(bool, bool, bool), WorldModelError> {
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
    Ok((
        execution_authorized,
        hardware_safety_signoff,
        sim_to_real_certified,
    ))
}

/// Bounded pure-slice parser for `model_manifest.toml` (`schema = "frob.worldmodel/1"`, <= 1 MiB).
///
/// Accepts both the full `UWM-01` §2 sectioned release-fact format (with `[input]`, `[[head]]`,
/// `[decoder]`, `[taps]`, `[lineage]`, `[licence]`, `[worker]`, `[authorization]`, `[source]`)
/// and the legacy flat M0 synthetic format, refusing unknown keys, non-`false` authorization
/// flags, and present sectioned release facts lacking a `[source]` entry (`FROB-REF-512`).
pub fn parse_world_model_manifest_toml(
    bytes: &[u8],
) -> Result<WorldModelManifest, WorldModelError> {
    if bytes.len() > MAX_MANIFEST_BYTES {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "model_manifest.toml size {} exceeds cap {MAX_MANIFEST_BYTES}",
                bytes.len()
            ),
        });
    }
    let man_tbl = toml::parse(bytes).map_err(|e| WorldModelError::ManifestCorrupt {
        detail: format!("malformed `model_manifest.toml`: {e}"),
    })?;

    // Detect sectioned UWM-01 §2 format vs legacy flat format.
    let is_sectioned = man_tbl.contains_key("licence")
        || man_tbl.contains_key("input")
        || man_tbl.contains_key("head")
        || man_tbl.contains_key("decoder")
        || man_tbl.contains_key("taps")
        || man_tbl.contains_key("lineage")
        || man_tbl.contains_key("worker")
        || man_tbl.contains_key("source");

    if is_sectioned {
        parse_sectioned_manifest(man_tbl)
    } else {
        parse_legacy_flat_manifest(man_tbl)
    }
}

fn parse_sectioned_manifest(man_tbl: toml::Table) -> Result<WorldModelManifest, WorldModelError> {
    // Extract every top-level field & subtable and finish `mf` BEFORE opening any child `Fields`,
    // so at most one `Fields` guard is ever live on the stack (eliminating nested drop-guard panics).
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
    let backend_hint = mf
        .opt_str("backend_hint")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?
        .unwrap_or_else(|| "track-a".to_owned());
    let ld_opt = mf
        .opt_int("latent_dim")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let in_tbl_opt = mf
        .opt_table("input")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let heads_arr_opt = mf
        .opt_array("head")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let dec_tbl_opt = mf
        .opt_table("decoder")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let taps_tbl_opt = mf
        .opt_table("taps")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let lin_tbl_opt = mf
        .opt_table("lineage")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let lic_tbl = mf
        .require_table("licence")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: format!("missing [licence] block: {e}"),
        })?;
    let wk_tbl_opt = mf
        .opt_table("worker")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    let auth_tbl =
        mf.require_table("authorization")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: format!("missing [authorization] block: {e}"),
            })?;
    let src_tbl = mf
        .opt_table("source")
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    mf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
        detail: e.to_string(),
    })?;

    let mut rf = ReleaseFacts::default();
    let mut present_fact_paths: Vec<String> = Vec::new();

    let mut latent_dim = 0usize;
    if let Some(ld_raw) = ld_opt {
        let Ok(ld) = usize::try_from(ld_raw) else {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "latent_dim must be non-negative".to_owned(),
            });
        };
        if ld == 0 {
            return Err(WorldModelError::ManifestCorrupt {
                detail: "latent_dim must be > 0 when present".to_owned(),
            });
        }
        latent_dim = ld;
        rf.facts
            .insert("latent_dim".to_owned(), FactValue::Int(ld_raw));
        present_fact_paths.push("latent_dim".to_owned());
    }

    let mut num_frames = 0usize;
    let mut fps_num = 0u32;
    let mut fps_den = 0u32;
    let mut frame_width = 0u32;
    let mut frame_height = 0u32;
    if let Some(in_tbl) = in_tbl_opt {
        let mut inf = Fields::new(in_tbl, "input");
        let nf_opt = inf
            .opt_int("num_frames")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let fn_opt = inf
            .opt_int("fps_num")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let fd_opt = inf
            .opt_int("fps_den")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let fs_opt = inf
            .opt_int("frame_stride")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let w_opt = inf
            .opt_int("width")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let h_opt = inf
            .opt_int("height")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let resize_opt = inf
            .opt_str("resize")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        inf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;

        if let Some(v) = nf_opt {
            let nf = usize::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.num_frames must be positive".to_owned(),
            })?;
            if nf == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.num_frames must be > 0".to_owned(),
                });
            }
            num_frames = nf;
            rf.facts
                .insert("input.num_frames".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.num_frames".to_owned());
        }
        if let Some(v) = fn_opt {
            let f = u32::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.fps_num must be positive".to_owned(),
            })?;
            if f == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.fps_num must be > 0".to_owned(),
                });
            }
            fps_num = f;
            rf.facts
                .insert("input.fps_num".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.fps_num".to_owned());
        }
        if let Some(v) = fd_opt {
            let f = u32::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.fps_den must be positive".to_owned(),
            })?;
            if f == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.fps_den must be > 0".to_owned(),
                });
            }
            fps_den = f;
            rf.facts
                .insert("input.fps_den".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.fps_den".to_owned());
        }
        if let Some(v) = fs_opt {
            let s = u32::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.frame_stride must be positive".to_owned(),
            })?;
            if s == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.frame_stride must be > 0".to_owned(),
                });
            }
            rf.frame_stride = Some(s);
            rf.facts
                .insert("input.frame_stride".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.frame_stride".to_owned());
        }
        if let Some(v) = w_opt {
            let w = u32::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.width must be positive".to_owned(),
            })?;
            if w == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.width must be > 0".to_owned(),
                });
            }
            frame_width = w;
            rf.facts.insert("input.width".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.width".to_owned());
        }
        if let Some(v) = h_opt {
            let h = u32::try_from(v).map_err(|_| WorldModelError::ManifestCorrupt {
                detail: "input.height must be positive".to_owned(),
            })?;
            if h == 0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "input.height must be > 0".to_owned(),
                });
            }
            frame_height = h;
            rf.facts
                .insert("input.height".to_owned(), FactValue::Int(v));
            present_fact_paths.push("input.height".to_owned());
        }
        if let Some(r) = resize_opt {
            rf.resize_mode = Some(r.clone());
            rf.facts
                .insert("input.resize".to_owned(), FactValue::Str(r));
            present_fact_paths.push("input.resize".to_owned());
        }
    }

    if let Some(heads_arr) = heads_arr_opt {
        for sp in heads_arr {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "[[head]] entry must be a table, found {}",
                            other.type_name()
                        ),
                    });
                }
            };
            let mut hf = Fields::new(tbl, "head");
            let name = hf
                .require_str("name")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
            let kind_str =
                hf.require_str("kind")
                    .map_err(|e| WorldModelError::ManifestCorrupt {
                        detail: e.to_string(),
                    })?;
            let shape_raw =
                hf.require_array("output_shape")
                    .map_err(|e| WorldModelError::ManifestCorrupt {
                        detail: e.to_string(),
                    })?;
            let unit = hf
                .opt_str("unit")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?
                .unwrap_or_default();
            let frame = hf
                .opt_str("frame")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?
                .unwrap_or_default();
            let horizon_sp = hf.take("horizon_s");
            let dt_sp = hf.take("dt_s");
            hf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;

            let kind = HeadKind::parse(&kind_str)?;
            if name.trim().is_empty() {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: "[[head]] `name` cannot be empty".to_owned(),
                });
            }
            let output_shape = parse_usize_array(shape_raw, "head.output_shape")?;
            let horizon_s = match horizon_sp {
                Some(sp_h) => parse_decimal_value(&sp_h.value, "head.horizon_s")?,
                None => 0.0,
            };
            let dt_s = match dt_sp {
                Some(sp_d) => parse_decimal_value(&sp_d.value, "head.dt_s")?,
                None => 0.0,
            };
            if horizon_s < 0.0 || dt_s < 0.0 {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "head `{name}` horizon_s ({horizon_s}) and dt_s ({dt_s}) must be >= 0"
                    ),
                });
            }
            let fact_key = format!("head.{name}");
            if rf.facts.contains_key(&fact_key) {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!("duplicate [[head]] name `{name}` in model_manifest.toml"),
                });
            }
            let spec = HeadSpec {
                name,
                kind,
                output_shape,
                unit,
                frame,
                horizon_s,
                dt_s,
            };
            rf.facts
                .insert(fact_key.clone(), FactValue::Head(spec.clone()));
            rf.heads.push(spec);
            present_fact_paths.push(fact_key);
        }
    }

    let mut has_decoder = false;
    if let Some(dec_tbl) = dec_tbl_opt {
        let mut df = Fields::new(dec_tbl, "decoder");
        let dec_opt =
            df.opt_bool("has_video_decoder")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        df.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
        if let Some(v) = dec_opt {
            has_decoder = v;
            rf.facts
                .insert("decoder.has_video_decoder".to_owned(), FactValue::Bool(v));
            present_fact_paths.push("decoder.has_video_decoder".to_owned());
        }
    }

    let mut tap_layers = Vec::new();
    if let Some(taps_tbl) = taps_tbl_opt {
        let mut tf = Fields::new(taps_tbl, "taps");
        let read_opt = tf
            .opt_array("read")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let write_opt = tf
            .opt_array("write")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let layout_opt =
            tf.opt_str("token_layout")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        tf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;

        if let Some(arr) = read_opt {
            let read = parse_str_array(arr, "taps.read")?;
            tap_layers = read.clone();
            rf.facts
                .insert("taps.read".to_owned(), FactValue::StrList(read));
            present_fact_paths.push("taps.read".to_owned());
        }
        if let Some(arr) = write_opt {
            let write = parse_str_array(arr, "taps.write")?;
            rf.write_taps = write.clone();
            rf.facts
                .insert("taps.write".to_owned(), FactValue::StrList(write));
            present_fact_paths.push("taps.write".to_owned());
        }
        if let Some(layout) = layout_opt {
            rf.token_layout = Some(layout.clone());
            rf.facts
                .insert("taps.token_layout".to_owned(), FactValue::Str(layout));
            present_fact_paths.push("taps.token_layout".to_owned());
        }
    }

    if let Some(lin_tbl) = lin_tbl_opt {
        let mut lf = Fields::new(lin_tbl, "lineage");
        let bc_opt = lf.opt_str("backbone_cotrained_with_heads").map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            }
        })?;
        let ch_opt =
            lf.opt_array("cotrained_heads")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        let ssl_opt =
            lf.opt_table("ssl_checkpoint")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        let ex_opt = lf.opt_str("example_clips_in_training").map_err(|e| {
            WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            }
        })?;
        lf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;

        if let Some(raw) = bc_opt {
            let ts = TriState::parse(&raw, "lineage.backbone_cotrained_with_heads")?;
            rf.backbone_cotrained_with_heads = Some(ts);
            rf.facts.insert(
                "lineage.backbone_cotrained_with_heads".to_owned(),
                FactValue::Str(raw),
            );
            present_fact_paths.push("lineage.backbone_cotrained_with_heads".to_owned());
        }
        if let Some(arr) = ch_opt {
            let heads = parse_str_array(arr, "lineage.cotrained_heads")?;
            rf.cotrained_heads = heads.clone();
            rf.facts.insert(
                "lineage.cotrained_heads".to_owned(),
                FactValue::StrList(heads),
            );
            present_fact_paths.push("lineage.cotrained_heads".to_owned());
        }
        if let Some(ssl_tbl) = ssl_opt {
            let mut sf = Fields::new(ssl_tbl, "lineage.ssl_checkpoint");
            let kind = sf
                .require_str("kind")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
            let reference = sf
                .opt_str("ref")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?
                .unwrap_or_default();
            let blake3 = sf
                .opt_str("blake3")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?
                .unwrap_or_default();
            sf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
            if !matches!(kind.as_str(), "pre-fine-tune" | "public-same-size" | "none") {
                return Err(WorldModelError::ManifestCorrupt {
                    detail: format!(
                        "invalid ssl_checkpoint.kind `{kind}`; expected pre-fine-tune|public-same-size|none"
                    ),
                });
            }
            let ssl_ref = SslCheckpointRef {
                kind,
                reference,
                blake3,
            };
            rf.ssl_checkpoint = Some(ssl_ref.clone());
            rf.facts
                .insert("lineage.ssl_checkpoint".to_owned(), FactValue::Ssl(ssl_ref));
            present_fact_paths.push("lineage.ssl_checkpoint".to_owned());
        }
        if let Some(raw) = ex_opt {
            let ts = TriState::parse(&raw, "lineage.example_clips_in_training")?;
            rf.example_clips_in_training = Some(ts);
            rf.facts.insert(
                "lineage.example_clips_in_training".to_owned(),
                FactValue::Str(raw),
            );
            present_fact_paths.push("lineage.example_clips_in_training".to_owned());
        }
    }

    let mut licf = Fields::new(lic_tbl, "licence");
    let licence_id =
        licf.require_str("license_id")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
    licf.finish()
        .map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
    rf.licence_id = Some(licence_id.clone());
    rf.facts
        .insert("licence.license_id".to_owned(), FactValue::Str(licence_id));
    present_fact_paths.push("licence.license_id".to_owned());

    if let Some(wk_tbl) = wk_tbl_opt {
        let mut wf = Fields::new(wk_tbl, "worker");
        let sb_opt = wf
            .opt_str("script_blake3")
            .map_err(|e| WorldModelError::ManifestCorrupt {
                detail: e.to_string(),
            })?;
        let sri_opt =
            wf.opt_bool("supports_random_init")
                .map_err(|e| WorldModelError::ManifestCorrupt {
                    detail: e.to_string(),
                })?;
        wf.finish().map_err(|e| WorldModelError::ManifestCorrupt {
            detail: e.to_string(),
        })?;
        if let Some(sb) = sb_opt {
            rf.worker_script_blake3 = Some(sb.clone());
            rf.facts
                .insert("worker.script_blake3".to_owned(), FactValue::Str(sb));
            present_fact_paths.push("worker.script_blake3".to_owned());
        }
        if let Some(sri) = sri_opt {
            rf.supports_random_init = Some(sri);
            rf.facts.insert(
                "worker.supports_random_init".to_owned(),
                FactValue::Bool(sri),
            );
            present_fact_paths.push("worker.supports_random_init".to_owned());
        }
    }

    let (execution_authorized, hardware_safety_signoff, sim_to_real_certified) =
        parse_authorization_table(auth_tbl)?;

    if let Some(st) = src_tbl {
        for (k, sp) in st.iter() {
            match &sp.value {
                Value::Str(s) if !s.trim().is_empty() => {
                    rf.sources.insert(k.clone(), s.clone());
                }
                Value::Str(_) => {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "pointer=/manifest/source/{k} observed=empty: [source] entry cannot be empty"
                        ),
                    });
                }
                other => {
                    return Err(WorldModelError::ManifestCorrupt {
                        detail: format!(
                            "pointer=/manifest/source/{k}: expected source string, found {}",
                            other.type_name()
                        ),
                    });
                }
            }
        }
    }

    // Rule (UWM-01 §2): every present release fact MUST have a `[source]` entry.
    for path in &present_fact_paths {
        if !rf.sources.contains_key(path) {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "pointer=/manifest/source/{path} observed=absent: present release fact `{path}` has no [source] entry"
                ),
            });
        }
    }

    Ok(WorldModelManifest {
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
        release_facts: rf,
    })
}

fn parse_legacy_flat_manifest(man_tbl: toml::Table) -> Result<WorldModelManifest, WorldModelError> {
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
    let tap_layers = match parse_str_array(tap_arr, "tap_layers") {
        Ok(v) => v,
        Err(e) => return Err(mf.fail(e)),
    };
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

    let (execution_authorized, hardware_safety_signoff, sim_to_real_certified) =
        parse_authorization_table(auth_tbl)?;

    let mut rf = ReleaseFacts {
        frame_stride: Some(1),
        resize_mode: Some("legacy-flat".to_owned()),
        ..ReleaseFacts::default()
    };
    rf.facts
        .insert("latent_dim".to_owned(), FactValue::Int(latent_dim_raw));
    rf.facts.insert(
        "input.num_frames".to_owned(),
        FactValue::Int(num_frames_raw),
    );
    rf.facts
        .insert("input.fps_num".to_owned(), FactValue::Int(fps_num_raw));
    rf.facts
        .insert("input.fps_den".to_owned(), FactValue::Int(fps_den_raw));
    rf.facts
        .insert("input.frame_stride".to_owned(), FactValue::Int(1));
    rf.facts
        .insert("input.width".to_owned(), FactValue::Int(frame_width_raw));
    rf.facts
        .insert("input.height".to_owned(), FactValue::Int(frame_height_raw));
    rf.facts.insert(
        "input.resize".to_owned(),
        FactValue::Str("legacy-flat".to_owned()),
    );
    rf.facts.insert(
        "decoder.has_video_decoder".to_owned(),
        FactValue::Bool(has_decoder),
    );
    rf.facts.insert(
        "taps.read".to_owned(),
        FactValue::StrList(tap_layers.clone()),
    );

    Ok(WorldModelManifest {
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
        release_facts: rf,
    })
}

/// Load and verify a world-model checkpoint directory (`wm.load`), enforcing `FROB-REF-511`
/// (license & streaming BLAKE3 file checksums) and `FROB-REF-512` (manifest schema, `[source]`
/// citations, licence match, and constant-`false` authorization flags).
pub fn load_and_verify_bundle(
    bundle_dir: impl AsRef<Path>,
    admitted_licenses: &[&str],
) -> Result<LoadedWorldModel, WorldModelError> {
    let dir = bundle_dir.as_ref();
    let license_path = dir.join("model_license.toml");
    let license_bytes = read_bounded_regular_file(&license_path, MAX_MANIFEST_BYTES, |detail| {
        WorldModelError::LicenseUnverified { detail }
    })?;
    let mut license = parse_model_license_toml(&license_bytes)?;

    if !admitted_licenses.iter().any(|&a| a == license.license_id) {
        return Err(WorldModelError::LicenseUnverified {
            detail: format!(
                "license_id `{}` is not in admitted license list",
                license.license_id
            ),
        });
    }

    let mut verified_digests = BTreeMap::new();
    let mut root_preimage = String::new();
    for (rel_name, expected_hex) in &license.file_digests {
        if !is_safe_bundle_relative_path(rel_name) {
            return Err(WorldModelError::LicenseUnverified {
                detail: format!("files entry `{rel_name}` must be a relative path inside bundle"),
            });
        }
        let segments: Vec<&str> = rel_name.split('/').collect();
        let mut target_path = dir.to_path_buf();
        for (idx, seg) in segments.iter().enumerate() {
            target_path.push(seg);
            let meta = fs::symlink_metadata(&target_path).map_err(|_| {
                WorldModelError::LicenseUnverified {
                    detail: format!("checksum-pinned file `{rel_name}` is missing from bundle"),
                }
            })?;
            let is_leaf = idx + 1 == segments.len();
            if meta.file_type().is_symlink() {
                return Err(WorldModelError::LicenseUnverified {
                    detail: format!(
                        "checksum-pinned file `{rel_name}` traverses a symlink inside bundle"
                    ),
                });
            }
            if is_leaf {
                if !meta.file_type().is_file() {
                    return Err(WorldModelError::LicenseUnverified {
                        detail: format!(
                            "checksum-pinned file `{rel_name}` must be a regular non-symlink file"
                        ),
                    });
                }
            } else if !meta.file_type().is_dir() {
                return Err(WorldModelError::LicenseUnverified {
                    detail: format!(
                        "checksum-pinned file `{rel_name}` has non-directory parent component"
                    ),
                });
            }
        }
        let mut file =
            fs::File::open(&target_path).map_err(|_| WorldModelError::LicenseUnverified {
                detail: format!("checksum-pinned file `{rel_name}` is unreadable in bundle"),
            })?;
        let actual_hex = domain_hash_reader_hex("frob.wm.file/1", &mut file).map_err(|e| {
            WorldModelError::LicenseUnverified {
                detail: format!("failed hashing checksum-pinned file `{rel_name}`: {e}"),
            }
        })?;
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
        verified_digests.insert(rel_name.clone(), format!("b3:{actual_hex}"));
    }
    license.file_digests = verified_digests;

    let manifest_path = dir.join("model_manifest.toml");
    let manifest_bytes = read_bounded_regular_file(&manifest_path, MAX_MANIFEST_BYTES, |detail| {
        WorldModelError::ManifestCorrupt { detail }
    })?;
    let mut manifest = parse_world_model_manifest_toml(&manifest_bytes)?;
    if manifest.model_id != license.model_id {
        return Err(WorldModelError::ManifestCorrupt {
            detail: format!(
                "manifest model_id `{}` disagrees with license model_id `{}`",
                manifest.model_id, license.model_id
            ),
        });
    }
    if let Some(ref man_lic) = manifest.release_facts.licence_id {
        if man_lic != &license.license_id {
            return Err(WorldModelError::ManifestCorrupt {
                detail: format!(
                    "pointer=/manifest/licence.license_id: manifest licence `{man_lic}` disagrees with model_license.toml `{}`",
                    license.license_id
                ),
            });
        }
    } else {
        // Populate licence fact for legacy flat manifests so wm.export-audit sees the verified licence.
        manifest.release_facts.licence_id = Some(license.license_id.clone());
        manifest.release_facts.facts.insert(
            "licence.license_id".to_owned(),
            FactValue::Str(license.license_id.clone()),
        );
    }

    let root_hex = domain_hash_hex("frob.worldmodel.root/1", root_preimage.as_bytes());
    let model_weight_id = WeightId::from_hex_str(&root_hex).expect("64 hex");

    Ok(LoadedWorldModel {
        bundle_dir: dir.to_path_buf(),
        model_weight_id,
        license,
        manifest,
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

/// Tensor-valued metadata keys forbidden inside unredacted `private:*` exports (`private-derived-tensor`).
const FORBIDDEN_DERIVED_TENSOR_KEYS: &[&str] = &[
    "latent",
    "latents",
    "activation",
    "activations",
    "anchor_covariance",
    "delta_z",
    "head_weights",
    "probe_weights",
];

/// Private audit strings can carry a host path or identifying text even in
/// fields that are normally short labels. Do not classify units like m/s or
/// model IDs like org/model as absolute paths.
pub(crate) fn private_text_category(text: &str) -> Option<&'static str> {
    if looks_like_host_path(text)
        || text
            .split(|c: char| c.is_whitespace() || matches!(c, '=' | '"' | '\'' | '(' | '['))
            .any(|part| part.starts_with('/') || part.starts_with(r"\\"))
    {
        return Some("private-host-path");
    }
    let low = text.to_ascii_lowercase();
    [
        "gps=",
        "gps:",
        "gps_lat",
        "gps_lon",
        "latitude=",
        "longitude=",
        "exif",
        "license_plate",
        "raw_frame",
        "image_base64",
    ]
    .iter()
    .any(|tok| low.contains(tok))
    .then_some("private-pii-field")
}

fn private_key_category(key: &str) -> Option<&'static str> {
    if let Some(category) = private_text_category(key) {
        return Some(category);
    }
    let lower = key.to_ascii_lowercase();
    if matches!(lower.as_str(), "lat" | "lon")
        || FORBIDDEN_PRIVATE_KEYS
            .iter()
            .any(|&bad| lower.contains(bad))
    {
        Some("private-pii-field")
    } else if FORBIDDEN_DERIVED_TENSOR_KEYS
        .iter()
        .any(|&bad| lower.contains(bad))
    {
        Some("private-derived-tensor")
    } else {
        None
    }
}

/// Inspect a map of metadata fields for `private:*` privacy violations (`FROB-REF-518`).
///
/// Crucially, the returned `WorldModelError::PrivacyFrameLeak` NEVER echoes the offending
/// value (PII, GPS coordinate, host path, or derived tensor) — only the structural pointer and category.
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
        if let Some(category) = private_key_category(k).or_else(|| private_text_category(v)) {
            // Map keys are data too. Never interpolate them into a refusal.
            return Err(WorldModelError::PrivacyFrameLeak {
                pointer: "/export/redaction".to_owned(),
                category: category.to_owned(),
            });
        }
    }
    Ok(())
}

/// Strip disallowed metadata fields, replace derived tensor values and host paths with digest
/// tokens when `--redact-private` is explicitly requested (`UWM-01` §5).
#[must_use]
pub fn redact_private_metadata(metadata: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for (k, v) in metadata {
        let value = match private_key_category(k) {
            Some("private-derived-tensor") => {
                let d_hex = domain_hash_hex("frob.wm.redacted_tensor/1", v.as_bytes());
                format!("<redacted-tensor:b3:{}>", &d_hex[..16])
            }
            Some(_) => continue,
            None => match private_text_category(v) {
                Some("private-host-path") => {
                    let d_hex = domain_hash_hex("frob.wm.redacted_path/1", v.as_bytes());
                    format!("<redacted:b3:{}>", &d_hex[..16])
                }
                Some(_) => redact_private_text(v),
                None => v.clone(),
            },
        };
        out.insert(k.clone(), value);
    }
    out
}

pub(crate) fn redact_private_text(text: &str) -> String {
    let d_hex = domain_hash_hex("frob.wm.redacted_note/1", text.as_bytes());
    format!("<redacted:b3:{}>", &d_hex[..16])
}

fn is_safe_bundle_relative_path(rel_name: &str) -> bool {
    // Reject `:` and ASCII control chars (`\n`, `\r`, `\0`, etc.) in addition to
    // path-traversal forms because `root_preimage` frames rows as `<rel_name>:<hex>\n`.
    if rel_name.is_empty()
        || rel_name.contains(':')
        || rel_name.bytes().any(|b| b < 0x20 || b == 0x7f)
        || rel_name.contains('\\')
        || rel_name.starts_with('/')
        || rel_name.ends_with('/')
        || rel_name.contains("//")
        || rel_name.contains("..")
    {
        return false;
    }
    if rel_name
        .split('/')
        .any(|seg| seg.is_empty() || seg == "." || seg == "..")
    {
        return false;
    }
    let mut saw_any = false;
    for comp in Path::new(rel_name).components() {
        if !matches!(comp, std::path::Component::Normal(_)) {
            return false;
        }
        saw_any = true;
    }
    saw_any
}

pub(crate) fn looks_like_host_path(v: &str) -> bool {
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
            "model_id = \"wm-test\"\nlicense_id = \"Apache-2.0\"\ncommercial_ok = true\nredistribution_ok = true\nsource_ref = \"synthetic\"\n\n[files]\n\"weights.bin\" = \"b3:{w_hex}\"\n"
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

    #[test]
    fn manifest_release_facts_roundtrip_and_sources() {
        let full = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"wm-test\"\n",
            "backend_hint = \"track-a\"\n",
            "latent_dim = 1408\n",
            "[input]\n",
            "num_frames = 16\n",
            "fps_num = 8\n",
            "fps_den = 1\n",
            "frame_stride = 1\n",
            "width = 256\n",
            "height = 256\n",
            "resize = \"squash_area\"\n",
            "[[head]]\n",
            "name = \"speed_mps\"\n",
            "kind = \"speed\"\n",
            "output_shape = [1]\n",
            "unit = \"m/s\"\n",
            "frame = \"forward_left\"\n",
            "horizon_s = \"0.0\"\n",
            "dt_s = \"0.1\"\n",
            "[[head]]\n",
            "name = \"trajectory_xy\"\n",
            "kind = \"trajectories\"\n",
            "output_shape = [6, 64, 2]\n",
            "unit = \"m\"\n",
            "frame = \"forward_left\"\n",
            "horizon_s = \"6.4\"\n",
            "dt_s = \"0.1\"\n",
            "[decoder]\n",
            "has_video_decoder = false\n",
            "[taps]\n",
            "read = [\"encoder.layer.0\", \"pool\"]\n",
            "write = [\"encoder.layer.0\", \"pool\"]\n",
            "token_layout = \"t h w\"\n",
            "[lineage]\n",
            "backbone_cotrained_with_heads = \"yes\"\n",
            "cotrained_heads = [\"trajectory_xy\", \"speed_mps\"]\n",
            "ssl_checkpoint = { kind = \"none\", ref = \"\", blake3 = \"\" }\n",
            "example_clips_in_training = \"yes\"\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[worker]\n",
            "script_blake3 = \"b3:deadbeef\"\n",
            "supports_random_init = true\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"latent_dim\" = \"config.json:/feature_dim\"\n",
            "\"input.num_frames\" = \"config.json:/num_frames\"\n",
            "\"input.fps_num\" = \"config.json:/fps\"\n",
            "\"input.fps_den\" = \"config.json:/fps\"\n",
            "\"input.frame_stride\" = \"config.json:/fps\"\n",
            "\"input.width\" = \"config.json:/image_size\"\n",
            "\"input.height\" = \"config.json:/image_size\"\n",
            "\"input.resize\" = \"config.json:/resize_mode\"\n",
            "\"head.speed_mps\" = \"config.json:/speed\"\n",
            "\"head.trajectory_xy\" = \"config.json:/trajectory\"\n",
            "\"decoder.has_video_decoder\" = \"config.json:/lineage/note\"\n",
            "\"taps.read\" = \"measured:named_modules\"\n",
            "\"taps.write\" = \"measured:named_modules\"\n",
            "\"taps.token_layout\" = \"config.json:/token_grid\"\n",
            "\"lineage.backbone_cotrained_with_heads\" = \"model-card:TRAINING.md\"\n",
            "\"lineage.cotrained_heads\" = \"config.json:/lineage\"\n",
            "\"lineage.ssl_checkpoint\" = \"config.json:/backbone/name\"\n",
            "\"lineage.example_clips_in_training\" = \"examples/README.json\"\n",
            "\"licence.license_id\" = \"LICENSE-WEIGHTS\"\n",
            "\"worker.script_blake3\" = \"measured:b3sum\"\n",
            "\"worker.supports_random_init\" = \"measured:BADAS3Model\"\n",
        );
        let dir = write_bundle("full-sectioned", full);
        let loaded = load_and_verify_bundle(&dir, DEFAULT_ADMITTED_LICENSES).unwrap();
        assert_eq!(loaded.manifest.num_frames, 16);
        assert_eq!(loaded.manifest.latent_dim, 1408);
        assert_eq!(loaded.manifest.release_facts.heads.len(), 2);
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.infer", true)
                .is_ok()
        );
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.audit-physics", false)
                .is_ok()
        );
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.probe-latent:random-init", true)
                .is_ok()
        );
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.probe-latent:causal", true)
                .is_ok()
        );
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.decode-check", false)
                .is_ok()
        );
        assert!(
            loaded
                .manifest
                .release_facts
                .require_for_verb("wm.export-audit", false)
                .is_ok()
        );

        // Stripping [source] for input.num_frames must refuse with 512 naming /manifest/source/input.num_frames.
        let no_src = full.replace("\"input.num_frames\" = \"config.json:/num_frames\"\n", "");
        let dir_nosrc = write_bundle("missing-source", &no_src);
        let err = load_and_verify_bundle(&dir_nosrc, DEFAULT_ADMITTED_LICENSES).unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-512");
        assert!(
            err.to_string()
                .contains("/manifest/source/input.num_frames")
        );
    }

    #[test]
    fn manifest_absent_fact_refused_per_verb_512() {
        // Minimal valid manifest: only schema, model_id, [licence], [authorization], [source].
        let minimal = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"wm-test\"\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"licence.license_id\" = \"LICENSE\"\n",
        );
        let dir = write_bundle("minimal-partial", minimal);
        let loaded = load_and_verify_bundle(&dir, DEFAULT_ADMITTED_LICENSES).unwrap();
        let err_inf = loaded
            .manifest
            .release_facts
            .require_for_verb("wm.infer", false)
            .unwrap_err();
        assert_eq!(err_inf.refusal_code(), "FROB-REF-512");
        assert!(err_inf.to_string().contains("/manifest/input.num_frames"));
        assert!(err_inf.to_string().contains("observed=absent"));

        let err_aud = loaded
            .manifest
            .release_facts
            .require_for_verb("wm.audit-physics", false)
            .unwrap_err();
        assert_eq!(err_aud.refusal_code(), "FROB-REF-512");
        assert!(err_aud.to_string().contains("observed=absent"));
    }

    #[test]
    fn manifest_unknown_lineage_is_fail_closed() {
        let unknown_lin = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"wm-test\"\n",
            "[lineage]\n",
            "backbone_cotrained_with_heads = \"unknown\"\n",
            "example_clips_in_training = \"unknown\"\n",
            "[licence]\n",
            "license_id = \"Apache-2.0\"\n",
            "[authorization]\n",
            "execution_authorized = false\n",
            "hardware_safety_signoff = false\n",
            "sim_to_real_certified = false\n",
            "[source]\n",
            "\"lineage.backbone_cotrained_with_heads\" = \"model-card:unknown\"\n",
            "\"lineage.example_clips_in_training\" = \"model-card:unknown\"\n",
            "\"licence.license_id\" = \"LICENSE\"\n",
        );
        let m = parse_world_model_manifest_toml(unknown_lin.as_bytes()).unwrap();
        assert!(m.release_facts.backbone_cotrained_fail_closed());
        assert!(m.release_facts.is_head_cotrained_fail_closed("speed_mps"));
        assert!(m.release_facts.example_clips_excluded_from_heldout());
    }

    #[test]
    fn mark_join_monotone_over_lineage() {
        // 1,000 random derivation DAGs (seed 1): no derived mark lacks any ancestor namespace or licence.
        let mut state: u64 = 1;
        let mut next_u64 = || {
            state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
            let mut z = state;
            z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
            z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
            z ^ (z >> 31)
        };
        let scopes = [
            DatasetScope::Synthetic,
            DatasetScope::Public,
            DatasetScope::Private("fleet-a".to_owned()),
            DatasetScope::Private("fleet-b".to_owned()),
        ];
        let lics = [
            "Apache-2.0",
            "MIT",
            "CC-BY-NC-4.0",
            "Nexar-Open-Research-1.0",
        ];
        for _ in 0..1000 {
            let mut nodes: Vec<WmMark> = Vec::new();
            for _ in 0..4 {
                let sc = &scopes[(next_u64() as usize) % scopes.len()];
                let lc = lics[(next_u64() as usize) % lics.len()];
                nodes.push(WmMark::from_scope_and_licence(sc, Some(lc)));
            }
            for _ in 0..6 {
                let a = (next_u64() as usize) % nodes.len();
                let b = (next_u64() as usize) % nodes.len();
                let derived = Marked::<u32>::derive(&[&nodes[a], &nodes[b]], || 42);
                assert!(
                    nodes[a]
                        .private_namespaces
                        .is_subset(&derived.mark().private_namespaces)
                );
                assert!(
                    nodes[b]
                        .private_namespaces
                        .is_subset(&derived.mark().private_namespaces)
                );
                assert!(nodes[a].licences.is_subset(&derived.mark().licences));
                assert!(nodes[b].licences.is_subset(&derived.mark().licences));
                nodes.push(derived.mark().clone());
            }
        }
    }

    #[test]
    fn privacy_guard_blocks_raw_frame_export_518() {
        let mut meta = BTreeMap::new();
        meta.insert(
            "raw_frame_path".to_owned(),
            "/Users/secret/private_dashcam_frame_001.png".to_owned(),
        );
        meta.insert("gps_lat".to_owned(), "37.774929".to_owned());
        let err =
            enforce_privacy_quarantine(&DatasetScope::Private("dashcam".to_owned()), &meta, true)
                .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-518");
        let msg = err.to_string();
        assert!(!msg.contains("/Users/secret"), "must never echo host path");
        assert!(!msg.contains("37.774929"), "must never echo GPS value");

        // Even with contains_raw_frames=false, private metadata holding host path/GPS refuses 518.
        let err2 =
            enforce_privacy_quarantine(&DatasetScope::Private("dashcam".to_owned()), &meta, false)
                .unwrap_err();
        assert_eq!(err2.refusal_code(), "FROB-REF-518");
        assert!(!err2.to_string().contains("37.774929"));
        assert!(!err2.to_string().contains("/Users/secret"));
    }

    #[test]
    fn privacy_guard_never_echoes_private_keys_or_keeps_their_values() {
        let private = DatasetScope::Private("dashcam".to_owned());
        for key in [
            "/Users/private-sentinel/clip",
            "GPS=private-sentinel",
            "head_weights:/home/private-sentinel/clip",
            "lat",
            "lon",
        ] {
            let fields = BTreeMap::from([
                (key.to_owned(), "private-value".to_owned()),
                ("latency_ms".to_owned(), "42".to_owned()),
            ]);
            let err = enforce_privacy_quarantine(&private, &fields, false).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-518");
            assert!(!err.to_string().contains("private-sentinel"));
            assert!(!err.to_string().contains("private-value"));
            let safe = redact_private_metadata(&fields);
            assert_eq!(safe.len(), 1);
            assert_eq!(safe["latency_ms"], "42");
        }
    }

    #[test]
    fn privacy_guard_blocks_derived_tensor_export_518() {
        let priv_mark = WmMark::from_scope_and_licence(
            &DatasetScope::Private("dashcam".to_owned()),
            Some("Apache-2.0"),
        );
        for (class, ptr) in [
            (DerivedTensorClass::Latent, "/export/latent"),
            (
                DerivedTensorClass::AnchorCovariance,
                "/export/anchor_covariance",
            ),
            (DerivedTensorClass::DeltaZ, "/export/delta_z"),
        ] {
            let err = enforce_derived_tensor_quarantine(&priv_mark, class, ptr).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-518");
            assert!(err.to_string().contains("private-derived-tensor"));
        }
        let mut meta = BTreeMap::new();
        meta.insert("latent".to_owned(), "[0.1, 0.2, 0.3]".to_owned());
        meta.insert("anchor_covariance".to_owned(), "[[1.0]]".to_owned());
        meta.insert("delta_z".to_owned(), "[0.5]".to_owned());
        meta.insert("weather".to_owned(), "rain".to_owned());
        let err =
            enforce_privacy_quarantine(&DatasetScope::Private("dashcam".to_owned()), &meta, false)
                .unwrap_err();
        assert_eq!(err.refusal_code(), "FROB-REF-518");
        assert!(err.to_string().contains("private-derived-tensor"));
        let redacted = redact_private_metadata(&meta);
        assert_eq!(redacted.get("weather").map(String::as_str), Some("rain"));
        assert!(redacted["latent"].starts_with("<redacted-tensor:b3:"));
        assert!(redacted["anchor_covariance"].starts_with("<redacted-tensor:b3:"));
        assert!(redacted["delta_z"].starts_with("<redacted-tensor:b3:"));
        assert!(!redacted["latent"].contains("0.1"));
    }

    #[test]
    fn sectioned_manifest_rejects_duplicate_empty_or_negative_head() {
        let dup = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"m\"\n",
            "[[head]]\nname = \"speed\"\nkind = \"speed\"\noutput_shape = [1]\n",
            "[[head]]\nname = \"speed\"\nkind = \"speed\"\noutput_shape = [1]\n",
            "[licence]\nlicense_id = \"Apache-2.0\"\n",
            "[authorization]\nexecution_authorized = false\nhardware_safety_signoff = false\nsim_to_real_certified = false\n",
            "[source]\n\"head.speed\" = \"a\"\n\"licence.license_id\" = \"b\"\n",
        );
        assert!(parse_world_model_manifest_toml(dup.as_bytes()).is_err());

        let neg = concat!(
            "schema = \"frob.worldmodel/1\"\n",
            "model_id = \"m\"\n",
            "[[head]]\nname = \"traj\"\nkind = \"trajectories\"\noutput_shape = [6, 64, 2]\nhorizon_s = \"-1.0\"\n",
            "[licence]\nlicense_id = \"Apache-2.0\"\n",
            "[authorization]\nexecution_authorized = false\nhardware_safety_signoff = false\nsim_to_real_certified = false\n",
            "[source]\n\"head.traj\" = \"a\"\n\"licence.license_id\" = \"b\"\n",
        );
        assert!(parse_world_model_manifest_toml(neg.as_bytes()).is_err());
    }

    #[test]
    fn license_rejects_non_normal_paths_and_intermediate_dir_symlinks() {
        for bad_rel in [
            "./weights.bin",
            "sub/./weights.bin",
            "sub//weights.bin",
            "sub/",
            "weights:forged.bin",
            "weights\\nforged.bin",
        ] {
            let lic = format!(
                "model_id = \"wm-test\"\nlicense_id = \"Apache-2.0\"\ncommercial_ok = true\nredistribution_ok = true\nsource_ref = \"synthetic\"\n\n[files]\n\"{bad_rel}\" = \"b3:{}\"\n",
                "aa".repeat(32)
            );
            let err = parse_model_license_toml(lic.as_bytes()).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-511");
        }

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;

            let seq = LICENSE_TEST_SEQ.fetch_add(1, Ordering::Relaxed);
            let base = std::env::temp_dir().join(format!(
                "frob-wm-symlink-escape-{}-{seq}",
                std::process::id()
            ));
            let outside = base.join("outside");
            let bundle = base.join("bundle");
            fs::create_dir_all(&outside).expect("create outside");
            fs::create_dir_all(&bundle).expect("create bundle");

            let secret_bytes = b"outside-secret-payload";
            let secret_hex = domain_hash_hex("frob.wm.file/1", secret_bytes);
            fs::write(outside.join("secret.bin"), secret_bytes).expect("write outside file");
            symlink(&outside, bundle.join("sub")).expect("create intermediate dir symlink");

            let lic = format!(
                "model_id = \"wm-test\"\nlicense_id = \"Apache-2.0\"\ncommercial_ok = true\nredistribution_ok = true\nsource_ref = \"synthetic\"\n\n[files]\n\"sub/secret.bin\" = \"b3:{secret_hex}\"\n"
            );
            let manifest = concat!(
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
            fs::write(bundle.join("model_license.toml"), lic).expect("write license");
            fs::write(bundle.join("model_manifest.toml"), manifest).expect("write manifest");

            let err = load_and_verify_bundle(&bundle, DEFAULT_ADMITTED_LICENSES).unwrap_err();
            assert_eq!(err.refusal_code(), "FROB-REF-511");
            assert!(err.to_string().contains("symlink"));
        }
    }
}
