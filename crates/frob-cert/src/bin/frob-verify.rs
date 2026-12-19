#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]
//! Standalone offline certificate auditor binary `frob-verify` (BD-026).

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_cert::json::{JsonValue, serialize_canonical};
use frob_cert::kinds::registry::Class;
use frob_cert::limits::{COMPILED_LIMITS, RULE_INPUT_UNREADABLE, RULE_LIMITS_EXCEEDED};
use frob_cert::{
    AuditReport, BundleSetSummary, TRUSTED_BASE_LINE, Verdict, audit_bytes_with_query,
    finalize_bundle_set_reports, overall_verdict,
};

#[derive(Default)]
struct CliArgs {
    help: bool,
    json: bool,
    canonical_only: bool,
    reserialize: Option<PathBuf>,
    query: Option<PathBuf>,
    files: Vec<PathBuf>,
}

fn parse_args() -> Result<CliArgs, String> {
    let mut args = std::env::args_os();
    let _ = args.next();
    let mut p = CliArgs::default();
    let mut pos_only = false;
    while let Some(raw) = args.next() {
        if pos_only {
            p.files.push(PathBuf::from(raw));
            continue;
        }
        match raw.to_str() {
            Some("--") => pos_only = true,
            Some("-h" | "--help") => p.help = true,
            Some("--json") => p.json = true,
            Some("--canonical-only") => p.canonical_only = true,
            Some("--reserialize") => {
                p.reserialize = Some(PathBuf::from(
                    args.next()
                        .ok_or("--reserialize requires an output file path")?,
                ));
            }
            Some("--query") => {
                p.query = Some(PathBuf::from(
                    args.next().ok_or("--query requires a query file path")?,
                ));
            }
            Some(s) if s.starts_with('-') && s.len() > 1 => {
                return Err(format!("unknown option {s:?} (try --help)"));
            }
            _ => p.files.push(PathBuf::from(raw)),
        }
    }
    if !p.help && p.files.is_empty() {
        return Err("expected at least one input bundle path (try --help)".into());
    }
    if !p.help && p.canonical_only && p.query.is_some() {
        return Err("--canonical-only cannot be combined with --query".into());
    }
    if !p.help && p.reserialize.is_some() && p.files.len() > 1 {
        return Err("--reserialize accepts a single input file".into());
    }
    Ok(p)
}

fn print_help() {
    let mut out = io::stdout().lock();
    let _ = writeln!(
        out,
        "frob-verify {}\n\
         Offline std-only certificate auditor for FrankenRobotics (BD-026 / N12-03).\n\n\
         USAGE:\n  \
           frob-verify [--json] [--canonical-only] [--query <file>] [--reserialize <out>] <bundle>...\n  \
           frob-verify --help\n\n\
         OPTIONS:\n  \
           --json                Emit structured canonical JSON report on stdout\n  \
           --canonical-only      Check canonical JSON and BLAKE3 without kind dispatch (cannot combine with --query)\n  \
           --query <file>        Compare every frob.cert/1 bundle against the offered query file\n  \
           --reserialize <out>   Write canonical re-serialized bytes to <out>\n  \
           -h, --help            Print this help message and exit 0\n\n\
         EXIT CODES:\n  \
           0  Every bundle accepted\n  \
           2  None rejected and at least one unsupported\n  \
           3  At least one bundle rejected, unreadable, or invalid usage\n\n\
         {}\n\
         {}",
        frob_cert::AUDITOR_VERSION,
        COMPILED_LIMITS.summary_line(),
        TRUSTED_BASE_LINE,
    );
}

fn read_bounded_file(path: &PathBuf) -> Result<Vec<u8>, (&'static str, String)> {
    let file =
        File::open(path).map_err(|e| (RULE_INPUT_UNREADABLE, format!("cannot open: {e}")))?;
    let meta = file
        .metadata()
        .map_err(|e| (RULE_INPUT_UNREADABLE, format!("cannot stat: {e}")))?;
    if !meta.is_file() {
        return Err((
            RULE_INPUT_UNREADABLE,
            "input path is not a regular file".into(),
        ));
    }
    let max_bytes = COMPILED_LIMITS.max_file_bytes as u64;
    if meta.len() > max_bytes {
        return Err((
            RULE_LIMITS_EXCEEDED,
            format!(
                "file size {} bytes exceeds limit {} bytes",
                meta.len(),
                max_bytes
            ),
        ));
    }
    let mut buf = Vec::with_capacity(meta.len().min(max_bytes) as usize);
    file.take(max_bytes + 1)
        .read_to_end(&mut buf)
        .map_err(|e| (RULE_INPUT_UNREADABLE, format!("cannot read: {e}")))?;
    if buf.len() as u64 > max_bytes {
        return Err((
            RULE_LIMITS_EXCEEDED,
            format!("file size exceeds limit {max_bytes} bytes"),
        ));
    }
    Ok(buf)
}

fn unreadable_report(rule: &'static str, message: String) -> AuditReport {
    AuditReport {
        blake3_hex: String::new(),
        domain_blake3_hex: None,
        schema: None,
        kind: None,
        claim_class: None,
        equations_reviewed: None,
        declared_merkle_root: None,
        recomputed_values: None,
        verdict: Verdict::Reject {
            rule,
            refusal: None,
            path: "$".into(),
            message,
        },
        limits: COMPILED_LIMITS,
        interval_impl: frob_cert::interval::INTERVAL_IMPL_ID,
        trusted_base: TRUSTED_BASE_LINE,
        canonical_bytes: None,
    }
}

fn push_s(entries: &mut Vec<(String, JsonValue)>, k: &str, v: impl Into<String>) {
    entries.push((k.into(), JsonValue::Str(v.into())));
}

fn report_to_json_value(file_label: &str, r: &AuditReport) -> JsonValue {
    let mut e = Vec::new();
    push_s(&mut e, "blake3", &r.blake3_hex);
    if let Some(c) = r.claim_class {
        push_s(&mut e, "class", c.as_str());
    }
    if let Some(d) = &r.domain_blake3_hex {
        push_s(&mut e, "domain_blake3", d);
    }
    if let Some(rev) = r.equations_reviewed {
        e.push(("equations_reviewed".into(), JsonValue::Bool(rev)));
    }
    push_s(&mut e, "file", file_label);
    push_s(&mut e, "interval_impl", r.interval_impl);
    if let Some(k) = &r.kind {
        push_s(&mut e, "kind", k);
    }
    if let Some(v) = &r.recomputed_values {
        e.push(("recomputed_values".into(), v.clone()));
    }
    if let Some(s) = &r.schema {
        push_s(&mut e, "schema", s);
    }
    push_s(&mut e, "verdict", r.verdict.label());
    match &r.verdict {
        Verdict::Accept => {}
        Verdict::Reject {
            rule,
            refusal,
            path,
            message,
        } => {
            push_s(&mut e, "message", message);
            push_s(&mut e, "path", path);
            if let Some(rf) = refusal {
                push_s(&mut e, "refusal", *rf);
            }
            push_s(&mut e, "rule", *rule);
        }
        Verdict::Unsupported { kind, message } => {
            push_s(&mut e, "message", message);
            push_s(&mut e, "unsupported_kind", kind);
        }
    }
    e.sort_by(|(a, _), (b, _)| a.cmp(b));
    JsonValue::Obj(e)
}

fn set_to_json_value(s: &BundleSetSummary, labels: &[String]) -> JsonValue {
    let mut e = Vec::new();
    if let Some(c) = s.class {
        push_s(&mut e, "class", c.as_str());
    }
    e.push((
        "level_widths".into(),
        JsonValue::Arr(
            s.level_widths
                .iter()
                .map(|&w| JsonValue::Int(w as i64))
                .collect(),
        ),
    ));
    e.push((
        "merkle_root".into(),
        s.merkle_root
            .as_ref()
            .map_or(JsonValue::Null, |r| JsonValue::Str(r.clone())),
    ));
    if let Some(m) = &s.message {
        push_s(&mut e, "message", m);
    }
    if let Some(p) = &s.path {
        push_s(&mut e, "path", p);
    }
    e.push(("recomputed".into(), JsonValue::Bool(s.recomputed)));
    if let Some(rf) = s.refusal {
        push_s(&mut e, "refusal", rf);
    }
    if let Some(r) = s.rule {
        push_s(&mut e, "rule", r);
    }
    if let Some(idx) = s.weakest_entry
        && let Some(label) = labels.get(idx)
    {
        push_s(&mut e, "weakest_entry", label);
    }
    e.sort_by(|(a, _), (b, _)| a.cmp(b));
    JsonValue::Obj(e)
}

fn limits_to_json_value() -> JsonValue {
    let l = COMPILED_LIMITS;
    JsonValue::Obj(vec![
        (
            "max_bigint_bits".into(),
            JsonValue::Int(l.max_bigint_bits as i64),
        ),
        (
            "max_file_bytes".into(),
            JsonValue::Int(l.max_file_bytes as i64),
        ),
        (
            "max_json_depth".into(),
            JsonValue::Int(l.max_json_depth as i64),
        ),
        (
            "max_numeric_entries".into(),
            JsonValue::Int(l.max_numeric_entries as i64),
        ),
    ])
}

fn main() -> ExitCode {
    let args = match parse_args() {
        Ok(a) => a,
        Err(msg) => {
            let _ = writeln!(io::stderr().lock(), "frob-verify: {msg}");
            return ExitCode::from(3);
        }
    };
    if args.help {
        print_help();
        return ExitCode::SUCCESS;
    }
    let offered_query = match &args.query {
        None => None,
        Some(qpath) => match read_bounded_file(qpath) {
            Ok(b) => Some(b),
            Err((rule, msg)) => {
                let _ = writeln!(
                    io::stderr().lock(),
                    "frob-verify: --query {}: {rule}: {msg}",
                    qpath.display()
                );
                return ExitCode::from(3);
            }
        },
    };
    let mut labels = Vec::with_capacity(args.files.len());
    let mut reports = Vec::with_capacity(args.files.len());
    for path in &args.files {
        let label = path.as_os_str().to_string_lossy().into_owned();
        let mut report = match read_bounded_file(path) {
            Ok(b) => audit_bytes_with_query(
                &b,
                offered_query.as_deref(),
                COMPILED_LIMITS,
                args.canonical_only,
            ),
            Err((rule, msg)) => unreadable_report(rule, msg),
        };
        if let Some(out_path) = &args.reserialize
            && let Some(canonical) = &report.canonical_bytes
            && let Err(e) = fs::write(out_path, canonical)
        {
            report.verdict = Verdict::Reject {
                rule: RULE_INPUT_UNREADABLE,
                refusal: None,
                path: "$".into(),
                message: format!("cannot write --reserialize output: {e}"),
            };
        }
        labels.push(label);
        reports.push(report);
    }
    let set_summary = finalize_bundle_set_reports(
        &mut reports,
        &labels,
        offered_query.as_deref(),
        COMPILED_LIMITS,
        args.canonical_only,
    );
    let overall = overall_verdict(&reports, set_summary.as_ref());
    let mut out = io::stdout().lock();
    if args.json {
        let report_arr = labels
            .iter()
            .zip(&reports)
            .map(|(l, r)| report_to_json_value(l, r))
            .collect();
        let mut top = vec![
            ("limits".into(), limits_to_json_value()),
            ("overall".into(), JsonValue::Str(overall.into())),
            ("reports".into(), JsonValue::Arr(report_arr)),
        ];
        if let Some(set) = &set_summary {
            top.push(("set".into(), set_to_json_value(set, &labels)));
        }
        top.push((
            "trusted_base".into(),
            JsonValue::Str(TRUSTED_BASE_LINE.into()),
        ));
        let _ = writeln!(out, "{}", serialize_canonical(&JsonValue::Obj(top)));
    } else {
        for (label, rep) in labels.iter().zip(&reports) {
            let rev = match rep.equations_reviewed {
                Some(true) => " equations_reviewed=yes",
                Some(false) => " equations_reviewed=no",
                None => "",
            };
            match &rep.verdict {
                Verdict::Accept => {
                    let _ = writeln!(out, "accept   {label} blake3={}{rev}", rep.blake3_hex);
                }
                Verdict::Unsupported { kind, message } => {
                    let _ = writeln!(
                        out,
                        "unsupported  {label} kind={kind} blake3={}{rev} ({message})",
                        rep.blake3_hex
                    );
                }
                Verdict::Reject {
                    rule,
                    refusal,
                    path,
                    message,
                } => {
                    let rf = refusal.map(|r| format!(" refusal={r}")).unwrap_or_default();
                    let _ = writeln!(
                        out,
                        "reject   {label} rule={rule}{rf} path={path} blake3={} ({message})",
                        rep.blake3_hex
                    );
                }
            }
        }
        if let Some(set) = &set_summary {
            let cls = set.class.map_or("unknown", Class::as_str);
            let mr = if set.recomputed {
                set.merkle_root.as_deref().unwrap_or("none")
            } else {
                "not-recomputed"
            };
            if let Some(rule) = set.rule {
                let rf = set
                    .refusal
                    .map(|r| format!(" refusal={r}"))
                    .unwrap_or_default();
                let _ = writeln!(
                    out,
                    "set: reject rule={rule}{rf} path={} merkle_root={mr} class={cls} ({})",
                    set.path.as_deref().unwrap_or("lineage.merkle_root"),
                    set.message.as_deref().unwrap_or("")
                );
            } else {
                let decl = if !set.recomputed
                    && let Some(d) = set.merkle_root.as_deref()
                {
                    format!(" declared_merkle_root={d}")
                } else {
                    String::new()
                };
                let _ = writeln!(
                    out,
                    "set: {overall} entries={} class={cls} merkle_root={mr}{decl} recomputed={}",
                    reports.len(),
                    set.recomputed
                );
            }
        }
        let _ = writeln!(out, "{}", COMPILED_LIMITS.summary_line());
        let _ = writeln!(out, "{TRUSTED_BASE_LINE}");
    }
    match overall {
        "reject" => ExitCode::from(3),
        "unsupported" => ExitCode::from(2),
        _ => ExitCode::SUCCESS,
    }
}
