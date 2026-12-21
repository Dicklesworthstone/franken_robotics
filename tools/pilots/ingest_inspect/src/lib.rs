#![deny(unsafe_code)]

//! Standalone zero-dependency twin-package checklist inspector for `PILOT-HAB-03`
//! (`N19c-01`, `WP-32`, §19.13, §19.5.1, `KILL-INGEST`, `KA-429`, `CX-184`, `CX-185`).
//!
//! Reads a twin package manifest (JSON file or package directory containing
//! `DIGITAL_TWIN_INDEX.json` / `twin_package.json`) and evaluates the seven frozen
//! checklist items strictly from the package's files alone, emitting digests,
//! ratios, and verdicts without ever copying private package content.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

/// Minimum tetrahedron volume ratio `V / L^3` required to exclude reflection degeneracy
/// (`§19.5.1`, `KA-429`, `CX-184`, `CX-185`).
pub const TETRA_RATIO_MIN: f64 = 0.01;

/// Per-item inspection verdict (`N19c-01` step 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemVerdict {
    /// Item is explicitly and completely present in the inspected files.
    Present,
    /// Item is only partially populated or fails a quantitative threshold.
    Partial,
    /// Package files do not settle the item unambiguously (e.g., unstated axis convention).
    Ambiguous,
    /// Item is missing from the inspected files.
    Absent,
}

impl ItemVerdict {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Present => "present",
            Self::Partial => "partial",
            Self::Ambiguous => "ambiguous",
            Self::Absent => "absent",
        }
    }
}

/// Highest supportable metric scale label (§19.5.1 / `N19c-01`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScaleLabel {
    RelativeOnly,
    Estimated,
    Witnessed,
    Surveyed,
}

impl ScaleLabel {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RelativeOnly => "relative-only",
            Self::Estimated => "estimated",
            Self::Witnessed => "witnessed",
            Self::Surveyed => "surveyed",
        }
    }
}

/// Single checklist item result with package-relative path/field provenance.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChecklistItem {
    pub name: String,
    pub required: bool,
    pub verdict: ItemVerdict,
    pub path: Option<String>,
    pub note: String,
}

// Manifest keys use '/' on every host. A JSON pointer following '#' is
// relative to the named manifest, e.g. DIGITAL_TWIN_INDEX.json#/landmarks.
fn is_package_key(key: &str) -> bool {
    let (file, pointer) = key.split_once('#').unwrap_or((key, ""));
    let file = file.strip_prefix("./").unwrap_or(file);
    !key.contains(['\\', ':'])
        && !key.chars().any(char::is_control)
        && !file.starts_with("~/")
        && file.split('/').all(|part| !matches!(part, "" | "." | ".."))
        && (pointer.is_empty()
            || (pointer.starts_with('/')
                && !pointer.contains("//")
                && !pointer.split('/').any(|part| part == "..")))
}

// Free-form metadata can contain a private path. Keep only short, single
// tokens in the public notes and the known version namespace in the header.
fn public_token(value: &str) -> &str {
    if !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._+-".contains(&b))
    {
        value
    } else {
        "redacted"
    }
}

fn public_version(version: &str) -> &str {
    let token = version
        .strip_prefix("house-digital-twin-index/")
        .unwrap_or(version);
    if public_token(token) == token {
        version
    } else {
        "redacted"
    }
}

impl ChecklistItem {
    /// Construct a validated checklist item: `Present` without a non-empty path is refused.
    pub fn try_new(
        name: impl Into<String>,
        required: bool,
        verdict: ItemVerdict,
        path: Option<String>,
        note: impl Into<String>,
    ) -> Result<Self, String> {
        let name = name.into();
        let clean_path = path.and_then(|p| {
            let t = p.trim();
            if t.is_empty() {
                None
            } else {
                Some(t.to_owned())
            }
        });
        if clean_path.as_deref().is_some_and(|p| !is_package_key(p)) {
            return Err("inspected path must be a package-relative manifest key".to_owned());
        }
        if verdict == ItemVerdict::Present && clean_path.is_none() {
            return Err(format!(
                "checklist item `{name}` has verdict `present` without a non-empty inspected path"
            ));
        }
        Ok(Self {
            name,
            required,
            verdict,
            path: clean_path,
            note: note.into(),
        })
    }
}

/// Labelled 3-D landmark in the package's stated frame.
#[derive(Debug, Clone, PartialEq)]
pub struct Landmark {
    pub id: String,
    pub xyz_m: [f64; 3],
}

/// Scale witness record inside a twin package.
#[derive(Debug, Clone, PartialEq)]
pub struct ScaleWitness {
    pub object: String,
    pub true_size_m: f64,
    pub measured_size_m: f64,
    pub uncertainty_m: f64,
    pub surveyed: bool,
}

/// Tetrahedron volume check result for 4+ non-coplanar landmarks.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TetraCheck {
    pub volume_m3: f64,
    pub max_separation_m: f64,
    pub ratio: f64,
    pub passes: bool,
}

/// Compute `V = |det[B-A, C-A, D-A]| / 6`, `L = max_{i<j} ||p_i - p_j||`, and `V / L^3`
/// over four 3-D points (`N19c-01`, `KA-429`, `CX-184`).
#[must_use]
pub fn tetra_ratio(a: [f64; 3], b: [f64; 3], c: [f64; 3], d: [f64; 3]) -> TetraCheck {
    let ab = [b[0] - a[0], b[1] - a[1], b[2] - a[2]];
    let ac = [c[0] - a[0], c[1] - a[1], c[2] - a[2]];
    let ad = [d[0] - a[0], d[1] - a[1], d[2] - a[2]];
    let cross = [
        ac[1] * ad[2] - ac[2] * ad[1],
        ac[2] * ad[0] - ac[0] * ad[2],
        ac[0] * ad[1] - ac[1] * ad[0],
    ];
    let det = ab[0] * cross[0] + ab[1] * cross[1] + ab[2] * cross[2];
    let volume_m3 = det.abs() / 6.0;

    let pts = [a, b, c, d];
    let mut max_sep = 0.0_f64;
    for i in 0..4 {
        for j in (i + 1)..4 {
            let dx = pts[j][0] - pts[i][0];
            let dy = pts[j][1] - pts[i][1];
            let dz = pts[j][2] - pts[i][2];
            let dist = (dx * dx + dy * dy + dz * dz).sqrt();
            if dist > max_sep {
                max_sep = dist;
            }
        }
    }
    let ratio = if max_sep > 0.0 {
        volume_m3 / (max_sep * max_sep * max_sep)
    } else {
        0.0
    };
    TetraCheck {
        volume_m3,
        max_separation_m: max_sep,
        ratio,
        passes: ratio.is_finite() && ratio >= TETRA_RATIO_MIN,
    }
}

/// Highest finite 4-landmark ratio, or `None` without a usable tetrahedron.
#[must_use]
pub fn best_tetra_ratio(landmarks: &[Landmark]) -> Option<TetraCheck> {
    best_tetra_from_points(&landmarks.iter().collect::<Vec<_>>())
}

fn best_tetra_from_points(landmarks: &[&Landmark]) -> Option<TetraCheck> {
    if landmarks.len() < 4 {
        return None;
    }
    // Cap brute-force 4-combinations at 32 points while preserving all 6 coordinate extrema
    // so large landmark sets never miss their bounding tetrahedron.
    let indices: Vec<usize> = if landmarks.len() <= 32 {
        (0..landmarks.len()).collect()
    } else {
        let mut chosen: Vec<usize> = Vec::with_capacity(32);
        for axis in 0..3 {
            let mut min_i = 0usize;
            let mut max_i = 0usize;
            for (idx, lm) in landmarks.iter().enumerate() {
                if lm.xyz_m[axis] < landmarks[min_i].xyz_m[axis] {
                    min_i = idx;
                }
                if lm.xyz_m[axis] > landmarks[max_i].xyz_m[axis] {
                    max_i = idx;
                }
            }
            if !chosen.contains(&min_i) {
                chosen.push(min_i);
            }
            if !chosen.contains(&max_i) {
                chosen.push(max_i);
            }
        }
        let step = (landmarks.len() / 26).max(1);
        let mut idx = 0usize;
        while chosen.len() < 32 && idx < landmarks.len() {
            if !chosen.contains(&idx) {
                chosen.push(idx);
            }
            idx += step;
        }
        chosen
    };
    let mut best: Option<TetraCheck> = None;
    let n = indices.len();
    for a in 0..n {
        for b in (a + 1)..n {
            for c in (b + 1)..n {
                for d in (c + 1)..n {
                    let chk = tetra_ratio(
                        landmarks[indices[a]].xyz_m,
                        landmarks[indices[b]].xyz_m,
                        landmarks[indices[c]].xyz_m,
                        landmarks[indices[d]].xyz_m,
                    );
                    if chk.ratio.is_finite() && best.is_none_or(|prev| chk.ratio > prev.ratio) {
                        best = Some(chk);
                    }
                }
            }
        }
    }
    best
}

/// Determine the highest supportable [`ScaleLabel`] from an optional [`ScaleWitness`]
/// and whether the package claims metric units.
#[must_use]
pub fn scale_label_from_witness(
    witness: Option<&ScaleWitness>,
    has_metric_units: bool,
) -> ScaleLabel {
    let Some(w) = witness else {
        return if has_metric_units {
            ScaleLabel::Estimated
        } else {
            ScaleLabel::RelativeOnly
        };
    };
    if w.object.trim().is_empty()
        || !w.true_size_m.is_finite()
        || !w.measured_size_m.is_finite()
        || !w.uncertainty_m.is_finite()
        || w.true_size_m <= 0.0
        || w.measured_size_m <= 0.0
        || w.uncertainty_m <= 0.0
    {
        return if has_metric_units {
            ScaleLabel::Estimated
        } else {
            ScaleLabel::RelativeOnly
        };
    }
    let residual = (w.true_size_m - w.measured_size_m).abs();
    // Residual must be consistent with stated uncertainty (within 2x stated uncertainty,
    // <= 2% relative discrepancy, and <= 5% stated relative uncertainty so vacuous bounds
    // like ±10 m on a 0.8 m doorway cannot earn `witnessed`).
    if residual <= 2.0 * w.uncertainty_m + 1.0e-12
        && (residual / w.true_size_m) <= 0.02
        && (w.uncertainty_m / w.true_size_m) <= 0.05
    {
        if w.surveyed {
            ScaleLabel::Surveyed
        } else {
            ScaleLabel::Witnessed
        }
    } else if has_metric_units {
        ScaleLabel::Estimated
    } else {
        ScaleLabel::RelativeOnly
    }
}

/// Fail-closed pilot verdict and recommendation from the three required checklist items
/// (`landmarks`, `scale_witness`, `coverage`).
#[must_use]
pub fn decide_from_required_items(
    landmarks: ItemVerdict,
    scale_witness: ItemVerdict,
    coverage: ItemVerdict,
) -> (&'static str, &'static str) {
    if landmarks == ItemVerdict::Present
        && scale_witness == ItemVerdict::Present
        && coverage == ItemVerdict::Present
    {
        ("falsifier-rejected", "importer-first")
    } else {
        ("falsifier-holds", "upstream-first")
    }
}

/// Parsed twin-package metadata skeleton (contains metadata only; never copies private assets).
#[derive(Debug, Clone)]
pub struct TwinPackageMeta {
    pub version: String,
    pub synthetic: bool,
    pub geometry_path: Option<String>,
    pub geometry_has_stable_ids: bool,
    pub geometry_units: Option<String>,
    pub geometry_triangles: Option<u64>,
    pub landmarks_path: Option<String>,
    pub landmarks_frame: Option<String>,
    pub landmarks: Vec<Landmark>,
    pub scale_witness_path: Option<String>,
    pub scale_witness: Option<ScaleWitness>,
    pub coverage_path: Option<String>,
    pub coverage_distinguishes_unknown: bool,
    pub axis_path: Option<String>,
    pub handedness: Option<String>,
    pub up_axis: Option<String>,
    pub articulation_path: Option<String>,
    pub articulation_count: usize,
    pub privacy_path: Option<String>,
    pub marked_private: bool,
}

/// Full inspection output emitted as canonical JSON (digests, ratios, paths, verdicts only).
#[derive(Debug, Clone)]
pub struct InspectionReport {
    pub package_digest: String,
    pub package_version: String,
    pub synthetic: bool,
    pub checklist_blake3: Option<String>,
    pub items: Vec<ChecklistItem>,
    pub tetra_ratio: Option<f64>,
    pub landmark_status: String,
    pub scale_label: ScaleLabel,
    pub verdict: String,
    pub recommendation: String,
}

/// Evaluate a [`TwinPackageMeta`] against the seven frozen checklist items.
pub fn inspect_meta(
    meta: &TwinPackageMeta,
    package_digest: String,
    checklist_blake3: Option<String>,
) -> Result<InspectionReport, String> {
    let has_metric_units = meta
        .geometry_units
        .as_deref()
        .is_some_and(|u| matches!(u, "m" | "meter" | "meters" | "metre" | "metres"));

    // 1. Geometry
    let geom_verdict = match (
        &meta.geometry_path,
        meta.geometry_has_stable_ids,
        meta.geometry_triangles,
    ) {
        (Some(_), true, Some(t)) if t > 0 && has_metric_units => ItemVerdict::Present,
        (Some(_), _, _) => ItemVerdict::Partial,
        (None, _, _) => ItemVerdict::Absent,
    };
    let geom_item = ChecklistItem::try_new(
        "geometry",
        false,
        geom_verdict,
        meta.geometry_path.clone(),
        format!(
            "stable_ids={}, units={}, triangles={}",
            meta.geometry_has_stable_ids,
            meta.geometry_units
                .as_deref()
                .map_or("unstated", public_token),
            meta.geometry_triangles.unwrap_or(0)
        ),
    )?;

    // 2. Landmarks (REQUIRED)
    let labelled: Vec<_> = meta
        .landmarks
        .iter()
        .filter(|point| !point.id.trim().is_empty())
        .collect();
    let mut ids = BTreeSet::new();
    let (lm_verdict, lm_status, lm_ratio) = if labelled.len() < 4 {
        (
            ItemVerdict::Absent,
            "fewer than four landmarks".to_owned(),
            None,
        )
    } else if labelled.iter().any(|point| !ids.insert(point.id.trim())) {
        (
            ItemVerdict::Ambiguous,
            "duplicate landmark identifier".to_owned(),
            None,
        )
    } else if let Some(chk) = best_tetra_from_points(&labelled) {
        if chk.passes
            && meta
                .landmarks_frame
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty())
            && meta.landmarks_path.is_some()
        {
            (
                ItemVerdict::Present,
                format!(
                    "4+ non-coplanar landmarks (V/L^3 = {:.6} >= 0.01)",
                    chk.ratio
                ),
                Some(chk.ratio),
            )
        } else {
            (
                ItemVerdict::Partial,
                format!(
                    "tetrahedron below threshold or missing frame or path (V/L^3 = {:.6})",
                    chk.ratio
                ),
                Some(chk.ratio),
            )
        }
    } else {
        (
            ItemVerdict::Partial,
            "no finite tetrahedron ratio".to_owned(),
            None,
        )
    };
    let lm_item = ChecklistItem::try_new(
        "landmarks",
        true,
        lm_verdict,
        if lm_verdict == ItemVerdict::Absent {
            None
        } else {
            meta.landmarks_path.clone()
        },
        lm_status.clone(),
    )?;

    // 3. Scale witness (REQUIRED)
    let scale_label = scale_label_from_witness(meta.scale_witness.as_ref(), has_metric_units);
    let sw_verdict = match (&meta.scale_witness, &meta.scale_witness_path) {
        (Some(_), Some(_))
            if matches!(scale_label, ScaleLabel::Witnessed | ScaleLabel::Surveyed) =>
        {
            ItemVerdict::Present
        }
        (Some(_), _) => ItemVerdict::Partial,
        (None, _) => ItemVerdict::Absent,
    };
    let sw_item = ChecklistItem::try_new(
        "scale_witness",
        true,
        sw_verdict,
        if sw_verdict == ItemVerdict::Absent {
            None
        } else {
            meta.scale_witness_path.clone()
        },
        format!("supportable scale label: {}", scale_label.as_str()),
    )?;

    // 4. Coverage / confidence (REQUIRED)
    let cov_verdict = match (&meta.coverage_path, meta.coverage_distinguishes_unknown) {
        (Some(_), true) => ItemVerdict::Present,
        (Some(_), false) => ItemVerdict::Partial,
        (None, _) => ItemVerdict::Absent,
    };
    let cov_item = ChecklistItem::try_new(
        "coverage",
        true,
        cov_verdict,
        meta.coverage_path.clone(),
        format!(
            "distinguishes_unknown={}",
            meta.coverage_distinguishes_unknown
        ),
    )?;

    // 5. Handedness and up axis (unstated -> ambiguous, NEVER present)
    let axis_verdict = match (&meta.handedness, &meta.up_axis, &meta.axis_path) {
        (Some(h), Some(u), Some(_)) if !h.trim().is_empty() && !u.trim().is_empty() => {
            ItemVerdict::Present
        }
        _ => ItemVerdict::Ambiguous,
    };
    let axis_item = ChecklistItem::try_new(
        "handedness_and_up_axis",
        false,
        axis_verdict,
        if axis_verdict == ItemVerdict::Present {
            meta.axis_path.clone()
        } else {
            None
        },
        format!(
            "handedness={}, up_axis={}",
            meta.handedness.as_deref().map_or("unstated", public_token),
            meta.up_axis.as_deref().map_or("unstated", public_token)
        ),
    )?;

    // 6. Articulation (optional)
    let art_verdict = if meta.articulation_path.is_some() && meta.articulation_count > 0 {
        ItemVerdict::Present
    } else {
        ItemVerdict::Absent
    };
    let art_item = ChecklistItem::try_new(
        "articulation",
        false,
        art_verdict,
        if art_verdict == ItemVerdict::Present {
            meta.articulation_path.clone()
        } else {
            None
        },
        format!("articulated_joints={}", meta.articulation_count),
    )?;

    // 7. Privacy metadata (optional; pack is private regardless)
    let priv_verdict = if meta.privacy_path.is_some() && meta.marked_private {
        ItemVerdict::Present
    } else {
        ItemVerdict::Absent
    };
    let priv_item = ChecklistItem::try_new(
        "privacy",
        false,
        priv_verdict,
        if priv_verdict == ItemVerdict::Present {
            meta.privacy_path.clone()
        } else {
            None
        },
        format!(
            "marked_private={} (pack is private regardless)",
            meta.marked_private
        ),
    )?;

    let (verdict, recommendation) = decide_from_required_items(lm_verdict, sw_verdict, cov_verdict);

    Ok(InspectionReport {
        package_digest,
        package_version: public_version(&meta.version).to_owned(),
        synthetic: meta.synthetic,
        checklist_blake3,
        items: vec![
            geom_item, lm_item, sw_item, cov_item, axis_item, art_item, priv_item,
        ],
        tetra_ratio: lm_ratio,
        landmark_status: lm_status,
        scale_label,
        verdict: verdict.to_owned(),
        recommendation: recommendation.to_owned(),
    })
}

// ---------------------------------------------------------------------------
// Minimal zero-dependency JSON parser for twin-package manifest skeletons
// ---------------------------------------------------------------------------

#[derive(Debug, Clone)]
enum JVal {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<JVal>),
    Obj(BTreeMap<String, JVal>),
}

impl JVal {
    fn get(&self, key: &str) -> Option<&Self> {
        if let Self::Obj(pairs) = self {
            pairs.get(key)
        } else {
            None
        }
    }
    fn as_str(&self) -> Option<&str> {
        if let Self::Str(s) = self {
            Some(s)
        } else {
            None
        }
    }
    fn as_bool(&self) -> Option<bool> {
        if let Self::Bool(b) = self {
            Some(*b)
        } else {
            None
        }
    }
    fn as_f64(&self) -> Option<f64> {
        if let Self::Num(n) = self {
            Some(*n)
        } else {
            None
        }
    }
    fn as_arr(&self) -> Option<&[Self]> {
        if let Self::Arr(a) = self {
            Some(a)
        } else {
            None
        }
    }
}

struct JsonParser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            bytes: s.as_bytes(),
            pos: 0,
        }
    }
    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }
    fn peek(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }
    fn parse_val(&mut self) -> Result<JVal, String> {
        self.parse_nested(0)
    }
    fn parse_nested(&mut self, depth: usize) -> Result<JVal, String> {
        if depth > 128 {
            return Err("manifest JSON nesting exceeds 128 levels".to_owned());
        }
        self.skip_ws();
        match self.peek() {
            Some(b'{') => self.parse_obj(depth),
            Some(b'[') => self.parse_arr(depth),
            Some(b'"') => Ok(JVal::Str(self.parse_str()?)),
            Some(b't') => self.expect_lit(b"true").map(|()| JVal::Bool(true)),
            Some(b'f') => self.expect_lit(b"false").map(|()| JVal::Bool(false)),
            Some(b'n') => self.expect_lit(b"null").map(|()| JVal::Null),
            Some(b'-' | b'0'..=b'9') => self.parse_num(),
            _ => Err(format!("unexpected JSON token at byte {}", self.pos)),
        }
    }
    fn expect_lit(&mut self, lit: &[u8]) -> Result<(), String> {
        if self.bytes[self.pos..].starts_with(lit) {
            self.pos += lit.len();
            Ok(())
        } else {
            Err(format!("expected literal at {}", self.pos))
        }
    }
    fn parse_str(&mut self) -> Result<String, String> {
        if self.peek() != Some(b'"') {
            return Err(format!("expected '\"' at {}", self.pos));
        }
        self.pos += 1;
        let mut raw: Vec<u8> = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            self.pos += 1;
            if b == b'"' {
                return String::from_utf8(raw).map_err(|e| format!("invalid utf-8 string: {e}"));
            }
            if b == b'\\' {
                if self.pos >= self.bytes.len() {
                    return Err("unterminated escape".to_owned());
                }
                let esc = self.bytes[self.pos];
                self.pos += 1;
                match esc {
                    b'"' => raw.push(b'"'),
                    b'\\' => raw.push(b'\\'),
                    b'/' => raw.push(b'/'),
                    b'b' => raw.push(0x08),
                    b'f' => raw.push(0x0c),
                    b'n' => raw.push(b'\n'),
                    b'r' => raw.push(b'\r'),
                    b't' => raw.push(b'\t'),
                    b'u' => {
                        if self.pos + 4 > self.bytes.len() {
                            return Err("truncated \\u escape".to_owned());
                        }
                        let hex = std::str::from_utf8(&self.bytes[self.pos..self.pos + 4])
                            .map_err(|e| format!("invalid \\u escape: {e}"))?;
                        self.pos += 4;
                        let code = u32::from_str_radix(hex, 16)
                            .map_err(|_| format!("invalid Unicode escape at byte {}", self.pos))?;
                        let ch = char::from_u32(code)
                            .ok_or_else(|| format!("unsupported codepoint at byte {}", self.pos))?;
                        let mut buf = [0u8; 4];
                        raw.extend_from_slice(ch.encode_utf8(&mut buf).as_bytes());
                    }
                    _ => return Err(format!("unsupported escape at byte {}", self.pos)),
                }
            } else if b < 0x20 {
                return Err(format!("unescaped control character at byte {}", self.pos));
            } else {
                raw.push(b);
            }
        }
        Err("unterminated JSON string".to_owned())
    }
    fn digits(&mut self) -> Result<(), String> {
        let start = self.pos;
        while matches!(self.peek(), Some(b'0'..=b'9')) {
            self.pos += 1;
        }
        if start == self.pos {
            return Err(format!("expected decimal digit at byte {start}"));
        }
        Ok(())
    }
    fn parse_num(&mut self) -> Result<JVal, String> {
        // Rust floats also accept e.g. 01 and 1. which are not JSON numbers.
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        if self.peek() == Some(b'0') {
            self.pos += 1;
        } else {
            self.digits()?;
        }
        if self.peek() == Some(b'.') {
            self.pos += 1;
            self.digits()?;
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            self.pos += 1;
            if matches!(self.peek(), Some(b'-' | b'+')) {
                self.pos += 1;
            }
            self.digits()?;
        }
        let s = std::str::from_utf8(&self.bytes[start..self.pos])
            .map_err(|e| format!("invalid utf8 number: {e}"))?;
        let n = s
            .parse::<f64>()
            .map_err(|_| format!("invalid number at byte {start}"))?;
        if !n.is_finite() {
            return Err(format!("non-finite JSON number at byte {start}"));
        }
        Ok(JVal::Num(n))
    }
    fn parse_arr(&mut self, depth: usize) -> Result<JVal, String> {
        self.pos += 1;
        let mut arr = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JVal::Arr(arr));
        }
        loop {
            arr.push(self.parse_nested(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JVal::Arr(arr));
                }
                _ => return Err(format!("expected ',' or ']' at byte {}", self.pos)),
            }
        }
    }
    fn parse_obj(&mut self, depth: usize) -> Result<JVal, String> {
        self.pos += 1;
        let mut pairs = BTreeMap::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JVal::Obj(pairs));
        }
        loop {
            self.skip_ws();
            let k = self.parse_str()?;
            self.skip_ws();
            if self.peek() != Some(b':') {
                return Err(format!("expected ':' at {}", self.pos));
            }
            self.pos += 1;
            let v = self.parse_nested(depth + 1)?;
            if pairs.insert(k, v).is_some() {
                return Err(format!("duplicate JSON key at byte {}", self.pos));
            }
            self.skip_ws();
            match self.peek() {
                Some(b',') => self.pos += 1,
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JVal::Obj(pairs));
                }
                _ => return Err(format!("expected ',' or '}}' at byte {}", self.pos)),
            }
        }
    }
}

/// Resolve a package path (either a JSON manifest file or a directory containing
/// `DIGITAL_TWIN_INDEX.json` / `twin_package.json`) and parse it into [`TwinPackageMeta`].
pub fn inspect_package_path(
    package_path: &Path,
    checklist_path: Option<&Path>,
) -> Result<InspectionReport, String> {
    let manifest: PathBuf = if package_path.is_dir() {
        let c1 = package_path.join("DIGITAL_TWIN_INDEX.json");
        let c2 = package_path.join("twin_package.json");
        if c1.is_file() {
            c1
        } else if c2.is_file() {
            c2
        } else {
            return Err(
                "package directory lacks DIGITAL_TWIN_INDEX.json or twin_package.json".to_owned(),
            );
        }
    } else {
        package_path.to_path_buf()
    };

    let bytes = fs::read(&manifest)
        .map_err(|e| format!("failed to read package manifest ({:?})", e.kind()))?;
    let checklist_b3 = if let Some(cp) = checklist_path {
        let cb = fs::read(cp).map_err(|e| format!("failed to read checklist ({:?})", e.kind()))?;
        Some(format!("blake3:{}", blake3_hex(&cb)))
    } else {
        None
    };

    inspect_manifest(&bytes, checklist_b3)
}

fn inspect_manifest(
    bytes: &[u8],
    checklist_b3: Option<String>,
) -> Result<InspectionReport, String> {
    let text = std::str::from_utf8(bytes).map_err(|e| format!("manifest not utf-8: {e}"))?;
    let mut parser = JsonParser::new(text);
    let root = parser.parse_val()?;
    parser.skip_ws();
    if parser.peek().is_some() {
        return Err(format!(
            "unexpected trailing content at byte {}",
            parser.pos
        ));
    }
    let meta = parse_twin_package_meta(&root)?;
    let pkg_digest = format!("blake3:{}", blake3_hex(bytes));
    inspect_meta(&meta, pkg_digest, checklist_b3)
}

fn non_empty_str(v: Option<&JVal>) -> Option<String> {
    v.and_then(JVal::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

fn parse_twin_package_meta(root: &JVal) -> Result<TwinPackageMeta, String> {
    if !matches!(root, JVal::Obj(_)) {
        return Err("twin package manifest root must be a JSON object".to_owned());
    }
    let version = non_empty_str(root.get("version")).unwrap_or_else(|| "unknown".to_owned());
    let synthetic = root
        .get("synthetic")
        .and_then(JVal::as_bool)
        .unwrap_or(false);

    let geom = root.get("geometry");
    let geometry_path = non_empty_str(geom.and_then(|g| g.get("path")));
    let geometry_has_stable_ids = geom
        .and_then(|g| g.get("stable_feature_ids"))
        .and_then(JVal::as_bool)
        .unwrap_or(false);
    let geometry_units = non_empty_str(geom.and_then(|g| g.get("units")));
    let geometry_triangles = geom
        .and_then(|g| g.get("triangle_count"))
        .and_then(JVal::as_f64)
        .map(|n| n.max(0.0) as u64);

    let lm = root.get("landmarks");
    let landmarks_path = non_empty_str(lm.and_then(|l| l.get("path")));
    let landmarks_frame = non_empty_str(lm.and_then(|l| l.get("frame")));
    let mut landmarks = Vec::new();
    if let Some(arr) = lm.and_then(|l| l.get("points")).and_then(JVal::as_arr) {
        for item in arr {
            if let Some(id) = non_empty_str(item.get("id"))
                && let Some(coords) = item.get("xyz_m").and_then(JVal::as_arr)
                && coords.len() == 3
                && let (Some(x), Some(y), Some(z)) =
                    (coords[0].as_f64(), coords[1].as_f64(), coords[2].as_f64())
                && x.is_finite()
                && y.is_finite()
                && z.is_finite()
            {
                landmarks.push(Landmark {
                    id,
                    xyz_m: [x, y, z],
                });
            }
        }
    }

    let sw = root.get("scale_witness");
    let scale_witness_path = non_empty_str(sw.and_then(|s| s.get("path")));
    let scale_witness = sw.and_then(|s| {
        let true_size_m = s.get("true_size_m").and_then(JVal::as_f64)?;
        let measured_size_m = s.get("measured_size_m").and_then(JVal::as_f64)?;
        let uncertainty_m = s.get("uncertainty_m").and_then(JVal::as_f64)?;
        let object = non_empty_str(s.get("object")).unwrap_or_default();
        let surveyed = s.get("surveyed").and_then(JVal::as_bool).unwrap_or(false);
        Some(ScaleWitness {
            object,
            true_size_m,
            measured_size_m,
            uncertainty_m,
            surveyed,
        })
    });

    let cov = root.get("coverage");
    let coverage_path = non_empty_str(cov.and_then(|c| c.get("path")));
    let coverage_distinguishes_unknown = cov
        .and_then(|c| c.get("distinguishes_unknown"))
        .and_then(JVal::as_bool)
        .unwrap_or(false);

    let axis = root.get("coordinate_contract");
    let axis_path = non_empty_str(axis.and_then(|a| a.get("path")));
    let handedness = non_empty_str(axis.and_then(|a| a.get("handedness")));
    let up_axis = non_empty_str(axis.and_then(|a| a.get("up_axis")));

    let art = root.get("articulation");
    let articulation_path = non_empty_str(art.and_then(|a| a.get("path")));
    let articulation_count = art
        .and_then(|a| a.get("joint_count"))
        .and_then(JVal::as_f64)
        .map_or(0, |n| n.max(0.0) as usize);

    let priv_obj = root.get("privacy");
    let privacy_path = non_empty_str(priv_obj.and_then(|p| p.get("path")));
    let marked_private = priv_obj
        .and_then(|p| p.get("private"))
        .and_then(JVal::as_bool)
        .unwrap_or(false);

    Ok(TwinPackageMeta {
        version,
        synthetic,
        geometry_path,
        geometry_has_stable_ids,
        geometry_units,
        geometry_triangles,
        landmarks_path,
        landmarks_frame,
        landmarks,
        scale_witness_path,
        scale_witness,
        coverage_path,
        coverage_distinguishes_unknown,
        axis_path,
        handedness,
        up_axis,
        articulation_path,
        articulation_count,
        privacy_path,
        marked_private,
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Render [`InspectionReport`] as canonical sorted-key JSON (never contains private asset content).
#[must_use]
pub fn report_to_canonical_json(r: &InspectionReport) -> String {
    let mut items_json = String::from("[");
    for (i, it) in r.items.iter().enumerate() {
        if i > 0 {
            items_json.push(',');
        }
        let path_val = match &it.path {
            Some(p) => json_escape(p),
            None => "null".to_owned(),
        };
        let _ = write!(
            items_json,
            "{{\"name\":{},\"note\":{},\"path\":{},\"required\":{},\"verdict\":{}}}",
            json_escape(&it.name),
            json_escape(&it.note),
            path_val,
            it.required,
            json_escape(it.verdict.as_str()),
        );
    }
    items_json.push(']');

    let checklist_val = match &r.checklist_blake3 {
        Some(h) => json_escape(h),
        None => "null".to_owned(),
    };
    let tetra_val = match r.tetra_ratio {
        Some(v) => format!("{v:.6}"),
        None => "null".to_owned(),
    };

    format!(
        "{{\"checklist_blake3\":{checklist_val},\"items\":{items_json},\"landmark_status\":{},\"package_digest\":{},\"package_version\":{},\"recommendation\":{},\"scale_label\":{},\"synthetic\":{},\"tetra_ratio\":{tetra_val},\"verdict\":{}}}\n",
        json_escape(&r.landmark_status),
        json_escape(&r.package_digest),
        json_escape(&r.package_version),
        json_escape(&r.recommendation),
        json_escape(r.scale_label.as_str()),
        r.synthetic,
        json_escape(&r.verdict),
    )
}

// ---------------------------------------------------------------------------
// Pure-Rust BLAKE3
// ---------------------------------------------------------------------------

const B3_IV: [u32; 8] = [
    0x6A09E667, 0xBB67AE85, 0x3C6EF372, 0xA54FF53A, 0x510E527F, 0x9B05688C, 0x1F83D9AB, 0x5BE0CD19,
];
const B3_MSG_PERM: [usize; 16] = [2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8];
const B3_CHUNK_START: u32 = 1 << 0;
const B3_CHUNK_END: u32 = 1 << 1;
const B3_PARENT: u32 = 1 << 2;
const B3_ROOT: u32 = 1 << 3;
const B3_BLOCK_LEN: usize = 64;
const B3_CHUNK_LEN: usize = 1024;

fn b3_g(s: &mut [u32; 16], a: usize, b: usize, c: usize, d: usize, mx: u32, my: u32) {
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(mx);
    s[d] = (s[d] ^ s[a]).rotate_right(16);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(12);
    s[a] = s[a].wrapping_add(s[b]).wrapping_add(my);
    s[d] = (s[d] ^ s[a]).rotate_right(8);
    s[c] = s[c].wrapping_add(s[d]);
    s[b] = (s[b] ^ s[c]).rotate_right(7);
}

fn b3_round(s: &mut [u32; 16], m: &[u32; 16]) {
    b3_g(s, 0, 4, 8, 12, m[0], m[1]);
    b3_g(s, 1, 5, 9, 13, m[2], m[3]);
    b3_g(s, 2, 6, 10, 14, m[4], m[5]);
    b3_g(s, 3, 7, 11, 15, m[6], m[7]);
    b3_g(s, 0, 5, 10, 15, m[8], m[9]);
    b3_g(s, 1, 6, 11, 12, m[10], m[11]);
    b3_g(s, 2, 7, 8, 13, m[12], m[13]);
    b3_g(s, 3, 4, 9, 14, m[14], m[15]);
}

fn b3_compress(
    cv: &[u32; 8],
    bw: &[u32; 16],
    counter: u64,
    block_len: u32,
    flags: u32,
) -> [u32; 16] {
    let mut s = [
        cv[0],
        cv[1],
        cv[2],
        cv[3],
        cv[4],
        cv[5],
        cv[6],
        cv[7],
        B3_IV[0],
        B3_IV[1],
        B3_IV[2],
        B3_IV[3],
        counter as u32,
        (counter >> 32) as u32,
        block_len,
        flags,
    ];
    let mut m = *bw;
    for r in 0..7 {
        b3_round(&mut s, &m);
        if r < 6 {
            let mut next = [0u32; 16];
            for i in 0..16 {
                next[i] = m[B3_MSG_PERM[i]];
            }
            m = next;
        }
    }
    for i in 0..8 {
        s[i] ^= s[i + 8];
        s[i + 8] ^= cv[i];
    }
    s
}

fn b3_words(block: &[u8]) -> [u32; 16] {
    let mut padded = [0u8; B3_BLOCK_LEN];
    padded[..block.len()].copy_from_slice(block);
    let mut words = [0u32; 16];
    for (i, w) in words.iter_mut().enumerate() {
        let b = 4 * i;
        *w = u32::from_le_bytes([padded[b], padded[b + 1], padded[b + 2], padded[b + 3]]);
    }
    words
}

fn b3_first8(o: [u32; 16]) -> [u32; 8] {
    [o[0], o[1], o[2], o[3], o[4], o[5], o[6], o[7]]
}

#[derive(Clone, Copy)]
struct B3Out {
    cv: [u32; 8],
    bw: [u32; 16],
    counter: u64,
    len: u32,
    flags: u32,
}

impl B3Out {
    fn cv(self) -> [u32; 8] {
        b3_first8(b3_compress(
            &self.cv,
            &self.bw,
            self.counter,
            self.len,
            self.flags,
        ))
    }
    fn root(self) -> [u8; 32] {
        let w = b3_compress(&self.cv, &self.bw, 0, self.len, self.flags | B3_ROOT);
        let mut out = [0u8; 32];
        for i in 0..8 {
            out[4 * i..4 * i + 4].copy_from_slice(&w[i].to_le_bytes());
        }
        out
    }
}

fn b3_chunk(chunk: &[u8], counter: u64) -> B3Out {
    let mut cv = B3_IV;
    if chunk.is_empty() {
        return B3Out {
            cv,
            bw: [0u32; 16],
            counter,
            len: 0,
            flags: B3_CHUNK_START | B3_CHUNK_END,
        };
    }
    let nb = chunk.len().div_ceil(B3_BLOCK_LEN);
    let last = nb - 1;
    for b in 0..last {
        let w = b3_words(&chunk[b * B3_BLOCK_LEN..(b + 1) * B3_BLOCK_LEN]);
        let fl = if b == 0 { B3_CHUNK_START } else { 0 };
        cv = b3_first8(b3_compress(&cv, &w, counter, B3_BLOCK_LEN as u32, fl));
    }
    let ls = &chunk[last * B3_BLOCK_LEN..];
    let mut fl = B3_CHUNK_END;
    if last == 0 {
        fl |= B3_CHUNK_START;
    }
    B3Out {
        cv,
        bw: b3_words(ls),
        counter,
        len: ls.len() as u32,
        flags: fl,
    }
}

fn b3_parent(l: [u32; 8], r: [u32; 8]) -> B3Out {
    let mut bw = [0u32; 16];
    bw[..8].copy_from_slice(&l);
    bw[8..].copy_from_slice(&r);
    B3Out {
        cv: B3_IV,
        bw,
        counter: 0,
        len: B3_BLOCK_LEN as u32,
        flags: B3_PARENT,
    }
}

#[must_use]
pub fn blake3_hex(input: &[u8]) -> String {
    let bytes = if input.len() <= B3_CHUNK_LEN {
        b3_chunk(input, 0).root()
    } else {
        let mut stack: Vec<[u32; 8]> = Vec::new();
        let nc = input.len().div_ceil(B3_CHUNK_LEN);
        let last = nc - 1;
        for c in 0..last {
            let mut cv = b3_chunk(&input[c * B3_CHUNK_LEN..(c + 1) * B3_CHUNK_LEN], c as u64).cv();
            let mut total = (c as u64) + 1;
            while (total & 1) == 0 {
                if let Some(left) = stack.pop() {
                    cv = b3_parent(left, cv).cv();
                }
                total >>= 1;
            }
            stack.push(cv);
        }
        let mut cur = b3_chunk(&input[last * B3_CHUNK_LEN..], last as u64);
        while let Some(left) = stack.pop() {
            cur = b3_parent(left, cur.cv());
        }
        cur.root()
    };
    let mut hex = String::with_capacity(64);
    for b in bytes {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

#[cfg(test)]
#[path = "../tests.rs"]
mod tests;
