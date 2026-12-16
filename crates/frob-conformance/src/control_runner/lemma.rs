//! Dispatch the catalogue's synthetic Lemma cases through the actual offline
//! auditor. The first failing rule, field and refusal must all agree.
use super::ControlEval;
use frob_cert::{Verdict, audit_bytes};
use frob_core::{
    registry::toml::{self, Value},
    testkit::registry::Control,
};
use std::{fs, path::Path};

pub(super) const FIXTURE: &str = "fixtures/gauntlet/lemma_shortcuts.toml";

fn bundle(ctrl: &Control, root: &Path, text: &str) -> Result<Vec<u8>, String> {
    let doc = toml::parse(text.as_bytes()).map_err(|e| e.to_string())?;
    let rows = doc
        .get("bundle")
        .and_then(Value::as_array)
        .ok_or("missing bundle table")?;
    let mut selected = None;
    for row in rows {
        let Value::Table(fields) = &row.value else {
            return Err("invalid bundle table".into());
        };
        if fields.get("target").and_then(Value::as_str) != Some(ctrl.target.as_str()) {
            continue;
        }
        if selected.is_some()
            || fields.get("case").and_then(Value::as_str) != Some(ctrl.seed.as_str())
        {
            return Err(format!(
                "duplicate or mismatched Lemma binding for {}",
                ctrl.target
            ));
        }
        let name = fields
            .get("file")
            .and_then(Value::as_str)
            .ok_or("missing specimen")?;
        if !name.starts_with("reject-")
            || !name.ends_with(".frobcert")
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
        {
            return Err(format!("invalid Lemma specimen name {name}"));
        }
        selected = Some(name);
    }
    let file = selected.ok_or_else(|| format!("no bundle for {}", ctrl.target))?;
    let path = root
        .join("crates/frob-cert/tests/golden/mutants")
        .join(file);
    fs::read(&path).map_err(|e| format!("{}: {e}", path.display()))
}

pub(super) fn evaluate(ctrl: &Control, root: &Path, text: &str) -> ControlEval {
    if !ctrl.expect.starts_with("lemma reject ") {
        return ControlEval::Stale {
            detail: format!("missing Lemma rejection for {}", ctrl.target),
        };
    }
    let bytes = match bundle(ctrl, root, text) {
        Ok(bytes) => bytes,
        Err(detail) => return ControlEval::Stale { detail },
    };
    match audit_bytes(&bytes).verdict {
        Verdict::Reject {
            rule,
            path,
            refusal,
            ..
        } => ControlEval::Failed {
            observed: format!("lemma reject {rule} {path} {}", refusal.unwrap_or("-")),
        },
        Verdict::Accept => ControlEval::DidNotFail {
            detail: format!("auditor accepted {}", ctrl.target),
        },
        Verdict::Unsupported { kind, .. } => ControlEval::Stale {
            detail: format!("checker not available for {kind}"),
        },
    }
}
