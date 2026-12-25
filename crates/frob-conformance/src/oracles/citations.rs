//! No known answer may take its expected value from an oracle that is held out.
//!
//! A row says where its value comes from in `truth`. Other cells may name a held-out routine: it can
//! be the subject of a case, or the defect its control plants.

use frob_core::registry::toml::Value;
use frob_core::testkit::registry::KnownAnswers;

use super::{OracleError, OracleErrorKind, OracleRegister};

/// One finding per known-answer row whose `truth` names a held-out oracle by its register id, its
/// routine (`planar_drive`) or its path (`fs-mbd::planar_drive`).
#[must_use]
pub fn held_out_citations(register: &OracleRegister, answers: &KnownAnswers) -> Vec<OracleError> {
    let mut findings = Vec::new();
    for row in answers.all() {
        let mut names = Vec::new();
        collect_names(&row.truth.value, &mut names);
        let cited = names.iter().find_map(|name| {
            register
                .resolve(name)
                .or_else(|| register.resolve(&name.replace('-', "_")))
                .filter(|oracle| !oracle.held_out.trim().is_empty())
        });
        if let Some(oracle) = cited {
            findings.push(OracleError::new(
                OracleErrorKind::HeldOut,
                &row.id,
                format!(
                    "`truth` cites oracle `{}`, which is held out: {}",
                    oracle.id, oracle.held_out
                ),
            ));
        }
    }
    findings
}

/// Every word of the value that could name an oracle.
fn collect_names<'a>(value: &'a Value, names: &mut Vec<&'a str>) {
    match value {
        Value::Str(text) => names.extend(
            text.split(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | ':')))
                .map(|word| word.trim_matches(':'))
                .filter(|word| !word.is_empty()),
        ),
        Value::Array(items) => {
            for item in items {
                collect_names(&item.value, names);
            }
        }
        Value::Table(table) => {
            for (_, item) in table.iter() {
                collect_names(&item.value, names);
            }
        }
        Value::Int(_) | Value::Bool(_) => {}
    }
}
