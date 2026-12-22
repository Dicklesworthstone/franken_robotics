//! Line-level edits of the registry files a gate recording writes (`RC2-08`).
//!
//! A recording used to print `registries/gates.toml` and `controls.toml` whole through
//! their serializers, which drops every comment (the 20-line header included) and every
//! line equal to a default. These edits change only the lines the recording changes. The
//! caller re-reads the result and keeps it only when it equals the canonical record;
//! otherwise it falls back to the whole-file print.
#![deny(unsafe_code)]

fn is_content(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && !t.starts_with('#')
}

fn ends_block(line: &str) -> bool {
    !is_content(line) || line.trim_start().starts_with("[[")
}

/// The one index `i` where `lines[i]` is `header` and `lines[i + 1]` is `id = "<id>"`.
fn find_entry(lines: &[&str], header: &str, id: &str) -> Option<usize> {
    let id_line = format!("id = \"{id}\"");
    let mut found = (0..lines.len().saturating_sub(1))
        .filter(|&i| lines[i].trim() == header && lines[i + 1].trim() == id_line);
    let first = found.next()?;
    found.next().is_none().then_some(first)
}

/// Replace the `[[gate.part]]` block of `milestone` under gate `gate_id` with
/// `printed_part` (which starts with `[[gate.part]]` and ends in a newline), or append it
/// after the gate's last line when the gate has no part for that milestone.
///
/// Returns `None` when the gate or its part cannot be found unambiguously.
#[must_use]
pub fn splice_gate_part(
    original: &str,
    gate_id: &str,
    milestone: &str,
    printed_part: &str,
) -> Option<String> {
    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let start = find_entry(&lines, "[[gate]]", gate_id)?;
    let end = (start + 1..lines.len())
        .find(|&j| lines[j].trim_start().starts_with("[[") && lines[j].trim() != "[[gate.part]]")
        .unwrap_or(lines.len());
    let milestone_line = format!("milestone = \"{milestone}\"");
    let parts: Vec<(usize, usize)> = (start + 1..end)
        .filter(|&k| lines[k].trim() == "[[gate.part]]")
        .map(|k| {
            let e = (k + 1..end).find(|&j| ends_block(lines[j])).unwrap_or(end);
            (k, e)
        })
        .filter(|&(k, e)| lines[k + 1..e].iter().any(|l| l.trim() == milestone_line))
        .collect();
    let mut out = String::with_capacity(original.len() + printed_part.len() + 1);
    match parts[..] {
        [(k, e)] => {
            out.extend(lines[..k].iter().copied());
            out.push_str(printed_part);
            out.extend(lines[e..].iter().copied());
        }
        [] => {
            let last = (start..end).rev().find(|&j| is_content(lines[j]))?;
            out.extend(lines[..=last].iter().copied());
            if !out.ends_with('\n') {
                out.push('\n');
            }
            out.push('\n');
            out.push_str(printed_part);
            out.extend(lines[last + 1..].iter().copied());
        }
        _ => return None,
    }
    Some(out)
}

/// Set the `key` line of `[[control]]` `control_id` to `printed_line` (one line ending in
/// a newline), inserting it after the control's `after_key` line when it has none.
///
/// Returns `None` when the control or the anchor line cannot be found unambiguously.
#[must_use]
pub fn splice_control_line(
    original: &str,
    control_id: &str,
    key: &str,
    after_key: &str,
    printed_line: &str,
) -> Option<String> {
    let lines: Vec<&str> = original.split_inclusive('\n').collect();
    let start = find_entry(&lines, "[[control]]", control_id)?;
    let end = (start + 1..lines.len())
        .find(|&j| ends_block(lines[j]))
        .unwrap_or(lines.len());
    let is_key = |line: &str, k: &str| {
        line.trim_start()
            .strip_prefix(k)
            .is_some_and(|rest| rest.trim_start().starts_with('='))
    };
    let only = |k: &str| {
        let mut hits = (start + 1..end).filter(|&j| is_key(lines[j], k));
        let first = hits.next()?;
        hits.next().is_none().then_some(first)
    };
    let (keep_to, resume_at) = if let Some(at) = only(key) {
        (at, at + 1)
    } else {
        let anchor = only(after_key)?;
        if !lines[anchor].ends_with('\n') {
            return None;
        }
        (anchor + 1, anchor + 1)
    };
    let mut out = String::with_capacity(original.len() + printed_line.len());
    out.extend(lines[..keep_to].iter().copied());
    out.push_str(printed_line);
    out.extend(lines[resume_at..].iter().copied());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    const GATES: &str = "# Header kept.\n\nschema = \"frob.gates/1\"\n\n[[gate]]\nid = \"GATE-A-01\"\nmilestone = \"M0\"\n\n[[gate.part]]\nmilestone = \"M0\"\nstatus = \"not-run\"\n\n# Banner kept.\n\n[[gate]]\nid = \"GATE-B-01\"\nmilestone = \"M1\"\n\n[[amendment]]\nid = \"AMD-1\"\n";

    #[test]
    fn replaces_only_the_matching_part() {
        let part = "[[gate.part]]\nmilestone = \"M0\"\nstatus = \"pass\"\n";
        let out = splice_gate_part(GATES, "GATE-A-01", "M0", part).unwrap();
        assert_eq!(
            out,
            GATES.replace("status = \"not-run\"", "status = \"pass\"")
        );
    }

    #[test]
    fn appends_a_new_part_after_the_gate_and_before_the_next_header() {
        let part = "[[gate.part]]\nmilestone = \"M1\"\nstatus = \"pass\"\n";
        let out = splice_gate_part(GATES, "GATE-B-01", "M1", part).unwrap();
        assert_eq!(
            out,
            GATES.replace(
                "milestone = \"M1\"\n\n[[amendment]]",
                "milestone = \"M1\"\n\n[[gate.part]]\nmilestone = \"M1\"\nstatus = \"pass\"\n\n[[amendment]]"
            )
        );
        let out = splice_gate_part(GATES, "GATE-A-01", "M1", part).unwrap();
        assert!(out.contains("status = \"not-run\"\n\n[[gate.part]]\nmilestone = \"M1\""));
        assert!(out.contains("# Banner kept."));
    }

    #[test]
    fn refuses_unknown_or_duplicated_gates() {
        let part = "[[gate.part]]\nmilestone = \"M0\"\n";
        assert!(splice_gate_part(GATES, "GATE-Z-01", "M0", part).is_none());
        let twice = format!("{GATES}\n[[gate]]\nid = \"GATE-A-01\"\n");
        assert!(splice_gate_part(&twice, "GATE-A-01", "M0", part).is_none());
    }

    const CONTROLS: &str = "# Controls header.\nschema = \"x\"\n\n[[control]]\nid = \"NC-0001\"\nexpect = \"e\"\nstate = \"runnable\"\n\n[[control]]\nid = \"NC-0002\"\nexpect = \"e\"\nlast_seen = { caught = false, session = \"s\", date = \"d\" }\n";

    #[test]
    fn inserts_or_replaces_one_control_line() {
        let line = "last_seen = { caught = true, session = \"s2\", date = \"d2\" }\n";
        let out = splice_control_line(CONTROLS, "NC-0001", "last_seen", "expect", line).unwrap();
        assert_eq!(
            out,
            CONTROLS.replace(
                "expect = \"e\"\nstate",
                &format!("expect = \"e\"\n{line}state")
            )
        );
        let out = splice_control_line(CONTROLS, "NC-0002", "last_seen", "expect", line).unwrap();
        assert_eq!(
            out,
            CONTROLS.replace(
                "last_seen = { caught = false, session = \"s\", date = \"d\" }\n",
                line
            )
        );
        assert!(splice_control_line(CONTROLS, "NC-0009", "last_seen", "expect", line).is_none());
    }
}
