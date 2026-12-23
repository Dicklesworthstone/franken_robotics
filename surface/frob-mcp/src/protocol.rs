#![forbid(unsafe_code)]

//! Pure-Rust MCP JSON-RPC 2.0 protocol handler wired directly to `frob_verbs::dispatch::InProcess`
//! (`BD-023`, `NJL-02`, `NJL-06`, §32).
//!
//! Serves `initialize`, `notifications/initialized`, `ping`, `tools/list`, `tools/call`,
//! `resources/list`, and `resources/read` (`frob://docs/clusters`) over stdio and loopback HTTP
//! using only `frob_core::canon` and `frob_verbs::envelope::Tree` (zero `serde_json`, zero
//! `unsafe`, zero stdout/stderr printing, zero bare `f64` in public signatures).

use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::time::Duration;

use frob_mcp::clusters::{all_clusters, validate_clusters};
use frob_verbs::dispatch::{
    CommonArgs, Dispatch, DispatchCx, Frame, InProcess, InputSchema, OnCancel, Pipeline, Request,
    WireEnvelope,
};
use frob_verbs::envelope::{Tree, embedded_registry, specialized_document};
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{
    VERBS, VerbEntry, lookup, lookup_input_schema, lookup_schema, lookup_tool, tool_name,
};

/// Server configuration for stdio and loopback HTTP MCP transports.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ServerConfig {
    /// Optional cluster filter (`None` or `"all"` serves every registered cluster).
    pub cluster_filter: Option<String>,
    /// Optional bearer token required on HTTP requests (`FROB_SESSION_TOKEN`).
    pub bearer_token: Option<String>,
    /// Whether `tools/list` also advertises the MCP-only `verb_invoke` compatibility tool.
    pub advertise_verb_invoke: bool,
}

/// Process a single raw JSON-RPC 2.0 request line.
///
/// Returns `Ok(None)` for valid JSON-RPC notifications (messages without an `id`),
/// or `Ok(Some(canonical_json))` for every request requiring a response.
pub fn handle_json_rpc_line(raw: &str, cfg: &ServerConfig) -> Result<Option<String>, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let req = match Tree::parse(trimmed.as_bytes()) {
        Ok(t) => t,
        Err(e) => {
            return Ok(Some(encode_error(
                &Tree::Null,
                -32700,
                &format!("Parse error: {}", e.message),
            )?));
        }
    };

    let id = req.get("id").cloned();
    let Some(method) = req.get("method").and_then(Tree::as_str) else {
        return Ok(Some(encode_error(
            id.as_ref().unwrap_or(&Tree::Null),
            -32600,
            "Invalid Request: missing string `method`",
        )?));
    };

    // Notifications carry no `id` and receive no JSON-RPC response.
    if id.is_none() || method.starts_with("notifications/") {
        return Ok(None);
    }
    let req_id = id.unwrap_or(Tree::Null);
    let params = match req.get("params") {
        None => Tree::Obj(vec![]),
        Some(obj @ Tree::Obj(_)) => obj.clone(),
        Some(_) => {
            return Ok(Some(encode_error(
                &req_id,
                -32602,
                "Invalid params: `params` must be a JSON object",
            )?));
        }
    };

    let response = match method {
        "initialize" => handle_initialize(&req_id, &params)?,
        "ping" => encode_result(&req_id, Tree::Obj(vec![]))?,
        "tools/list" => handle_tools_list(&req_id, &params, cfg)?,
        "tools/call" => handle_tools_call(&req_id, &params, cfg)?,
        "resources/list" => handle_resources_list(&req_id)?,
        "resources/read" => handle_resources_read(&req_id, &params)?,
        other => encode_error(&req_id, -32601, &format!("Method not found: {other}"))?,
    };
    Ok(Some(response))
}

/// Run the newline-delimited JSON-RPC 2.0 loop over any buffered reader/writer (stdio).
pub fn serve_stdio<R: BufRead, W: Write>(
    mut reader: R,
    mut writer: W,
    cfg: &ServerConfig,
) -> Result<(), String> {
    let mut line = String::new();
    loop {
        line.clear();
        let n = reader
            .read_line(&mut line)
            .map_err(|e| format!("stdio read error: {e}"))?;
        if n == 0 {
            break;
        }
        if let Some(reply) = handle_json_rpc_line(&line, cfg)? {
            writeln!(writer, "{reply}").map_err(|e| format!("stdio write error: {e}"))?;
            writer
                .flush()
                .map_err(|e| format!("stdio flush error: {e}"))?;
        }
    }
    Ok(())
}

const MAX_HTTP_HEADER_BYTES: usize = 64 * 1024;
const MAX_HTTP_HEADERS: usize = 128;
const MAX_HTTP_BODY_BYTES: usize = 4 * 1024 * 1024;
const HTTP_IO_TIMEOUT: Duration = Duration::from_secs(30);

enum BoundedLineError {
    TooLong,
    InvalidUtf8,
    Io(io::Error),
}

enum ContentLengthError {
    InvalidSyntax,
    TooLarge,
}

fn read_bounded_line<R: BufRead>(
    reader: &mut R,
    max_bytes: usize,
) -> Result<Option<String>, BoundedLineError> {
    let mut buf = Vec::new();
    let limit = u64::try_from(max_bytes.saturating_add(1)).unwrap_or(u64::MAX);
    let n = reader
        .by_ref()
        .take(limit)
        .read_until(b'\n', &mut buf)
        .map_err(BoundedLineError::Io)?;
    if n == 0 {
        return Ok(None);
    }
    if buf.len() > max_bytes {
        return Err(BoundedLineError::TooLong);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| BoundedLineError::InvalidUtf8)
}

fn parse_content_length(val: &str) -> Result<usize, ContentLengthError> {
    if val.is_empty() || !val.bytes().all(|b| b.is_ascii_digit()) {
        return Err(ContentLengthError::InvalidSyntax);
    }
    match val.parse::<usize>() {
        Ok(n) if n <= MAX_HTTP_BODY_BYTES => Ok(n),
        _ => Err(ContentLengthError::TooLarge),
    }
}

/// Serve loopback HTTP `POST /mcp` requests until the listener fails or `max_requests` is reached.
pub fn serve_http(
    listener: TcpListener,
    cfg: &ServerConfig,
    max_requests: Option<usize>,
) -> Result<(), String> {
    if max_requests == Some(0) {
        return Ok(());
    }
    for (served, incoming) in listener.incoming().enumerate() {
        let mut stream = incoming.map_err(|e| format!("http accept error: {e}"))?;
        let _ = stream.set_read_timeout(Some(HTTP_IO_TIMEOUT));
        let _ = stream.set_write_timeout(Some(HTTP_IO_TIMEOUT));
        // Isolate per-connection I/O errors (abrupt client disconnects, truncated bodies,
        // timeouts) so one bad client never terminates the HTTP listener.
        let _ = handle_http_connection(&mut stream, cfg);
        if max_requests.is_some_and(|limit| served.saturating_add(1) >= limit) {
            break;
        }
    }
    Ok(())
}

fn handle_http_connection(stream: &mut TcpStream, cfg: &ServerConfig) -> Result<(), String> {
    let mut reader = BufReader::new(
        stream
            .try_clone()
            .map_err(|e| format!("clone tcp stream: {e}"))?,
    );
    let req_line = match read_bounded_line(&mut reader, MAX_HTTP_HEADER_BYTES) {
        Ok(Some(line)) => line,
        Ok(None) => return Ok(()),
        Err(BoundedLineError::TooLong) => {
            return write_http_response(
                stream,
                431,
                "Request Header Fields Too Large",
                r#"{"error":"request_line_too_long"}"#,
            );
        }
        Err(BoundedLineError::InvalidUtf8) => {
            return write_http_response(
                stream,
                400,
                "Bad Request",
                r#"{"error":"invalid_request_line"}"#,
            );
        }
        Err(BoundedLineError::Io(e)) => return Err(format!("read http request line: {e}")),
    };
    let parts: Vec<&str> = req_line.split_whitespace().collect();
    if parts.len() < 2 {
        return write_http_response(
            stream,
            400,
            "Bad Request",
            r#"{"error":"malformed_request_line"}"#,
        );
    }
    let method = parts[0];
    let path = parts[1];

    let mut content_length: Option<usize> = None;
    let mut has_transfer_encoding = false;
    let mut auth_header: Option<String> = None;
    let mut total_header_bytes = req_line.len();
    for header_idx in 0..=MAX_HTTP_HEADERS {
        let remaining = MAX_HTTP_HEADER_BYTES.saturating_sub(total_header_bytes);
        let header_line = match read_bounded_line(&mut reader, remaining) {
            Ok(Some(line)) => line,
            Ok(None) => break,
            Err(BoundedLineError::TooLong) => {
                return write_http_response(
                    stream,
                    431,
                    "Request Header Fields Too Large",
                    r#"{"error":"header_fields_too_large"}"#,
                );
            }
            Err(BoundedLineError::InvalidUtf8) => {
                return write_http_response(
                    stream,
                    400,
                    "Bad Request",
                    r#"{"error":"invalid_header_utf8"}"#,
                );
            }
            Err(BoundedLineError::Io(e)) => return Err(format!("read http header: {e}")),
        };
        if header_line == "\r\n" || header_line == "\n" {
            break;
        }
        if header_idx == MAX_HTTP_HEADERS {
            return write_http_response(
                stream,
                431,
                "Request Header Fields Too Large",
                r#"{"error":"too_many_headers"}"#,
            );
        }
        total_header_bytes = total_header_bytes.saturating_add(header_line.len());
        let Some((k, v)) = header_line.split_once(':') else {
            return write_http_response(
                stream,
                400,
                "Bad Request",
                r#"{"error":"malformed_header"}"#,
            );
        };
        let key = k.trim().to_ascii_lowercase();
        let val = v.trim();
        if key == "content-length" {
            let parsed = match parse_content_length(val) {
                Ok(n) => n,
                Err(ContentLengthError::InvalidSyntax) => {
                    return write_http_response(
                        stream,
                        400,
                        "Bad Request",
                        r#"{"error":"invalid_content_length"}"#,
                    );
                }
                Err(ContentLengthError::TooLarge) => {
                    return write_http_response(
                        stream,
                        413,
                        "Payload Too Large",
                        r#"{"error":"payload_too_large"}"#,
                    );
                }
            };
            if let Some(prev) = content_length
                && prev != parsed
            {
                return write_http_response(
                    stream,
                    400,
                    "Bad Request",
                    r#"{"error":"conflicting_content_length"}"#,
                );
            }
            content_length = Some(parsed);
        } else if key == "transfer-encoding" {
            has_transfer_encoding = true;
        } else if key == "authorization" {
            if auth_header.is_some() {
                return write_http_response(
                    stream,
                    400,
                    "Bad Request",
                    r#"{"error":"duplicate_authorization"}"#,
                );
            }
            auth_header = Some(val.to_owned());
        }
    }

    if has_transfer_encoding {
        if content_length.is_some() {
            return write_http_response(
                stream,
                400,
                "Bad Request",
                r#"{"error":"conflicting_framing"}"#,
            );
        }
        return write_http_response(
            stream,
            501,
            "Not Implemented",
            r#"{"error":"transfer_encoding_not_supported"}"#,
        );
    }

    if method != "POST" || (path != "/mcp" && path != "/") {
        return write_http_response(
            stream,
            404,
            "Not Found",
            r#"{"error":"not_found","path":"expected POST /mcp"}"#,
        );
    }

    if let Some(ref expected_tok) = cfg.bearer_token {
        let expected_hdr = format!("Bearer {expected_tok}");
        let authorized = auth_header
            .as_deref()
            .is_some_and(|got| constant_time_eq(got.as_bytes(), expected_hdr.as_bytes()));
        if !authorized {
            return write_http_response(
                stream,
                401,
                "Unauthorized",
                r#"{"error":"unauthorized","detail":"missing or invalid bearer token"}"#,
            );
        }
    }

    let Some(body_len) = content_length else {
        return write_http_response(
            stream,
            411,
            "Length Required",
            r#"{"error":"missing_content_length"}"#,
        );
    };
    let mut body = vec![0u8; body_len];
    if let Err(err) = reader.read_exact(&mut body) {
        if err.kind() == io::ErrorKind::UnexpectedEof {
            let _ =
                write_http_response(stream, 400, "Bad Request", r#"{"error":"truncated_body"}"#);
            return Ok(());
        }
        return Err(format!("read http body: {err}"));
    }
    let body_str = match std::str::from_utf8(&body) {
        Ok(s) => s,
        Err(_) => {
            return write_http_response(stream, 400, "Bad Request", r#"{"error":"invalid_utf8"}"#);
        }
    };

    match handle_json_rpc_line(body_str, cfg) {
        Ok(Some(reply)) => write_http_response(stream, 200, "OK", &reply),
        Ok(None) => write_http_response(stream, 202, "Accepted", "{}"),
        Err(_) => write_http_response(
            stream,
            500,
            "Internal Server Error",
            r#"{"error":"internal_rpc_error"}"#,
        ),
    }
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= usize::from(x ^ y);
    }
    diff == 0
}

fn write_http_response(
    stream: &mut TcpStream,
    status: u16,
    reason: &str,
    body: &str,
) -> Result<(), String> {
    let raw = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    stream
        .write_all(raw.as_bytes())
        .map_err(|e| format!("write http response: {e}"))?;
    stream
        .flush()
        .map_err(|e| format!("flush http response: {e}"))
}

fn handle_initialize(req_id: &Tree, params: &Tree) -> Result<String, String> {
    let client_ver = params
        .get("protocolVersion")
        .and_then(Tree::as_str)
        .unwrap_or("2024-11-05");
    let negotiated = match client_ver {
        "2026-07-28" | "2025-03-26" | "2024-11-05" => client_ver,
        _ => "2024-11-05",
    };
    let result = obj(vec![
        ("protocolVersion", Tree::Str(negotiated.to_owned())),
        (
            "capabilities",
            obj(vec![
                ("tools", obj(vec![("listChanged", Tree::Bool(false))])),
                ("resources", obj(vec![("listChanged", Tree::Bool(false))])),
            ]),
        ),
        (
            "serverInfo",
            obj(vec![
                ("name", Tree::Str("frob-mcp".into())),
                ("version", Tree::Str(env!("CARGO_PKG_VERSION").into())),
            ]),
        ),
    ]);
    encode_result(req_id, result)
}

fn handle_tools_list(req_id: &Tree, params: &Tree, cfg: &ServerConfig) -> Result<String, String> {
    // Validate static <=7-tool cluster definitions against `frob_verbs::registry::VERBS`.
    let clusters = all_clusters();
    if let Err(err) = validate_clusters(&clusters) {
        return encode_error(
            req_id,
            -32603,
            &format!("MCP cluster validation failed: {err}"),
        );
    }

    let registry = embedded_registry().map_err(|e| format!("embedded refusal registry: {e}"))?;

    let include_tags: BTreeSet<String> = match params.get("includeTags") {
        None => BTreeSet::new(),
        Some(Tree::Arr(arr)) => {
            let mut tags = BTreeSet::new();
            for item in arr {
                let Some(s) = item.as_str() else {
                    return encode_error(
                        req_id,
                        -32602,
                        "Invalid params: `includeTags` elements must be strings",
                    );
                };
                tags.insert(s.to_owned());
            }
            tags
        }
        Some(_) => {
            return encode_error(
                req_id,
                -32602,
                "Invalid params: `includeTags` must be an array of strings",
            );
        }
    };

    let cluster_filter = cfg
        .cluster_filter
        .as_deref()
        .filter(|c| !c.is_empty() && *c != "all");
    let matched_bounded_cluster: Option<BTreeSet<&str>> = cluster_filter.and_then(|cf| {
        clusters
            .iter()
            .find(|c| c.name.as_ref() == cf)
            .map(|c| c.verbs.iter().copied().collect())
    });

    let mut tools = Vec::new();
    for entry in &VERBS {
        if let Some(ref verb_set) = matched_bounded_cluster {
            if !verb_set.contains(entry.name) {
                continue;
            }
        } else if let Some(cf) = cluster_filter
            && entry.cluster != cf
            && !entry.task_clusters.contains(&cf)
        {
            continue;
        }
        let tags = entry.tags();
        if !include_tags.is_empty() && !tags.iter().any(|t| include_tags.contains(t)) {
            continue;
        }
        tools.push(build_tool_descriptor(entry, registry)?);
    }

    if cfg.advertise_verb_invoke && include_tags.is_empty() {
        tools.push(build_verb_invoke_descriptor());
    }

    encode_result(req_id, obj(vec![("tools", Tree::Arr(tools))]))
}

fn build_tool_descriptor(
    entry: &VerbEntry,
    registry: &frob_core::registry::refusals::RefusalRegistry,
) -> Result<Tree, String> {
    let raw_in = lookup_input_schema(entry.name)
        .ok_or_else(|| format!("missing embedded input schema for `{}`", entry.name))?;
    let merged_in = entry
        .input_schema_with_common_fields_json(raw_in)
        .map_err(|e| format!("derive input schema for `{}`: {e}", entry.name))?;
    let input_schema = Tree::parse(merged_in.as_bytes())
        .map_err(|e| format!("parse input schema: {}", e.message))?;

    let raw_out = lookup_schema(entry.output_schema.as_str())
        .ok_or_else(|| format!("missing embedded output schema for `{}`", entry.name))?;
    let out_tree = Tree::parse(raw_out.as_bytes())
        .map_err(|e| format!("parse output schema: {}", e.message))?;
    let output_schema = specialized_document(entry, out_tree)
        .map_err(|e| format!("specialize output schema for `{}`: {e}", entry.name))?;

    let desc = entry.short_doc_with(raw_in, registry);
    let tags = entry.tags();
    let ann = entry.annotations();
    let refusals: Vec<Tree> = entry
        .all_refusals_with(raw_in, registry)
        .into_iter()
        .map(|r| Tree::Str(r.code_str()))
        .collect();

    Ok(obj(vec![
        ("name", Tree::Str(tool_name(entry.name))),
        ("description", Tree::Str(desc)),
        ("inputSchema", input_schema),
        ("outputSchema", output_schema),
        ("tags", Tree::Arr(tags.into_iter().map(Tree::Str).collect())),
        (
            "annotations",
            obj(vec![
                ("readOnlyHint", Tree::Bool(ann.read_only)),
                ("idempotentHint", Tree::Bool(ann.idempotent)),
                ("destructiveHint", Tree::Bool(ann.destructive)),
                ("openWorldHint", Tree::Bool(ann.open_world_hint)),
            ]),
        ),
        ("x-frob-refusals", Tree::Arr(refusals)),
    ]))
}

fn build_verb_invoke_descriptor() -> Tree {
    obj(vec![
        ("name", Tree::Str("verb_invoke".into())),
        (
            "description",
            Tree::Str(
                "Compatibility tool for MCP clients that do not re-list focused clusters; invokes any registered verb by exact registry name and JSON arguments."
                    .into(),
            ),
        ),
        (
            "inputSchema",
            obj(vec![
                ("type", Tree::Str("object".into())),
                ("additionalProperties", Tree::Bool(false)),
                (
                    "properties",
                    obj(vec![
                        (
                            "verb",
                            obj(vec![
                                ("type", Tree::Str("string".into())),
                                ("minLength", Tree::Num("1".into())),
                            ]),
                        ),
                        ("arguments", obj(vec![("type", Tree::Str("object".into()))])),
                    ]),
                ),
                (
                    "required",
                    Tree::Arr(vec![Tree::Str("verb".into())]),
                ),
            ]),
        ),
        (
            "annotations",
            obj(vec![
                ("readOnlyHint", Tree::Bool(false)),
                ("idempotentHint", Tree::Bool(false)),
                ("destructiveHint", Tree::Bool(false)),
                ("openWorldHint", Tree::Bool(false)),
            ]),
        ),
    ])
}

fn handle_tools_call(req_id: &Tree, params: &Tree, cfg: &ServerConfig) -> Result<String, String> {
    let Some(tool_raw) = params.get("name").and_then(Tree::as_str) else {
        return encode_error(req_id, -32602, "Invalid params: missing string `name`");
    };
    let raw_args = match params.get("arguments") {
        None => Tree::Obj(vec![]),
        Some(obj @ Tree::Obj(_)) => obj.clone(),
        Some(_) => {
            return encode_error(
                req_id,
                -32602,
                "Invalid params: `arguments` must be a JSON object",
            );
        }
    };

    // Support the declared `verb_invoke {verb, arguments}` compatibility wrapper.
    let (entry, call_args) = if tool_raw == "verb_invoke" {
        if let Some(entries) = raw_args.as_object() {
            for (k, _) in entries {
                if k != "verb" && k != "arguments" {
                    return encode_error(
                        req_id,
                        -32602,
                        &format!("Invalid params: unexpected `verb_invoke` field `{k}`"),
                    );
                }
            }
        }
        let Some(vname) = raw_args.get("verb").and_then(Tree::as_str) else {
            return encode_error(
                req_id,
                -32602,
                "Invalid params: `verb_invoke` requires string `arguments.verb`",
            );
        };
        let Some(found) = lookup(vname).or_else(|| lookup_tool(vname)) else {
            return encode_error(req_id, -32602, &format!("Unknown tool: {vname}"));
        };
        let inner = match raw_args.get("arguments") {
            None => Tree::Obj(vec![]),
            Some(obj @ Tree::Obj(_)) => obj.clone(),
            Some(_) => {
                return encode_error(
                    req_id,
                    -32602,
                    "Invalid params: `verb_invoke` field `arguments` must be a JSON object",
                );
            }
        };
        (found, inner)
    } else {
        // Unknown tool: exact JSON-RPC -32602 ("Unknown tool") per NJL-02 exemption `unknown-verb`.
        let Some(found) = lookup_tool(tool_raw) else {
            return encode_error(req_id, -32602, &format!("Unknown tool: {tool_raw}"));
        };
        (found, raw_args)
    };

    let wire_env =
        dispatch_verb_in_process_with_session(entry, call_args, cfg.bearer_token.as_deref())?;
    let env_json = wire_env.as_str().to_owned();
    let exit_code = wire_env.exit().code();
    let is_error = !matches!(exit_code, 0 | 2 | 8);

    let result = obj(vec![
        (
            "content",
            Tree::Arr(vec![obj(vec![
                ("type", Tree::Str("text".into())),
                ("text", Tree::Str(env_json)),
            ])]),
        ),
        ("isError", Tree::Bool(is_error)),
        ("structuredContent", wire_env.tree().clone()),
    ]);
    encode_result(req_id, result)
}

/// Dispatch `entry` live through `frob_verbs::dispatch::InProcess` (`handler_table()`),
/// matching `crates/frob-cli/src/main.rs` validation and execution path.
#[allow(dead_code)]
pub fn dispatch_verb_in_process(entry: &VerbEntry, args: Tree) -> Result<WireEnvelope, String> {
    dispatch_verb_in_process_with_session(entry, args, None)
}

fn dispatch_verb_in_process_with_session(
    entry: &VerbEntry,
    args: Tree,
    fallback_session: Option<&str>,
) -> Result<WireEnvelope, String> {
    let registry = embedded_registry().map_err(|e| format!("embedded refusal registry: {e}"))?;
    let raw = lookup_input_schema(entry.name)
        .ok_or_else(|| format!("missing embedded input schema for `{}`", entry.name))?;
    let merged = entry
        .input_schema_with_common_fields_json(raw)
        .map_err(|e| format!("derive input schema for `{}`: {e}", entry.name))?;

    let mut schemas = BTreeMap::new();
    schemas.insert(
        entry.name.to_owned(),
        InputSchema::compile_for(entry, &merged, registry)
            .map_err(|e| format!("compile input schema for `{}`: {e}", entry.name))?,
    );

    let str_arg = |key: &str| args.get(key).and_then(Tree::as_str).map(str::to_owned);
    let default_mcp_wait = entry.wait.map(|w| i64::from(w.mcp_ms));
    let common = CommonArgs {
        idempotency_key: str_arg("idempotency_key"),
        budget: args.get("budget").cloned(),
        sync_wait_ms: args
            .get("sync_wait_ms")
            .and_then(Tree::as_int53)
            .or(default_mcp_wait),
        estimate_only: args
            .get("estimate_only")
            .and_then(Tree::as_bool)
            .unwrap_or(false),
        on_cancel: match str_arg("on_cancel").as_deref() {
            Some("cancel_job") => OnCancel::Cancel,
            _ => OnCancel::Leave,
        },
        envelope_scope: str_arg("envelope_scope"),
    };

    let session = env::var("FROB_SESSION")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            fallback_session
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned)
        });
    let registries_root = env::var_os("FROB_REGISTRIES_ROOT")
        .map(PathBuf::from)
        .filter(|p| p.is_dir());

    let request = Request::new(entry.name, args)
        .with_common(common)
        .with_session(session);
    let pipeline = Pipeline::new(VERBS.to_vec(), schemas, registry.clone());

    if let Err(refusal_env) = pipeline
        .validate_request(&request)
        .map_err(|e| format!("pipeline validation error: {e}"))?
    {
        return Ok(refusal_env);
    }

    let cx = DispatchCx::new();
    let mut stream = InProcess::new(pipeline, handler_table())
        .with_registries_root(registries_root)
        .with_local_ledger(
            cfg!(feature = "referee") && matches!(entry.name, "sim.run" | "eval.run"),
        )
        .submit(&cx, &request)
        .map_err(|e| format!("in-process dispatch submit error: {e}"))?;
    while let Some(frame) = stream
        .next_frame(&cx)
        .map_err(|e| format!("in-process dispatch frame error: {e}"))?
    {
        if let Frame::Envelope(env) = frame {
            return Ok(env);
        }
    }
    Err(format!(
        "in-process dispatch for `{}` omitted terminal envelope",
        entry.name
    ))
}

fn handle_resources_list(req_id: &Tree) -> Result<String, String> {
    let result = obj(vec![(
        "resources",
        Tree::Arr(vec![obj(vec![
            ("uri", Tree::Str("frob://docs/clusters".into())),
            ("name", Tree::Str("FrankenRobotics Task Clusters".into())),
            (
                "description",
                Tree::Str(
                    "Directory of bounded <=7-tool MCP task clusters generated directly from registries/verbs.toml."
                        .into(),
                ),
            ),
            ("mimeType", Tree::Str("application/json".into())),
        ])]),
    )]);
    encode_result(req_id, result)
}

fn handle_resources_read(req_id: &Tree, params: &Tree) -> Result<String, String> {
    let Some(uri) = params.get("uri").and_then(Tree::as_str) else {
        return encode_error(req_id, -32602, "Invalid params: missing string `uri`");
    };
    if uri != "frob://docs/clusters" {
        return encode_error(req_id, -32002, &format!("Resource not found: {uri}"));
    }
    let clusters = all_clusters();
    let mut rows = Vec::with_capacity(clusters.len());
    for c in &clusters {
        let tools: Vec<Tree> = c
            .verbs
            .iter()
            .map(|&v| {
                obj(vec![
                    ("verb", Tree::Str(v.to_owned())),
                    ("tool", Tree::Str(tool_name(v))),
                ])
            })
            .collect();
        rows.push(obj(vec![
            ("name", Tree::Str(c.name.as_ref().to_owned())),
            ("purpose", Tree::Str(c.purpose.as_ref().to_owned())),
            ("tool_count", Tree::Num(c.verbs.len().to_string())),
            ("tools", Tree::Arr(tools)),
        ]));
    }
    let payload = obj(vec![
        ("schema", Tree::Str("frob.docs.clusters/1".into())),
        ("max_tools_per_cluster", Tree::Num("7".into())),
        ("registered_verbs", Tree::Num(VERBS.len().to_string())),
        ("clusters", Tree::Arr(rows)),
    ]);
    let text = payload
        .to_canonical()
        .map_err(|e| format!("encode clusters doc: {e}"))?
        .as_str()
        .to_owned();
    let result = obj(vec![(
        "contents",
        Tree::Arr(vec![obj(vec![
            ("uri", Tree::Str(uri.to_owned())),
            ("mimeType", Tree::Str("application/json".into())),
            ("text", Tree::Str(text)),
        ])]),
    )]);
    encode_result(req_id, result)
}

fn encode_result(req_id: &Tree, result: Tree) -> Result<String, String> {
    let msg = obj(vec![
        ("jsonrpc", Tree::Str("2.0".into())),
        ("id", req_id.clone()),
        ("result", result),
    ]);
    msg.to_canonical()
        .map(|c| c.as_str().to_owned())
        .map_err(|e| format!("encode JSON-RPC result: {e}"))
}

fn encode_error(req_id: &Tree, code: i64, message: &str) -> Result<String, String> {
    let msg = obj(vec![
        ("jsonrpc", Tree::Str("2.0".into())),
        ("id", req_id.clone()),
        (
            "error",
            obj(vec![
                ("code", Tree::Num(code.to_string())),
                ("message", Tree::Str(message.to_owned())),
            ]),
        ),
    ]);
    msg.to_canonical()
        .map(|c| c.as_str().to_owned())
        .map_err(|e| format!("encode JSON-RPC error: {e}"))
}

fn obj(members: Vec<(&str, Tree)>) -> Tree {
    Tree::Obj(
        members
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v))
            .collect(),
    )
}
