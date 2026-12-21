#![deny(unsafe_code)]

//! Committed seeding artifacts (`registry/seed_map.toml`, `registry/seed_findings.toml`)
//! and canonical D0 TOML serializer for `registry/counterexamples.toml` (`N38b-05`).
//!
//! Strictly uses `frob_core::registry::toml` (N34p2-01). Determinism class D0;
//! prints nothing (rule L-7); zero `unsafe`.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::Path;

use frob_core::registry::toml::{self, Fields, Table, Value};
use frob_core::testkit::registry::{Counterexample, PlanCase};

use crate::controls::kind_str;

/// Workspace-relative path of the committed seed map (`(entry, plant_id) -> NC-nnnn`).
pub const SEED_MAP_PATH: &str = "crates/frob-conformance/registry/seed_map.toml";

/// Expected top-level schema identifier for `registry/seed_map.toml`.
pub const SEED_MAP_SCHEMA: &str = "frob.gauntlet.seed-map/1";

/// Workspace-relative path of the seeding findings register.
pub const SEED_FINDINGS_PATH: &str = "crates/frob-conformance/registry/seed_findings.toml";

/// Expected top-level schema identifier for `registry/seed_findings.toml`.
pub const SEED_FINDINGS_SCHEMA: &str = "frob.gauntlet.seed-findings/1";

/// Expected top-level schema identifier for `registry/counterexamples.toml`.
pub const COUNTEREXAMPLES_SCHEMA: &str = "frob.gauntlet.counterexamples/1";

/// Error returned when reading or parsing `seed_map.toml` or `seed_findings.toml`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedFileError {
    pub file: String,
    pub row: Option<String>,
    pub message: String,
}

impl SeedFileError {
    fn new(file: &str, row: Option<&str>, message: impl Into<String>) -> Self {
        Self {
            file: file.to_owned(),
            row: row.map(str::to_owned),
            message: message.into(),
        }
    }
}

impl fmt::Display for SeedFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.row {
            Some(r) => write!(f, "{}: row `{r}`: {}", self.file, self.message),
            None => write!(f, "{}: {}", self.file, self.message),
        }
    }
}

impl std::error::Error for SeedFileError {}

// ============================================================================
// 1. SeedMap (`registry/seed_map.toml`)
// ============================================================================

/// One entry in `registry/seed_map.toml`, keyed by `(seed, plant)` -> `nc`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SeedMapEntry {
    pub seed: String,
    pub plant: String,
    pub nc: String,
}

/// Deterministic map of `(seed_entry, plant_id) -> NC-nnnn`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedMap {
    entries: BTreeMap<(String, String), String>,
}

impl SeedMap {
    /// Load `registry/seed_map.toml` under `root`. Returns `(empty, false)` if absent.
    pub fn load(root: &Path) -> Result<(Self, bool), SeedFileError> {
        let path = root.join(SEED_MAP_PATH);
        if !path.is_file() {
            return Ok((Self::default(), false));
        }
        let bytes = fs::read(&path)
            .map_err(|e| SeedFileError::new(SEED_MAP_PATH, None, format!("read failed: {e}")))?;
        Ok((Self::parse_bytes(&bytes, SEED_MAP_PATH)?, true))
    }

    pub fn parse_str(input: &str, file: &str) -> Result<Self, SeedFileError> {
        Self::parse_bytes(input.as_bytes(), file)
    }

    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, SeedFileError> {
        let root = toml::parse(bytes).map_err(|e| SeedFileError::new(file, None, e.to_string()))?;
        let mut top = Fields::new(root, "seed_map");
        let schema = top
            .require_str("schema")
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?;
        if schema != SEED_MAP_SCHEMA {
            return Err(top.fail(SeedFileError::new(
                file,
                None,
                format!("expected schema `{SEED_MAP_SCHEMA}`, found `{schema}`"),
            )));
        }
        let items = top
            .opt_array("entry")
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?
            .unwrap_or_default();
        top.finish()
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?;

        let mut entries = BTreeMap::new();
        for (idx, sp) in items.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(SeedFileError::new(
                        file,
                        Some(&format!("entry[{idx}]")),
                        format!("expected table, found {}", other.type_name()),
                    ));
                }
            };
            let row = parse_seed_map_entry(tbl, idx, file)?;
            let key = (row.seed.clone(), row.plant.clone());
            if let Some(prev_nc) = entries.insert(key, row.nc.clone())
                && prev_nc != row.nc
            {
                return Err(SeedFileError::new(
                    file,
                    Some(&format!("{}:{}", row.seed, row.plant)),
                    format!(
                        "conflicting NC mapping for ({}, {}): `{prev_nc}` vs `{}`",
                        row.seed, row.plant, row.nc
                    ),
                ));
            }
        }
        Ok(Self { entries })
    }

    #[must_use]
    pub fn get(&self, seed: &str, plant: &str) -> Option<&str> {
        self.entries
            .get(&(seed.to_owned(), plant.to_owned()))
            .map(String::as_str)
    }

    /// Look up any existing NC already assigned to `plant` (across CX and KA seeds) when
    /// `plant` is a non-empty concrete plant identifier.
    #[must_use]
    pub fn find_nc_by_plant(&self, plant: &str) -> Option<&str> {
        if plant.is_empty() {
            return None;
        }
        self.entries
            .iter()
            .find_map(|((_, p), nc)| (p == plant).then_some(nc.as_str()))
    }

    /// True if `(seed, _)` is already mapped to `nc` under any plant key.
    #[must_use]
    pub fn has_mapping_for_nc(&self, seed: &str, nc: &str) -> bool {
        self.entries
            .iter()
            .any(|((s, _), mapped_nc)| s == seed && mapped_nc == nc)
    }

    /// Insert `(seed, plant) -> nc`.
    pub fn insert(
        &mut self,
        seed: impl Into<String>,
        plant: impl Into<String>,
        nc: impl Into<String>,
    ) {
        self.entries.insert((seed.into(), plant.into()), nc.into());
    }

    /// Upgrade a placeholder empty-plant mapping `(seed, "") -> nc` to `(seed, new_plant) -> nc`
    /// while preserving the exact NC identifier.
    pub fn upgrade_empty_plant(&mut self, seed: &str, new_plant: &str) -> Option<String> {
        let nc = self.entries.remove(&(seed.to_owned(), String::new()))?;
        self.entries
            .insert((seed.to_owned(), new_plant.to_owned()), nc.clone());
        Some(nc)
    }

    pub fn all(&self) -> Vec<SeedMapEntry> {
        self.entries
            .iter()
            .map(|((seed, plant), nc)| SeedMapEntry {
                seed: seed.clone(),
                plant: plant.clone(),
                nc: nc.clone(),
            })
            .collect()
    }

    #[must_use]
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Canonical D0 TOML representation of `registry/seed_map.toml`.
    #[must_use]
    pub fn to_canonical_toml(&self) -> String {
        let mut out = String::new();
        out.push_str("# FrankenRobotics negative-control seed map (schema frob.gauntlet.seed-map/1, N38b-05).\n");
        out.push_str("# Maps (entry, plant) pairs to stable, append-only NC-nnnn identifiers.\n\n");
        out.push_str(&format!("schema = \"{SEED_MAP_SCHEMA}\"\n"));
        for ((seed, plant), nc) in &self.entries {
            out.push_str("\n[[entry]]\n");
            push_str_kv(&mut out, "seed", seed);
            push_str_kv(&mut out, "plant", plant);
            push_str_kv(&mut out, "nc", nc);
        }
        out
    }
}

fn parse_seed_map_entry(tbl: Table, idx: usize, file: &str) -> Result<SeedMapEntry, SeedFileError> {
    let label = tbl
        .get("seed")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("entry[{idx}]"), str::to_owned);
    let mut f = Fields::new(tbl, format!("entry[{label}]"));
    let err = |e: toml::TomlError| SeedFileError::new(file, Some(&label), e.to_string());

    let seed = f.require_str("seed").map_err(err)?;
    let plant = f.require_str("plant").map_err(err)?;
    let nc = f.require_str("nc").map_err(err)?;
    f.finish().map_err(err)?;
    if seed.trim().is_empty() || nc.trim().is_empty() {
        return Err(SeedFileError::new(
            file,
            Some(&label),
            "`seed` and `nc` must be non-empty",
        ));
    }
    Ok(SeedMapEntry { seed, plant, nc })
}

// ============================================================================
// 2. SeedFindings (`registry/seed_findings.toml`)
// ============================================================================

/// Kind of finding recorded in `registry/seed_findings.toml` (`N38b-05` step 5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum SeedFindingKind {
    /// Entry whose rule resolves to no gate in `registries/gates.toml`.
    /// Required disposition: `gate-added` (which) or `withdrawn` (reason).
    RuleWithoutGate,
    /// Plant's kind or target changed after its control exists outside the placeholder exception.
    /// Required disposition: `restored` or `new-plant` (its `id`).
    PlantChanged,
}

impl SeedFindingKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RuleWithoutGate => "rule-without-gate",
            Self::PlantChanged => "plant-changed",
        }
    }

    #[must_use]
    pub const fn allowed_dispositions(self) -> &'static [&'static str] {
        match self {
            Self::RuleWithoutGate => &["gate-added", "withdrawn"],
            Self::PlantChanged => &["restored", "new-plant"],
        }
    }

    fn parse(s: &str, file: &str, row: &str) -> Result<Self, SeedFileError> {
        match s {
            "rule-without-gate" => Ok(Self::RuleWithoutGate),
            "plant-changed" => Ok(Self::PlantChanged),
            other => Err(SeedFileError::new(
                file,
                Some(row),
                format!("unknown seed finding reason `{other}`"),
            )),
        }
    }
}

/// One record in `registry/seed_findings.toml`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SeedFindingRecord {
    pub reason: SeedFindingKind,
    pub entry: String,
    pub plant: String,
    pub rule: String,
    pub old_value: String,
    pub new_value: String,
    pub dispositions: Vec<String>,
    pub disposition: String,
    pub disposition_detail: String,
}

impl SeedFindingRecord {
    #[must_use]
    pub fn rule_without_gate(
        entry: impl Into<String>,
        plant: impl Into<String>,
        rule: impl Into<String>,
    ) -> Self {
        Self {
            reason: SeedFindingKind::RuleWithoutGate,
            entry: entry.into(),
            plant: plant.into(),
            rule: rule.into(),
            old_value: String::new(),
            new_value: String::new(),
            dispositions: SeedFindingKind::RuleWithoutGate
                .allowed_dispositions()
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            disposition: String::new(),
            disposition_detail: String::new(),
        }
    }

    #[must_use]
    pub fn plant_changed(
        entry: impl Into<String>,
        plant: impl Into<String>,
        old_value: impl Into<String>,
        new_value: impl Into<String>,
    ) -> Self {
        Self {
            reason: SeedFindingKind::PlantChanged,
            entry: entry.into(),
            plant: plant.into(),
            rule: String::new(),
            old_value: old_value.into(),
            new_value: new_value.into(),
            dispositions: SeedFindingKind::PlantChanged
                .allowed_dispositions()
                .iter()
                .map(|s| (*s).to_owned())
                .collect(),
            disposition: String::new(),
            disposition_detail: String::new(),
        }
    }

    /// Stable key used to preserve previously recorded dispositions across re-seeding.
    #[must_use]
    pub fn key(&self) -> (SeedFindingKind, &str, &str, &str) {
        (
            self.reason,
            self.entry.as_str(),
            self.plant.as_str(),
            self.rule.as_str(),
        )
    }
}

/// Loaded `registry/seed_findings.toml` collection.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SeedFindings {
    pub findings: Vec<SeedFindingRecord>,
}

impl SeedFindings {
    pub fn load(root: &Path) -> Result<(Self, bool), SeedFileError> {
        let path = root.join(SEED_FINDINGS_PATH);
        if !path.is_file() {
            return Ok((Self::default(), false));
        }
        let bytes = fs::read(&path).map_err(|e| {
            SeedFileError::new(SEED_FINDINGS_PATH, None, format!("read failed: {e}"))
        })?;
        Ok((Self::parse_bytes(&bytes, SEED_FINDINGS_PATH)?, true))
    }

    pub fn parse_str(input: &str, file: &str) -> Result<Self, SeedFileError> {
        Self::parse_bytes(input.as_bytes(), file)
    }

    pub fn parse_bytes(bytes: &[u8], file: &str) -> Result<Self, SeedFileError> {
        let root = toml::parse(bytes).map_err(|e| SeedFileError::new(file, None, e.to_string()))?;
        let mut top = Fields::new(root, "seed_findings");
        let schema = top
            .require_str("schema")
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?;
        if schema != SEED_FINDINGS_SCHEMA {
            return Err(top.fail(SeedFileError::new(
                file,
                None,
                format!("expected schema `{SEED_FINDINGS_SCHEMA}`, found `{schema}`"),
            )));
        }
        let items = top
            .opt_array("finding")
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?
            .unwrap_or_default();
        top.finish()
            .map_err(|e| SeedFileError::new(file, None, e.to_string()))?;

        let mut findings = Vec::with_capacity(items.len());
        for (idx, sp) in items.into_iter().enumerate() {
            let tbl = match sp.value {
                Value::Table(t) => t,
                other => {
                    return Err(SeedFileError::new(
                        file,
                        Some(&format!("finding[{idx}]")),
                        format!("expected table, found {}", other.type_name()),
                    ));
                }
            };
            findings.push(parse_finding(tbl, idx, file)?);
        }
        findings.sort();
        findings.dedup();
        Ok(Self { findings })
    }

    /// True if `(entry, plant)` (or `(entry, "")`) has an open `rule-without-gate` finding.
    #[must_use]
    pub fn has_rule_without_gate(&self, entry: &str, plant: &str) -> bool {
        self.findings.iter().any(|f| {
            f.reason == SeedFindingKind::RuleWithoutGate
                && f.entry == entry
                && (f.plant == plant || f.plant.is_empty() || plant.is_empty())
        })
    }

    /// True if any `plant-changed` finding exists for `(entry, plant)`.
    #[must_use]
    pub fn has_plant_changed(&self, entry: &str, plant: &str) -> bool {
        self.findings.iter().any(|f| {
            f.reason == SeedFindingKind::PlantChanged && f.entry == entry && f.plant == plant
        })
    }

    /// Canonical D0 TOML representation of `registry/seed_findings.toml`.
    #[must_use]
    pub fn to_canonical_toml(&self) -> String {
        let mut sorted = self.findings.clone();
        sorted.sort();
        sorted.dedup();
        let mut out = String::new();
        out.push_str(
            "# FrankenRobotics seeding findings (schema frob.gauntlet.seed-findings/1, N38b-05).\n",
        );
        out.push_str("# Reported at the next milestone exit; each finding carries its required dispositions.\n\n");
        out.push_str(&format!("schema = \"{SEED_FINDINGS_SCHEMA}\"\n"));
        for f in &sorted {
            out.push_str("\n[[finding]]\n");
            push_str_kv(&mut out, "entry", &f.entry);
            push_str_kv(&mut out, "reason", f.reason.as_str());
            push_str_kv(&mut out, "rule", &f.rule);
            push_str_kv(&mut out, "plant", &f.plant);
            push_str_kv(&mut out, "old_value", &f.old_value);
            push_str_kv(&mut out, "new_value", &f.new_value);
            out.push_str("dispositions = [");
            for (i, d) in f.dispositions.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                push_escaped_str(&mut out, d);
            }
            out.push_str("]\n");
            push_str_kv(&mut out, "disposition", &f.disposition);
            push_str_kv(&mut out, "disposition_detail", &f.disposition_detail);
        }
        out
    }
}

fn parse_finding(tbl: Table, idx: usize, file: &str) -> Result<SeedFindingRecord, SeedFileError> {
    let label = tbl
        .get("entry")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map_or_else(|| format!("finding[{idx}]"), str::to_owned);
    let mut f = Fields::new(tbl, format!("finding[{label}]"));
    let err = |e: toml::TomlError| SeedFileError::new(file, Some(&label), e.to_string());

    let entry = f.require_str("entry").map_err(err)?;
    let reason_s = f.require_str("reason").map_err(err)?;
    let reason = SeedFindingKind::parse(&reason_s, file, &label).map_err(|e| f.fail(e))?;
    let rule = f.opt_str("rule").map_err(err)?.unwrap_or_default();
    let plant = f.opt_str("plant").map_err(err)?.unwrap_or_default();
    let old_value = f.opt_str("old_value").map_err(err)?.unwrap_or_default();
    let new_value = f.opt_str("new_value").map_err(err)?.unwrap_or_default();
    let dispositions = match f.opt_array("dispositions").map_err(err)? {
        Some(arr) => {
            let mut ds = Vec::with_capacity(arr.len());
            for sp in arr {
                match sp.value {
                    Value::Str(s) => ds.push(s),
                    other => {
                        return Err(f.fail(SeedFileError::new(
                            file,
                            Some(&label),
                            format!(
                                "`dispositions` element expected string, found {}",
                                other.type_name()
                            ),
                        )));
                    }
                }
            }
            ds
        }
        None => reason
            .allowed_dispositions()
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    let disposition = f.opt_str("disposition").map_err(err)?.unwrap_or_default();
    let disposition_detail = f
        .opt_str("disposition_detail")
        .map_err(err)?
        .unwrap_or_default();
    f.finish().map_err(err)?;
    Ok(SeedFindingRecord {
        reason,
        entry,
        plant,
        rule,
        old_value,
        new_value,
        dispositions,
        disposition,
        disposition_detail,
    })
}

// ============================================================================
// 3. Canonical D0 serializer for `counterexamples.toml`
// ============================================================================

/// Serialize a `Counterexample` list in canonical D0 TOML inside the strict
/// `frob_core::registry::toml` subset. Round-trips through `Counterexamples::parse_str`.
#[must_use]
pub fn serialize_counterexamples_file(rows: &[Counterexample]) -> String {
    let mut out = String::new();
    out.push_str(
        "# FrankenRobotics counterexample catalogue (schema frob.gauntlet.counterexamples/1).\n",
    );
    out.push_str("# Entries arrive with N38b-05 and chapter N<ch>-CX beads.\n\n");
    out.push_str(&format!("schema = \"{COUNTEREXAMPLES_SCHEMA}\"\n"));
    for cx in rows {
        out.push('\n');
        out.push_str(&serialize_counterexample(cx));
    }
    out
}

/// Serialize one `[[cx]]` row in canonical D0 TOML.
#[must_use]
pub fn serialize_counterexample(cx: &Counterexample) -> String {
    let mut out = String::new();
    out.push_str("[[cx]]\n");
    push_str_kv(&mut out, "id", &cx.id);
    push_str_kv(&mut out, "shortcut", &cx.shortcut);
    push_str_kv(&mut out, "case", &cx.case);
    out.push_str(&format!("numeric = {}\n", cx.numeric));
    let pc = match cx.plan_case {
        PlanCase::Words => "words",
        PlanCase::Numbers => "numbers",
    };
    push_str_kv(&mut out, "plan_case", pc);
    if !cx.case_supplied_by.is_empty() {
        push_str_kv(&mut out, "case_supplied_by", &cx.case_supplied_by);
    }
    push_str_kv(&mut out, "rule", &cx.rule);
    out.push_str("rule_ids = [");
    for (i, rid) in cx.rule_ids.iter().enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        push_escaped_str(&mut out, rid);
    }
    out.push_str("]\n");
    push_str_kv(&mut out, "defined_in", &cx.defined_in);
    if !cx.same_as.is_empty() {
        push_str_kv(&mut out, "same_as", &cx.same_as);
    }
    push_str_kv(&mut out, "label", &cx.label);
    if let Some(rr) = cx.rerun {
        out.push_str(&format!("rerun = {rr}\n"));
    }
    if !cx.rerun_receipt.is_empty() {
        push_str_kv(&mut out, "rerun_receipt", &cx.rerun_receipt);
    }
    push_str_kv(&mut out, "control_kind", kind_str(cx.control_kind));
    if cx.plant.is_empty() {
        out.push_str("plant = []\n");
    } else if cx.plant.len() == 1
        && cx.plant[0].kind.is_none()
        && cx.plant[0].target.is_none()
        && cx.plant[0].defect.is_none()
        && cx.plant[0].expect.is_none()
        && cx.plant[0].gates.is_none()
        && cx.plant[0].feature.is_none()
        && cx.plant[0].fixture.is_none()
        && cx.plant[0].removed_check.is_none()
    {
        push_str_kv(&mut out, "plant", &cx.plant[0].id);
    } else {
        out.push_str("plant = [\n");
        for p in &cx.plant {
            out.push_str("  { id = ");
            push_escaped_str(&mut out, &p.id);
            if let Some(k) = p.kind {
                out.push_str(", kind = ");
                push_escaped_str(&mut out, kind_str(k));
            }
            if let Some(ref t) = p.target {
                out.push_str(", target = ");
                push_escaped_str(&mut out, t);
            }
            if let Some(ref d) = p.defect {
                out.push_str(", defect = ");
                push_escaped_str(&mut out, d);
            }
            if let Some(ref e) = p.expect {
                out.push_str(", expect = ");
                push_escaped_str(&mut out, e);
            }
            if let Some(ref gs) = p.gates {
                out.push_str(", gates = [");
                for (i, g) in gs.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    push_escaped_str(&mut out, g);
                }
                out.push(']');
            }
            if let Some(ref feat) = p.feature {
                out.push_str(", feature = ");
                push_escaped_str(&mut out, feat);
            }
            if let Some(ref fx) = p.fixture {
                out.push_str(", fixture = ");
                push_escaped_str(&mut out, fx);
            }
            if let Some(ref rc) = p.removed_check {
                out.push_str(", removed_check = ");
                push_escaped_str(&mut out, rc);
            }
            out.push_str(" },\n");
        }
        out.push_str("]\n");
    }
    if let Some(ref due) = cx.due {
        push_str_kv(&mut out, "due", due);
    }
    if let Some(ref slug) = cx.slug {
        push_str_kv(&mut out, "slug", slug);
    }
    if !cx.amendment.is_empty() {
        push_str_kv(&mut out, "amendment", &cx.amendment);
    }
    out
}

// ============================================================================
// 4. Row-by-row rewrite of a hand-edited registry file
// ============================================================================

/// The text of `old` with its rows replaced by `after`, where `before` holds the rows `old` parses
/// to, in file order. Rows are `(key, canonical text)`. A row whose canonical text did not change
/// keeps its own text to the byte, and a changed row keeps its comments, so seeding never loses the
/// dated reasons people write beside the values. `None` when `old` does not hold one `header` line
/// per row of `before`.
#[must_use]
pub fn merge_rows(
    old: &str,
    header: &str,
    before: &[(String, String)],
    after: &[(String, String)],
) -> Option<String> {
    let mut preamble: Vec<&str> = Vec::new();
    let mut blocks: Vec<Vec<&str>> = Vec::new();
    for line in old.lines() {
        let current = blocks.last_mut().unwrap_or(&mut preamble);
        if line.trim() == header {
            // Comments directly above a header belong to the row it opens.
            let start = current
                .iter()
                .rposition(|l| !is_comment(l))
                .map_or(0, |at| at + 1);
            let mut block = current.split_off(start);
            block.push(line);
            blocks.push(block);
        } else {
            current.push(line);
        }
    }
    if blocks.len() != before.len() {
        return None;
    }
    let known: BTreeMap<&str, (&str, &Vec<&str>)> = before
        .iter()
        .zip(&blocks)
        .map(|((key, text), block)| (key.as_str(), (text.as_str(), block)))
        .collect();

    let mut out = String::with_capacity(old.len());
    push_lines(&mut out, &preamble);
    for (key, text) in after {
        out.push('\n');
        match known.get(key.as_str()) {
            Some((was, block)) if *was == text.as_str() => push_lines(&mut out, block),
            Some((_, block)) => push_with_comments(&mut out, block, text),
            None => out.push_str(text),
        }
    }
    Some(out)
}

fn is_comment(line: &str) -> bool {
    line.trim_start().starts_with('#')
}

/// The key a row line sets, or the whole header line.
fn line_key(line: &str) -> Option<&str> {
    if line.starts_with("[[") {
        return Some(line.trim_end());
    }
    let (key, _) = line.split_once('=')?;
    let key = key.trim_end();
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    (!key.is_empty() && key.bytes().all(plain)).then_some(key)
}

/// `lines` without trailing blank ones.
fn push_lines(out: &mut String, lines: &[&str]) {
    let end = lines
        .iter()
        .rposition(|l| !l.trim().is_empty())
        .map_or(0, |at| at + 1);
    for line in &lines[..end] {
        out.push_str(line);
        out.push('\n');
    }
}

/// `text` with each comment of `block` back above the key it stood over, or at the end.
fn push_with_comments(out: &mut String, block: &[&str], text: &str) {
    let mut held: Vec<(&str, &str)> = Vec::new();
    let mut next = "";
    for &line in block.iter().rev() {
        if is_comment(line) {
            held.push((next, line));
        } else if let Some(key) = line_key(line) {
            next = key;
        }
    }
    held.reverse();
    for line in text.lines() {
        if let Some(key) = line_key(line) {
            held.retain(|(over, comment)| {
                if *over == key {
                    push_lines(out, &[*comment]);
                }
                *over != key
            });
        }
        push_lines(out, &[line]);
    }
    for (_, comment) in held {
        push_lines(out, &[comment]);
    }
}

fn push_str_kv(out: &mut String, key: &str, val: &str) {
    out.push_str(key);
    out.push_str(" = ");
    push_escaped_str(out, val);
    out.push('\n');
}

fn push_escaped_str(out: &mut String, val: &str) {
    out.push('"');
    for ch in val.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
}
