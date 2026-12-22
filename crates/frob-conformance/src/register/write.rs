#![deny(unsafe_code)]

//! Validated write path for `registries/gates.toml` (`N40-01` step 5).
//!
//! Runs every register rule and all ten write-time refusals against a candidate snapshot
//! BEFORE writing any bytes to disk. On any refusal the target file is left bit-identical.

use std::fs;
use std::path::Path;
use std::process;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::register::validate::{
    Part, Register, ValidationContext, Violation, load_with_context, parse_register_bytes,
    print_part_toml, validate,
};

/// Apply `part` to `gate_id` on an in-memory clone of `register` and validate every rule
/// and refusal under `ctx`.
pub fn record_in_memory(
    register: &Register,
    gate_id: &str,
    part: Part,
    ctx: &ValidationContext,
) -> Result<Register, Vec<Violation>> {
    let mut candidate = register.clone();
    let Some(gate) = candidate.get_mut(gate_id) else {
        return Err(vec![Violation {
            reason: "unknown-gate",
            harness_reason: None,
            gate_id: Some(gate_id.to_owned()),
            field: Some("id".to_owned()),
            message: format!("gate `{gate_id}` does not exist in register"),
            repair: "register the gate row before recording a part",
        }]);
    };
    if gate.is_kill() {
        return Err(vec![Violation {
            reason: "kill-row-measurement-field",
            harness_reason: None,
            gate_id: Some(gate_id.to_owned()),
            field: Some("part".to_owned()),
            message: format!("cannot record a [[gate.part]] on kill row `{gate_id}`"),
            repair: "record kill-gate decisions via N40-03 decision fields",
        }]);
    }

    if let Some(existing) = gate
        .parts
        .iter_mut()
        .find(|p| p.milestone == part.milestone)
    {
        *existing = part;
    } else {
        gate.parts.push(part);
    }

    let violations = validate(&candidate, ctx);
    if violations.is_empty() {
        Ok(candidate)
    } else {
        Err(violations)
    }
}

/// Record a validated `[[gate.part]]` into `path`, refusing and leaving `path` untouched on
/// any rule violation or write-time refusal (`N40-01`).
///
/// Writes canonically printed TOML via sibling staging file + atomic rename so partial
/// writes are impossible.
pub fn record(
    path: &Path,
    gate_id: &str,
    part: Part,
    ctx: &ValidationContext,
) -> Result<Register, Vec<Violation>> {
    let current = load_with_context(path, ctx)?;
    let milestone = part.milestone.clone();
    let updated = record_in_memory(&current, gate_id, part, ctx)?;
    let original = fs::read(path).unwrap_or_default();
    let bytes = splice_recorded(&original, &updated, gate_id, &milestone)
        .unwrap_or_else(|| updated.print_toml().into_bytes());
    write_atomic(path, &String::from_utf8_lossy(&bytes))?;
    Ok(updated)
}

/// The register file with only the recorded part of `gate_id` changed (`RC2-08`).
///
/// `None` when the part's lines cannot be found unambiguously or the edited text does
/// not read back as `updated`; the caller then prints the whole register, which drops
/// the file's comments.
#[must_use]
pub fn splice_recorded(
    original: &[u8],
    updated: &Register,
    gate_id: &str,
    milestone: &str,
) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(original).ok()?;
    let part = updated
        .get(gate_id)?
        .parts
        .iter()
        .find(|p| p.milestone == milestone)?;
    let printed = print_part_toml(part);
    let spliced = crate::register::splice::splice_gate_part(text, gate_id, milestone, &printed)?;
    let reread = parse_register_bytes(spliced.as_bytes(), "registries/gates.toml").ok()?;
    (reread.print_toml() == updated.print_toml()).then(|| spliced.into_bytes())
}

fn write_atomic(path: &Path, content: &str) -> Result<(), Vec<Violation>> {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let n = SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = process::id();
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("gates.toml");
    let staging = parent.join(format!(".{file_name}.tmp.{pid}.{n}"));

    fs::write(&staging, content.as_bytes()).map_err(|e| {
        vec![Violation {
            reason: "io-error",
            harness_reason: None,
            gate_id: None,
            field: None,
            message: format!("failed writing staging file {}: {e}", staging.display()),
            repair: "check directory permissions and disk space",
        }]
    })?;
    fs::rename(&staging, path).map_err(|e| {
        vec![Violation {
            reason: "io-error",
            harness_reason: None,
            gate_id: None,
            field: None,
            message: format!(
                "failed atomically renaming {} -> {}: {e}",
                staging.display(),
                path.display()
            ),
            repair: "check filesystem permissions on target directory",
        }]
    })?;
    Ok(())
}
