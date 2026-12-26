#![allow(clippy::print_stdout, clippy::print_stderr)]

use frob_cli::{
    galaxy_brain::{ExplainLevel, GalaxyBrainCard},
    grammar,
};

use std::{
    env, fs,
    io::{self, Read, Write},
    panic::{self, AssertUnwindSafe},
    path::PathBuf,
    process::ExitCode,
};

use frob_verbs::{
    admit::{MAX_ARGUMENT_BYTES, argument_document},
    dispatch::{
        CommonArgs, DaemonClient, Dispatch, DispatchCx, Frame, InProcess, InputSchema, OnCancel,
        Pipeline, Request, Socket, WireEnvelope,
    },
    envelope::{Cost, Envelope, FaultContext, RefusalFields, Tree, embedded_registry},
    handlers::{handler_table, preanalysis_lines},
    operator,
    registry::{VERBS, VerbEntry, lookup_input_schema},
};

type Error = Box<dyn std::error::Error>;

fn main() -> ExitCode {
    panic::set_hook(Box::new(|_| ()));
    let mut invalid_utf8 = false;
    let mut args = env::args_os()
        .skip(1)
        .map(|s| {
            s.into_string().unwrap_or_else(|s| {
                invalid_utf8 = true;
                s.to_string_lossy().into_owned()
            })
        })
        .collect::<Vec<_>>();
    let mut json = false;
    let mut help = false;
    let mut no_daemon = false;
    let mut explain_level: Option<ExplainLevel> = None;
    let mut process_error =
        invalid_utf8.then(|| ("args", "Arguments must be valid UTF-8.".to_owned()));
    let mut session = env::var("FROB_SESSION").ok();
    let mut registries_root: Option<PathBuf> =
        env::var_os("FROB_REGISTRIES_ROOT").map(PathBuf::from);
    let end_options = args.iter().position(|a| a == "--").unwrap_or(args.len());
    let trailing = args.split_off(end_options);
    let mut command = Vec::new();
    let mut options = args.into_iter().peekable();
    while let Some(arg) = options.next() {
        match arg.as_str() {
            "--json" => json = true,
            "--help" | "-h" => help = true,
            "--no-daemon" => no_daemon = true,
            "--session" => {
                if options.peek().is_some_and(|v| !v.starts_with("--")) {
                    session = options.next();
                } else if process_error.is_none() {
                    process_error = Some(("session", "--session requires a value".to_owned()));
                }
            }
            s if s.starts_with("--session=") => {
                let val = &s["--session=".len()..];
                if val.is_empty() {
                    if process_error.is_none() {
                        process_error = Some(("session", "--session cannot be empty".to_owned()));
                    }
                } else {
                    session = Some(val.to_owned());
                }
            }
            "--registries-root" => {
                if options.peek().is_some_and(|v| !v.starts_with("--")) {
                    let val = options.next().unwrap_or_default();
                    let path = PathBuf::from(&val);
                    if !path.is_dir() {
                        if process_error.is_none() {
                            process_error = Some((
                                "registries_root",
                                format!(
                                    "--registries-root path is not an existing directory: {val}"
                                ),
                            ));
                        }
                    } else {
                        registries_root = Some(path);
                    }
                } else if process_error.is_none() {
                    process_error = Some((
                        "registries_root",
                        "--registries-root requires a directory path".to_owned(),
                    ));
                }
            }
            s if s.starts_with("--registries-root=") => {
                let val = &s["--registries-root=".len()..];
                let path = PathBuf::from(val);
                if val.is_empty() || !path.is_dir() {
                    if process_error.is_none() {
                        process_error = Some((
                            "registries_root",
                            format!("--registries-root path is not an existing directory: {val}"),
                        ));
                    }
                } else {
                    registries_root = Some(path);
                }
            }
            "--session-token-file" => {
                if options.peek().is_some_and(|v| !v.starts_with("--")) {
                    let val = options.next().unwrap_or_default();
                    match read_session_token_file(&val) {
                        Ok(tok) => session = Some(tok),
                        Err(msg) => {
                            if process_error.is_none() {
                                process_error = Some(("session_token_file", msg));
                            }
                        }
                    }
                } else if process_error.is_none() {
                    process_error = Some((
                        "session_token_file",
                        "--session-token-file requires a file path".to_owned(),
                    ));
                }
            }
            s if s.starts_with("--session-token-file=") => {
                let val = &s["--session-token-file=".len()..];
                match read_session_token_file(val) {
                    Ok(tok) => session = Some(tok),
                    Err(msg) => {
                        if process_error.is_none() {
                            process_error = Some(("session_token_file", msg));
                        }
                    }
                }
            }
            "--explain-level" => {
                if options.peek().is_some_and(|v| !v.starts_with("--")) {
                    let val = options.next().unwrap_or_default();
                    match ExplainLevel::parse_str(&val) {
                        Ok(lvl) => explain_level = Some(lvl),
                        Err(_) => {
                            if process_error.is_none() {
                                process_error = Some((
                                    "explain_level",
                                    format!(
                                        "invalid --explain-level `{val}`; expected 0, 1, 2, or 3"
                                    ),
                                ));
                            }
                        }
                    }
                } else if process_error.is_none() {
                    process_error = Some((
                        "explain_level",
                        "--explain-level requires a value (0, 1, 2, or 3)".to_owned(),
                    ));
                }
            }
            s if s.starts_with("--explain-level=") => {
                let val = &s["--explain-level=".len()..];
                match ExplainLevel::parse_str(val) {
                    Ok(lvl) => explain_level = Some(lvl),
                    Err(_) => {
                        if process_error.is_none() {
                            process_error = Some((
                                "explain_level",
                                format!("invalid --explain-level `{val}`; expected 0, 1, 2, or 3"),
                            ));
                        }
                    }
                }
            }
            _ => command.push(arg),
        }
    }
    command.extend(trailing);
    let mut stdout = io::stdout().lock();
    if command == ["--version"] {
        return if writeln!(stdout, "frob {}", env!("CARGO_PKG_VERSION")).is_ok() {
            ExitCode::SUCCESS
        } else {
            ExitCode::from(9)
        };
    }
    let entry = grammar::locate(&VERBS, &command);
    let verb = entry.map_or_else(
        || {
            command
                .iter()
                .take_while(|arg| !arg.starts_with('-'))
                .take(2)
                .cloned()
                .collect::<Vec<_>>()
                .join(".")
        },
        |(entry, _)| entry.name.to_owned(),
    );
    let mut fault = FaultContext {
        verb: verb
            .chars()
            .map(|c| if c.is_control() { '\u{fffd}' } else { c })
            .collect(),
        idempotency_key: None,
        diagnostic_path: String::new(),
    };
    let answer = panic::catch_unwind(AssertUnwindSafe(|| {
        if let Some((param, reason)) = process_error.as_ref() {
            let verb_name = if fault.verb.is_empty() {
                "frob"
            } else {
                fault.verb.as_str()
            };
            return argument_refusal(verb_name, param, reason);
        }
        run(
            entry,
            &command,
            &mut fault,
            session,
            registries_root,
            help,
            no_daemon,
            json,
            &mut stdout,
        )
    }));
    let exit = match answer {
        Ok(Ok(answer)) if help && !json && answer.exit().code() == 0 => {
            if let Some((entry, _)) = entry {
                render_help(&mut stdout, entry, &answer)
            } else {
                render(&mut stdout, json, explain_level, &answer)
            }
        }
        Ok(Ok(answer)) => render(&mut stdout, json, explain_level, &answer),
        _ => fault_response(&mut stdout, json, &fault),
    };
    ExitCode::from(exit.unwrap_or(9))
}

// Only a process invocation may open an argument file. Registry examples,
// proposed next actions and MCP tool calls never resolve CLI-local paths.
fn request_args(
    entry: &VerbEntry,
    schema: &Tree,
    tokens: &[String],
) -> Result<Tree, Box<RefusalFields>> {
    fn invalid(flag: &str, reason: &str) -> Box<RefusalFields> {
        Box::new(operator::argument_fields(flag, reason))
    }
    let mut document = None;
    let mut other = Vec::new();
    let mut args = tokens.iter().peekable();
    while let Some(token) = args.next() {
        if token == "--" {
            other.push(token.clone());
            other.extend(args.cloned());
            break;
        }
        let (name, value) = token
            .split_once('=')
            .map_or((token.as_str(), None), |(k, v)| (k, Some(v)));
        if !matches!(name, "--args" | "--args-file") {
            other.push(token.clone());
            continue;
        }
        if document.is_some() {
            return Err(invalid("args", "Supply only one argument document."));
        }
        let raw = value
            .or_else(|| args.next_if(|x| !x.starts_with("--")).map(String::as_str))
            .filter(|v| !v.is_empty())
            .ok_or_else(|| invalid(name, "Missing argument document."))?;
        let mut bytes = Vec::new();
        let input = if name == "--args-file" {
            let unreadable = || invalid("args_file", "Expected a readable regular file.");
            if !fs::metadata(raw).is_ok_and(|meta| meta.is_file()) {
                return Err(unreadable());
            }
            let file = fs::File::open(raw).map_err(|_| unreadable())?;
            file.take(MAX_ARGUMENT_BYTES as u64 + 1)
                .read_to_end(&mut bytes)
                .map_err(|_| unreadable())?;
            bytes.as_slice()
        } else {
            raw.as_bytes()
        };
        document = Some(argument_document(input)?);
    }
    let parsed =
        grammar::parse(entry, schema, &other).map_err(|(k, reason)| invalid(&k, reason))?;
    let Some(mut entries) = document else {
        return Ok(parsed);
    };
    let Tree::Obj(flags) = parsed else {
        return Err(invalid("args", "Expected named flags."));
    };
    for (key, value) in flags {
        if entries.iter().any(|(k, _)| *k == key) {
            return Err(invalid(
                &key,
                "An argument is present in both the document and command line.",
            ));
        }
        entries.push((key, value));
    }
    Ok(Tree::Obj(entries))
}

#[allow(clippy::too_many_arguments)]
fn run(
    located: Option<(&VerbEntry, usize)>,
    command: &[String],
    fault: &mut FaultContext,
    session: Option<String>,
    registries_root: Option<PathBuf>,
    help: bool,
    no_daemon: bool,
    json: bool,
    out: &mut impl Write,
) -> Result<WireEnvelope, Error> {
    let registry = embedded_registry()?;
    let mut schemas = std::collections::BTreeMap::new();
    let mut request = Request::new(&fault.verb, Tree::Obj(vec![])).with_session(session);
    if let Some((entry, count)) = located {
        let raw = lookup_input_schema(entry.name).ok_or("missing input schema")?;
        if help {
            let answer = operator::help(entry, registry).map_err(|_| "help generation failed")?;
            return Ok(WireEnvelope::from_envelope(&answer, registry)?);
        }
        let doc = Tree::parse(raw.as_bytes()).map_err(|_| "invalid input schema")?;
        request.args = match request_args(entry, &doc, &command[count..]) {
            Ok(args) => args,
            Err(fields) => {
                return Ok(WireEnvelope::from_envelope(
                    &Envelope::from_code(entry.name, "FROB-REF-802", *fields, Cost::ZERO)?,
                    registry,
                )?);
            }
        };
        let string = |key| {
            request
                .args
                .get(key)
                .and_then(Tree::as_str)
                .map(str::to_owned)
        };
        fault.idempotency_key = string("idempotency_key");
        request.common = CommonArgs {
            idempotency_key: fault.idempotency_key.clone(),
            budget: request.args.get("budget").cloned(),
            sync_wait_ms: request.args.get("sync_wait_ms").and_then(Tree::as_int53),
            estimate_only: request
                .args
                .get("estimate_only")
                .and_then(Tree::as_bool)
                .unwrap_or(false),
            on_cancel: match string("on_cancel").as_deref() {
                Some("cancel_job") => OnCancel::Cancel,
                _ => OnCancel::Leave,
            },
            envelope_scope: string("envelope_scope"),
        };
        let merged = entry.input_schema_with_common_fields_json(raw)?;
        schemas.insert(
            entry.name.to_owned(),
            InputSchema::compile_for(entry, &merged, registry)?,
        );
    }
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());
    if let Err(answer) = pipeline.validate_request(&request)? {
        return Ok(answer);
    }
    let cx = DispatchCx::new();
    let mut stream = if !no_daemon && env::var("FROB_DISPATCH").as_deref() == Ok("socket") {
        let path =
            env::var_os("FROB_SOCKET").ok_or("FROB_SOCKET is required for socket dispatch")?;
        Socket::new(DaemonClient::new(path, registry.clone())?).submit(&cx, &request)?
    } else {
        InProcess::new(pipeline, handler_table())
            .with_registries_root(registries_root)
            .with_local_ledger(
                cfg!(feature = "referee")
                    && matches!(request.verb.as_str(), "sim.run" | "eval.run"),
            )
            .submit(&cx, &request)?
    };
    while let Some(frame) = stream.next_frame(&cx)? {
        match frame {
            Frame::Envelope(answer) => return Ok(answer),
            Frame::Progress(progress) if json => {
                let event = Tree::Obj(vec![
                    (
                        "schema".into(),
                        Tree::Str(frob_verbs::envelope::PROGRESS_SCHEMA_ID.into()),
                    ),
                    ("job".into(), Tree::Str(progress.job)),
                    ("state".into(), Tree::Str(progress.state)),
                    (
                        "done".into(),
                        Tree::Num(progress.progress.done().to_string()),
                    ),
                    (
                        "total".into(),
                        Tree::Num(progress.progress.total().to_string()),
                    ),
                    ("unit".into(), Tree::Str(progress.progress.unit().into())),
                ]);
                writeln!(out, "{}", event.to_canonical()?.as_str())?;
                out.flush()?;
            }
            Frame::Progress(_) => {}
        }
    }
    Err("dispatch omitted its terminal envelope".into())
}

const MAX_SESSION_TOKEN_BYTES: usize = 4096;

fn read_session_token_file(path: &str) -> Result<String, String> {
    if path.is_empty() {
        return Err("--session-token-file path cannot be empty".to_owned());
    }
    let meta = fs::metadata(path)
        .map_err(|err| format!("failed to read --session-token-file `{path}`: {err}"))?;
    if !meta.is_file() {
        return Err(format!(
            "--session-token-file `{path}` must be a regular file"
        ));
    }
    let file = fs::File::open(path)
        .map_err(|err| format!("failed to read --session-token-file `{path}`: {err}"))?;
    let mut buf = Vec::new();
    file.take(MAX_SESSION_TOKEN_BYTES as u64 + 1)
        .read_to_end(&mut buf)
        .map_err(|err| format!("failed to read --session-token-file `{path}`: {err}"))?;
    if buf.len() > MAX_SESSION_TOKEN_BYTES {
        return Err(format!(
            "--session-token-file `{path}` exceeds {MAX_SESSION_TOKEN_BYTES} bytes"
        ));
    }
    let raw = String::from_utf8(buf)
        .map_err(|err| format!("--session-token-file `{path}` is not valid UTF-8: {err}"))?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(format!("--session-token-file `{path}` is empty"));
    }
    Ok(trimmed.to_owned())
}

fn argument_refusal(verb: &str, parameter: &str, reason: &str) -> Result<WireEnvelope, Error> {
    Ok(WireEnvelope::from_envelope(
        &Envelope::from_code(
            verb,
            "FROB-REF-802",
            operator::argument_fields(parameter, reason),
            Cost::ZERO,
        )?,
        embedded_registry()?,
    )?)
}

fn fault_response(out: &mut impl Write, json: bool, fault: &FaultContext) -> Result<u8, Error> {
    let envelope = Envelope::internal_fault(fault, Cost::ZERO);
    if json {
        writeln!(out, "{}", envelope.to_canonical()?.as_str())?;
    } else if let Some(refusal) = envelope.refusal() {
        writeln!(out, "{} {}", refusal.code(), refusal.fields().message)?;
    }
    Ok(envelope.exit().code())
}

fn render(
    out: &mut impl Write,
    json: bool,
    explain_level: Option<ExplainLevel>,
    answer: &WireEnvelope,
) -> Result<u8, Error> {
    if json {
        writeln!(out, "{}", answer.as_str())?;
    } else if let Some(level) = explain_level {
        let card = GalaxyBrainCard::from_wire_envelope(answer);
        let rendered = card
            .render(level)
            .map_err(|err| format!("galaxy-brain render failed: {err:?}"))?;
        writeln!(out, "{rendered}")?;
    } else if let Some(refusal) = answer.tree().get("refusal") {
        writeln!(
            out,
            "{} {}",
            answer.refusal_code().unwrap_or_default(),
            refusal
                .get("message")
                .and_then(Tree::as_str)
                .unwrap_or_default()
        )?;
    } else if let Some(result) = answer
        .tree()
        .get("result")
        .or_else(|| answer.tree().get("job"))
    {
        match preanalysis_lines(result) {
            Some(lines) => writeln!(out, "{}", lines.join("\n"))?,
            None => writeln!(out, "{}", result.to_canonical()?.as_str())?,
        }
    }
    if !json && let Some(line) = answer.tree().get("result").and_then(ground_friction_notice) {
        writeln!(out, "{line}")?;
    }
    Ok(answer.exit().code())
}

/// Only the human views gain a notice. The wire envelope already carries both numbers.
fn ground_friction_notice(result: &Tree) -> Option<String> {
    let ground = result.get("scene")?.get("ground")?;
    let asked = ground.get("friction")?.as_f64()?;
    let solved = ground.get("solved_friction")?;
    let least = solved.get("least")?.as_f64()?;
    let most = solved.get("most")?.as_f64()?;
    let source = ground.get("decided_by")?.as_str()?;
    let actual = if least.to_bits() != most.to_bits() {
        format!("{least} to {most}")
    } else if least.to_bits() != asked.to_bits() {
        least.to_string()
    } else {
        return None;
    };
    Some(format!(
        "Requested floor friction {asked}. Contacts used {actual} ({source})."
    ))
}

fn render_help(
    out: &mut impl Write,
    entry: &VerbEntry,
    answer: &WireEnvelope,
) -> Result<u8, Error> {
    writeln!(out, "frob {}", entry.cli_path().join(" "))?;
    writeln!(out, "{}", entry.purpose)?;
    let result = answer.tree().get("result").ok_or("help result missing")?;
    let common = entry.common_properties();
    if let Some(properties) = result
        .get("input_schema")
        .and_then(|schema| schema.get("properties"))
        .and_then(Tree::as_object)
    {
        for (name, property) in properties {
            let flag = common
                .iter()
                .find(|common| name == common.name)
                .map_or_else(
                    || format!("--{}", name.replace('_', "-")),
                    |common| common.cli_flag.to_owned(),
                );
            writeln!(
                out,
                "  {flag}  {}",
                property
                    .get("description")
                    .and_then(Tree::as_str)
                    .unwrap_or_default()
            )?;
        }
    }
    for refusal in result
        .get("refusals")
        .and_then(Tree::as_array)
        .unwrap_or_default()
    {
        let field = |key| refusal.get(key).and_then(Tree::as_str).unwrap_or_default();
        writeln!(out, "  {}  {}", field("code"), field("meaning"))?;
    }
    for example in entry.examples {
        writeln!(out, "  {example}")?;
    }
    Ok(answer.exit().code())
}

#[cfg(test)]
mod tests {
    use super::{MAX_SESSION_TOKEN_BYTES, Tree, ground_friction_notice, read_session_token_file};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    #[test]
    fn human_floor_notice_distinguishes_an_override_a_range_and_no_contacts() {
        let notice = |solved: &str, source: &str| {
            let raw = format!(
                r#"{{"scene":{{"ground":{{"friction":0.8,"solved_friction":{solved},"decided_by":{source}}}}}}}"#
            );
            ground_friction_notice(&Tree::parse(raw.as_bytes()).unwrap())
        };
        assert_eq!(notice("null", "null"), None);
        assert_eq!(notice(r#"{"least":0.8,"most":0.8}"#, r#""floor""#), None);
        assert_eq!(
            notice(r#"{"least":0.5,"most":0.5}"#, r#""robot""#).as_deref(),
            Some("Requested floor friction 0.8. Contacts used 0.5 (robot).")
        );
        assert_eq!(
            notice(r#"{"least":0.8,"most":1}"#, r#""both""#).as_deref(),
            Some("Requested floor friction 0.8. Contacts used 0.8 to 1 (both).")
        );
    }

    #[test]
    fn session_token_file_bounds_size_and_rejects_directories() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir =
            std::env::temp_dir().join(format!("frob_cli_tok_test_{}_{nanos}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp dir");

        let dir_err = read_session_token_file(dir.to_str().expect("utf8 path"))
            .expect_err("directory must be rejected");
        assert!(
            dir_err.contains("regular file"),
            "unexpected err: {dir_err}"
        );

        let ok_path = dir.join("ok.tok");
        fs::write(&ok_path, "  tok-123  \n").expect("write ok token");
        assert_eq!(
            read_session_token_file(ok_path.to_str().expect("utf8 path")).expect("valid token"),
            "tok-123"
        );

        let big_path = dir.join("big.tok");
        fs::write(&big_path, vec![b'a'; MAX_SESSION_TOKEN_BYTES + 1]).expect("write big token");
        let big_err = read_session_token_file(big_path.to_str().expect("utf8 path"))
            .expect_err("oversized token file must be rejected");
        assert!(
            big_err.contains(&MAX_SESSION_TOKEN_BYTES.to_string()),
            "unexpected err: {big_err}"
        );
    }
}
