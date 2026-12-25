//! Recording on a `FACT` entry that its reported number was measured again: `rerun = true` with the
//! receipt of the measurement.

/// Check that `receipt` is `blake3:<64 lower-case hex digits>`.
///
/// # Errors
///
/// Names the receipt when it has another form.
pub fn check_receipt(receipt: &str) -> Result<(), String> {
    let hex = receipt
        .strip_prefix("blake3:")
        .ok_or_else(|| format!("receipt `{receipt}` is not `blake3:<hex>`"))?;
    if hex.len() != 64 || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return Err(format!(
            "receipt `{receipt}` is not `blake3:<64 lower hex>`"
        ));
    }
    Ok(())
}

/// Whether the catalogue text has an entry `id`.
#[must_use]
pub fn has_entry(catalogue: &str, id: &str) -> bool {
    entry_span(&catalogue.lines().collect::<Vec<_>>(), id).is_some()
}

/// Set `rerun = true` and `rerun_receipt = "<receipt>"` on entry `id` of the catalogue text. No
/// other line changes, and a second application changes no byte.
///
/// # Errors
///
/// A receipt of the wrong form, a missing entry, an entry without a `rerun` line, or an entry that
/// already carries a different receipt.
pub fn set_rerun(catalogue: &str, id: &str, receipt: &str) -> Result<String, String> {
    check_receipt(receipt)?;
    let mut lines: Vec<&str> = catalogue.lines().collect();
    let (start, end) = entry_span(&lines, id).ok_or_else(|| format!("no entry {id}"))?;
    let rerun_at = (start..end)
        .find(|&i| lines[i].starts_with("rerun = "))
        .ok_or_else(|| format!("{id} has no `rerun` line"))?;
    let receipt_at = (start..end).find(|&i| lines[i].starts_with("rerun_receipt = "));
    let wanted = format!("rerun_receipt = \"{receipt}\"");
    if let Some(i) = receipt_at {
        let current = lines[i];
        if current != "rerun_receipt = \"\"" && current != wanted {
            return Err(format!("{id} already carries `{current}`"));
        }
        lines[i] = &wanted;
    } else {
        lines.insert(rerun_at + 1, &wanted);
    }
    lines[rerun_at] = "rerun = true";
    let mut out = lines.join("\n");
    if catalogue.ends_with('\n') {
        out.push('\n');
    }
    Ok(out)
}

/// Line range `[start, end)` of the `[[cx]]` table whose `id` is `id`.
fn entry_span(lines: &[&str], id: &str) -> Option<(usize, usize)> {
    let id_line = format!("id = \"{id}\"");
    let at = lines.iter().position(|l| l.trim() == id_line)?;
    let start = (0..at).rev().find(|&i| lines[i].trim() == "[[cx]]")?;
    let end = (at + 1..lines.len())
        .find(|&i| lines[i].trim_start().starts_with("[["))
        .unwrap_or(lines.len());
    Some((start, end))
}
