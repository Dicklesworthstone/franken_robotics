//! The line an admission test of `frob-fsim` prints: `<gate> <JSON>`, with the gate id in lower case and
//! the `measured` and `facts_reread` fields of an `admission record --input` file.

use frob_core::json::{self, Limits};

use super::{AdmissionError, MeasuredEntry, decode_measured_vec};

/// The `measured` entries of `gate` in a test's output.
///
/// # Errors
///
/// No report line, more than one, or one that is not the recorder's JSON.
pub fn read(output: &str, gate: &str) -> Result<Vec<MeasuredEntry>, AdmissionError> {
    let unreadable = |what: String| AdmissionError::new("report-unreadable", what);
    let prefix = format!("{} ", gate.to_ascii_lowercase());
    let mut lines = output.lines().filter_map(|line| line.strip_prefix(&prefix));
    let (Some(line), None) = (lines.next(), lines.next()) else {
        return Err(unreadable(format!("expected one `{prefix}` line")));
    };
    let report =
        json::admit(line.as_bytes(), &Limits::default()).map_err(|e| unreadable(e.to_string()))?;
    let measured = report
        .value()
        .get("measured")
        .ok_or_else(|| unreadable("no `measured`".to_owned()))?;
    let entries = decode_measured_vec(measured)?;
    if entries.is_empty() {
        return Err(unreadable("`measured` is empty".to_owned()));
    }
    Ok(entries)
}

/// The first entry that has no value or misses its threshold.
#[must_use]
pub fn first_missed(measured: &[MeasuredEntry]) -> Option<&MeasuredEntry> {
    measured.iter().find(|m| {
        !m.value
            .is_some_and(|value| m.relation.satisfied(value, m.threshold))
    })
}

#[cfg(test)]
mod tests {
    use super::{first_missed, read};

    const LINE: &str = r#"{"facts_reread":[],"measured":[{"name":"power","relation":"<=","threshold":1e-12,"unit":"1","value":5e-16},{"name":"fixtures","relation":">=","threshold":3,"unit":"fixtures","value":2}]}"#;

    #[test]
    fn a_report_is_found_between_other_lines() {
        let output = format!("running 1 test\nint-fsim-02 {LINE}\ntest result: ok.\n");
        let measured = read(&output, "INT-FSIM-02").expect("a report");
        assert_eq!(measured.len(), 2);
        assert_eq!(
            first_missed(&measured).map(|m| m.name.as_str()),
            Some("fixtures")
        );
        assert!(first_missed(&measured[..1]).is_none());
    }

    #[test]
    fn a_missing_foreign_double_or_empty_report_is_refused() {
        for output in [
            String::new(),
            format!("int-fsim-03 {LINE}\n"),
            format!("int-fsim-02 {LINE}\nint-fsim-02 {LINE}\n"),
            "int-fsim-02 not json\n".to_owned(),
            "int-fsim-02 {\"measured\":[]}\n".to_owned(),
            "int-fsim-02 {}\n".to_owned(),
        ] {
            assert!(read(&output, "INT-FSIM-02").is_err(), "{output}");
        }
    }
}
