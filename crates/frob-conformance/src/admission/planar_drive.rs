//! What an `INT-FSIM-05` record says about the counterexample catalogue (`BD-033`).
//!
//! `CX-182` and `CX-352` quote a number reported from FrankenSim's planar drive: zero translation at
//! heading 32 rad. They are `FACT` entries, so their controls stay obligations until the number is
//! measured here. A record that reproduces it sets `rerun = true` and its own hash on both; a record
//! that measures anything else leaves the catalogue as it is.

use std::fmt;
use std::path::Path;

use frob_core::id::hash_blob;
use frob_core::testkit::registry::{COUNTEREXAMPLES_PATH, Counterexamples};

use super::{AdmissionError, AdmissionRecord, AdmissionStatus, MeasureNum, atomic_write_new};
use crate::counterexamples::is_fact_label;
use crate::counterexamples::rerun::set_rerun;

/// The gate whose records this step reads.
pub const GATE: &str = "INT-FSIM-05";
/// Name of the re-read fact that holds the displacement FrankenSim's routine returned.
pub const DISPLACEMENT_FACT: &str = "fs-mbd planar_drive near-straight displacement";
/// Name of the measured 0 or 1 that says whether the reported defect showed.
pub const REPRODUCED_FLAG: &str = "zero_translation_reproduces";
/// The catalogue entries that quote the reported number.
pub const ENTRIES: [&str; 2] = ["CX-182", "CX-352"];

/// What the step did to one entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryState {
    /// The entry carries `rerun = true` and the record's hash.
    Set,
    /// The record measured another displacement; the entry keeps `rerun = false`.
    NotReproduced,
    /// The entry quotes no reported number.
    NotFact,
    /// The catalogue has no such entry yet.
    Absent,
}

impl fmt::Display for EntryState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Set => "rerun-set",
            Self::NotReproduced => "not-reproduced",
            Self::NotFact => "not-a-fact-entry",
            Self::Absent => "cx-entry-absent",
        })
    }
}

/// The state of each of [`ENTRIES`].
pub type EntryStates = [(&'static str, EntryState); 2];

/// Apply `record` to the catalogue text and return the new text.
///
/// # Errors
///
/// A record of another gate, one that measured nothing, one whose flag and displacement disagree, or
/// an entry that already carries another receipt.
pub fn apply(
    catalogue: &str,
    record: &AdmissionRecord,
) -> Result<(String, EntryStates), AdmissionError> {
    let reproduced = zero_translation(record)?;
    let hash = hash_blob(record.to_canonical_bytes()?.as_bytes()).to_hex();
    let entries = Counterexamples::parse_str(catalogue, COUNTEREXAMPLES_PATH)
        .map_err(|e| AdmissionError::new("parse-error", e.to_string()))?;
    let mut text = catalogue.to_owned();
    let mut states = ENTRIES.map(|id| (id, EntryState::Absent));
    for (id, state) in &mut states {
        let Some(entry) = entries.get(id) else {
            continue;
        };
        *state = if !is_fact_label(&entry.label) {
            EntryState::NotFact
        } else if !reproduced {
            EntryState::NotReproduced
        } else {
            text = set_rerun(&text, id, &format!("blake3:{hash}"))
                .map_err(|e| AdmissionError::new("rerun-refused", e))?;
            EntryState::Set
        };
    }
    Ok((text, states))
}

/// Apply the stored record at `record_path` to the catalogue under `root`.
///
/// # Errors
///
/// Those of [`apply`], a record whose file name is not its hash, or a failed read or write.
pub fn apply_stored(root: &Path, record_path: &Path) -> Result<EntryStates, AdmissionError> {
    let read = |path: &Path| {
        std::fs::read(path)
            .map_err(|e| AdmissionError::new("io-error", format!("{}: {e}", path.display())))
    };
    let bytes = read(&root.join(record_path))?;
    let hash = hash_blob(&bytes).to_hex();
    if record_path.file_stem().and_then(|s| s.to_str()) != Some(hash.as_str()) {
        return Err(AdmissionError::new(
            "record-edited",
            format!("{} has content hash {hash}", record_path.display()),
        ));
    }
    let record = AdmissionRecord::from_json_bytes(&bytes)?;
    let path = root.join(COUNTEREXAMPLES_PATH);
    let catalogue = String::from_utf8(read(&path)?)
        .map_err(|e| AdmissionError::new("parse-error", e.to_string()))?;
    let (updated, states) = apply(&catalogue, &record)?;
    if updated != catalogue {
        atomic_write_new(&path, updated.as_bytes())?;
    }
    Ok(states)
}

/// Whether the record reproduces the report: the routine returned exactly (0, 0) m.
fn zero_translation(record: &AdmissionRecord) -> Result<bool, AdmissionError> {
    let unusable = |what: String| AdmissionError::new("record-unusable", what);
    if record.gate != GATE {
        return Err(unusable(format!(
            "record of `{}`, not `{GATE}`",
            record.gate
        )));
    }
    if !matches!(record.status, AdmissionStatus::Pass | AdmissionStatus::Fail) {
        return Err(unusable(format!(
            "status `{}`: nothing was measured",
            record.status.as_str()
        )));
    }
    let flag = record
        .measured
        .iter()
        .find(|m| m.name == REPRODUCED_FLAG)
        .and_then(|m| m.value);
    let fact = record
        .facts_reread
        .iter()
        .find(|f| f.fact == DISPLACEMENT_FACT)
        .ok_or_else(|| unusable(format!("no re-read fact `{DISPLACEMENT_FACT}`")))?;
    let moved = displacement(&fact.value)
        .ok_or_else(|| unusable(format!("`{}` is not a displacement", fact.value)))?;
    let zero = moved == [0.0, 0.0];
    match flag {
        Some(MeasureNum::Int(0)) if !zero => Ok(false),
        Some(MeasureNum::Int(1)) if zero => Ok(true),
        other => Err(unusable(format!(
            "`{REPRODUCED_FLAG}` is {other:?} but the displacement is {}",
            fact.value
        ))),
    }
}

/// Read `(x, y) m`.
fn displacement(text: &str) -> Option<[f64; 2]> {
    let (x, y) = text
        .strip_prefix('(')?
        .strip_suffix(") m")?
        .split_once(", ")?;
    let point = [x.parse::<f64>().ok()?, y.parse::<f64>().ok()?];
    point.iter().all(|v| v.is_finite()).then_some(point)
}
