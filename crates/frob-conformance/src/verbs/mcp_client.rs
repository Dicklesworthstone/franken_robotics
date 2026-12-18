#![deny(unsafe_code)]

//! Pure-Rust MCP JSON-RPC 2.0 client over stdio subprocess and loopback HTTP (`NJL-02`, `BD-023`).
//!
//! Validates wire-level JSON-RPC framing directly (one response per request, matching `id`,
//! full `tools/list` cursor pagination) without depending on `frob_verbs` or `serde_json`.
//! Prints nothing (rule L-7); zero `unsafe`.

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::Path;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

use crate::e2e::json::{JsonValue, obj};

use super::expect::ExpectedAnnotations;
use super::{parse_json_strict, to_canonical_json};

/// Parsed MCP tool metadata returned by `tools/list`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpToolInfo {
    pub name: String,
    pub description: String,
    pub input_schema: JsonValue,
    pub output_schema: Option<JsonValue>,
    pub tags: Vec<String>,
    pub annotations: Option<ExpectedAnnotations>,
    pub explicit_refusals: Option<Vec<u16>>,
}

/// Outcome of a `tools/call` JSON-RPC request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum McpCallOutcome {
    /// JSON-RPC protocol error (e.g. `-32602 "Unknown tool"`).
    JsonRpcError { code: i64, message: String },
    /// Normal MCP `tools/call` result carrying `isError` and the verb envelope JSON (if present).
    ToolResult {
        is_error: bool,
        envelope: Option<JsonValue>,
        raw_text: String,
    },
}

/// Wire transport for [`McpClient`].
pub enum McpTransportKind {
    Stdio {
        child: Child,
        stdin: ChildStdin,
        stdout: BufReader<ChildStdout>,
    },
    LoopbackHttp {
        host_port: String,
        path: String,
        bearer_token: Option<String>,
        timeout: Duration,
    },
}

/// Minimal, strict JSON-RPC 2.0 MCP client.
pub struct McpClient {
    transport: McpTransportKind,
    next_id: u64,
}

impl McpClient {
    /// Spawn a local `frob-mcp` binary over stdio (`--stdio --clusters all` by default).
    pub fn spawn_stdio(bin: &Path, extra_args: &[&str]) -> Result<Self, String> {
        let mut cmd = Command::new(bin);
        cmd.arg("--stdio");
        for arg in extra_args {
            cmd.arg(arg);
        }
        cmd.stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("failed to spawn MCP server `{}`: {e}", bin.display()))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "MCP server child missing stdin pipe".to_owned())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "MCP server child missing stdout pipe".to_owned())?;
        Ok(Self {
            transport: McpTransportKind::Stdio {
                child,
                stdin,
                stdout: BufReader::new(stdout),
            },
            next_id: 1,
        })
    }

    /// Connect to a loopback HTTP MCP server (`http://127.0.0.1:<port>[/mcp]`).
    pub fn connect_loopback_http(url: &str, bearer_token: Option<String>) -> Result<Self, String> {
        let stripped = url
            .strip_prefix("http://")
            .ok_or_else(|| format!("MCP URL `{url}` must start with `http://`"))?;
        let (host_port, path) = match stripped.find('/') {
            Some(idx) => (&stripped[..idx], stripped[idx..].to_owned()),
            None => (stripped, "/mcp".to_owned()),
        };
        let is_loopback = host_port.starts_with("127.0.0.1:")
            || host_port == "127.0.0.1"
            || host_port.starts_with("localhost:")
            || host_port == "localhost"
            || host_port.starts_with("[::1]:")
            || host_port == "[::1]";
        if !is_loopback {
            return Err(format!(
                "refusing non-loopback MCP HTTP URL `{url}` (only 127.0.0.1 / localhost / [::1] allowed)"
            ));
        }
        Ok(Self {
            transport: McpTransportKind::LoopbackHttp {
                host_port: host_port.to_owned(),
                path,
                bearer_token,
                timeout: Duration::from_secs(15),
            },
            next_id: 1,
        })
    }

    /// Transport label for `frob.verbs.parity/1` (`"stdio"` or `"http"`).
    #[must_use]
    pub const fn transport_name(&self) -> &'static str {
        match self.transport {
            McpTransportKind::Stdio { .. } => "stdio",
            McpTransportKind::LoopbackHttp { .. } => "http",
        }
    }

    /// Perform the MCP `initialize` handshake (followed by `notifications/initialized` on stdio).
    pub fn initialize(&mut self) -> Result<JsonValue, String> {
        let params = obj(vec![
            ("protocolVersion", JsonValue::String("2024-11-05".into())),
            ("capabilities", obj(vec![])),
            (
                "clientInfo",
                obj(vec![
                    ("name", JsonValue::String("frob-surface-diff".into())),
                    ("version", JsonValue::String("0.1.0".into())),
                ]),
            ),
        ]);
        let resp = self.request("initialize", params)?;
        if let Some(err) = resp.get("error") {
            return Err(format!("MCP initialize failed: {}", err.to_json_string()));
        }
        if matches!(self.transport, McpTransportKind::Stdio { .. }) {
            let notif = obj(vec![
                ("jsonrpc", JsonValue::String("2.0".into())),
                (
                    "method",
                    JsonValue::String("notifications/initialized".into()),
                ),
                ("params", obj(vec![])),
            ]);
            let line = to_canonical_json(&notif).map_err(|e| e.to_string())?;
            if let McpTransportKind::Stdio { ref mut stdin, .. } = self.transport {
                writeln!(stdin, "{line}")
                    .map_err(|e| format!("write notifications/initialized: {e}"))?;
                stdin
                    .flush()
                    .map_err(|e| format!("flush notifications/initialized: {e}"))?;
            }
        }
        resp.get("result")
            .cloned()
            .ok_or_else(|| "MCP initialize response missing `result`".to_owned())
    }

    /// Fetch all pages of `tools/list`, following `nextCursor` until exhausted.
    pub fn list_tools(
        &mut self,
        include_tags: Option<&[String]>,
    ) -> Result<Vec<McpToolInfo>, String> {
        let mut all = Vec::new();
        let mut cursor: Option<String> = None;
        let mut pages = 0usize;
        const MAX_PAGES: usize = 128;

        loop {
            pages += 1;
            if pages > MAX_PAGES {
                return Err(format!(
                    "MCP tools/list pagination exceeded safety cap ({MAX_PAGES} pages)"
                ));
            }
            let mut param_pairs = Vec::new();
            if let Some(ref c) = cursor {
                param_pairs.push(("cursor", JsonValue::String(c.clone())));
            }
            if let Some(tags) = include_tags {
                param_pairs.push((
                    "includeTags",
                    JsonValue::Array(tags.iter().cloned().map(JsonValue::String).collect()),
                ));
            }
            let resp = self.request("tools/list", obj(param_pairs))?;
            if let Some(err) = resp.get("error") {
                return Err(format!("MCP tools/list error: {}", err.to_json_string()));
            }
            let result = resp
                .get("result")
                .ok_or_else(|| "MCP tools/list response missing `result`".to_owned())?;
            let tools = result
                .get("tools")
                .and_then(JsonValue::as_array)
                .ok_or_else(|| "MCP tools/list result missing `tools` array".to_owned())?;
            for item in tools {
                all.push(parse_mcp_tool_info(item)?);
            }
            match result.get("nextCursor").and_then(JsonValue::as_str) {
                Some(next) if !next.is_empty() => cursor = Some(next.to_owned()),
                _ => break,
            }
        }
        Ok(all)
    }

    /// Call an MCP tool and classify protocol errors (`-32602`) vs tool results.
    pub fn call_tool(
        &mut self,
        tool_name: &str,
        arguments: JsonValue,
    ) -> Result<McpCallOutcome, String> {
        let params = obj(vec![
            ("name", JsonValue::String(tool_name.to_owned())),
            ("arguments", arguments),
        ]);
        let resp = self.request("tools/call", params)?;
        if let Some(err) = resp.get("error") {
            let code = err
                .get("code")
                .and_then(JsonValue::as_i64)
                .ok_or_else(|| "JSON-RPC error object missing integer `code`".to_owned())?;
            let message = err
                .get("message")
                .and_then(JsonValue::as_str)
                .unwrap_or("")
                .to_owned();
            return Ok(McpCallOutcome::JsonRpcError { code, message });
        }
        let result = resp
            .get("result")
            .ok_or_else(|| "MCP tools/call response missing `result` and `error`".to_owned())?;
        let is_error = result
            .get("isError")
            .and_then(JsonValue::as_bool)
            .unwrap_or(false);
        let raw_text = result
            .get("content")
            .and_then(JsonValue::as_array)
            .and_then(|arr| arr.first())
            .and_then(|item| item.get("text"))
            .and_then(JsonValue::as_str)
            .unwrap_or("")
            .to_owned();
        let envelope = if let Some(sc) = result.get("structuredContent") {
            Some(sc.clone())
        } else if !raw_text.trim().is_empty() {
            parse_json_strict(raw_text.as_bytes()).ok()
        } else {
            None
        };
        Ok(McpCallOutcome::ToolResult {
            is_error,
            envelope,
            raw_text,
        })
    }

    /// Read an MCP resource URI (e.g. `frob://docs/clusters`).
    pub fn read_resource(&mut self, uri: &str) -> Result<String, String> {
        let params = obj(vec![("uri", JsonValue::String(uri.to_owned()))]);
        let resp = self.request("resources/read", params)?;
        if let Some(err) = resp.get("error") {
            return Err(format!(
                "MCP resources/read error: {}",
                err.to_json_string()
            ));
        }
        let text = resp
            .get("result")
            .and_then(|r| r.get("contents"))
            .and_then(JsonValue::as_array)
            .and_then(|a| a.first())
            .and_then(|c| c.get("text"))
            .and_then(JsonValue::as_str)
            .ok_or_else(|| format!("MCP resources/read `{uri}` missing text content"))?;
        Ok(text.to_owned())
    }

    /// Send one JSON-RPC 2.0 request and read the exact matching single JSON-RPC 2.0 response.
    pub fn request(&mut self, method: &str, params: JsonValue) -> Result<JsonValue, String> {
        let id = self.next_id;
        self.next_id = self.next_id.saturating_add(1);
        let req = obj(vec![
            ("jsonrpc", JsonValue::String("2.0".into())),
            ("id", JsonValue::Number(id.to_string())),
            ("method", JsonValue::String(method.to_owned())),
            ("params", params),
        ]);
        let body = to_canonical_json(&req).map_err(|e| format!("encode JSON-RPC request: {e}"))?;

        match &mut self.transport {
            McpTransportKind::Stdio { stdin, stdout, .. } => {
                writeln!(stdin, "{body}")
                    .map_err(|e| format!("write stdio JSON-RPC `{method}`: {e}"))?;
                stdin
                    .flush()
                    .map_err(|e| format!("flush stdio JSON-RPC `{method}`: {e}"))?;

                let mut line = String::new();
                loop {
                    line.clear();
                    let n = stdout
                        .read_line(&mut line)
                        .map_err(|e| format!("read stdio JSON-RPC `{method}`: {e}"))?;
                    if n == 0 {
                        return Err(format!(
                            "MCP stdio server closed stdout before replying to `{method}` (id={id})"
                        ));
                    }
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    let msg = parse_json_strict(trimmed.as_bytes())?;
                    if msg.get("jsonrpc").and_then(JsonValue::as_str) != Some("2.0") {
                        return Err(format!(
                            "MCP stdio reply missing `jsonrpc: \"2.0\"`: {trimmed}"
                        ));
                    }
                    // Server-initiated notifications carry `method` and no `id`; skip them cleanly.
                    if msg.get("id").is_none() && msg.get("method").is_some() {
                        continue;
                    }
                    let resp_id = msg.get("id").and_then(JsonValue::as_u64);
                    if resp_id != Some(id) {
                        return Err(format!(
                            "MCP stdio framing mismatch: expected id={id}, got {:?}",
                            msg.get("id")
                        ));
                    }
                    return Ok(msg);
                }
            }
            McpTransportKind::LoopbackHttp {
                host_port,
                path,
                bearer_token,
                timeout,
            } => {
                let mut stream = TcpStream::connect(host_port.as_str())
                    .map_err(|e| format!("connect loopback HTTP `{host_port}`: {e}"))?;
                let _ = stream.set_read_timeout(Some(*timeout));
                let _ = stream.set_write_timeout(Some(*timeout));

                let mut http_req = format!(
                    "POST {path} HTTP/1.1\r\nHost: {host_port}\r\nContent-Type: application/json\r\nAccept: application/json\r\nContent-Length: {}\r\nConnection: close\r\n",
                    body.len()
                );
                if let Some(tok) = bearer_token {
                    http_req.push_str(&format!("Authorization: Bearer {tok}\r\n"));
                }
                http_req.push_str("\r\n");
                http_req.push_str(&body);
                stream
                    .write_all(http_req.as_bytes())
                    .map_err(|e| format!("write HTTP request `{method}`: {e}"))?;
                stream
                    .flush()
                    .map_err(|e| format!("flush HTTP request `{method}`: {e}"))?;

                let mut raw = Vec::new();
                stream
                    .read_to_end(&mut raw)
                    .map_err(|e| format!("read HTTP response `{method}`: {e}"))?;
                let resp_body = parse_http_json_body(&raw)?;
                let msg = parse_json_strict(resp_body)?;
                if msg.get("jsonrpc").and_then(JsonValue::as_str) != Some("2.0") {
                    return Err("MCP HTTP reply missing `jsonrpc: \"2.0\"`".to_owned());
                }
                let resp_id = msg.get("id").and_then(JsonValue::as_u64);
                if resp_id != Some(id) {
                    return Err(format!(
                        "MCP HTTP framing mismatch: expected id={id}, got {:?}",
                        msg.get("id")
                    ));
                }
                Ok(msg)
            }
        }
    }
}

impl Drop for McpClient {
    fn drop(&mut self) {
        if let McpTransportKind::Stdio { ref mut child, .. } = self.transport {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn parse_http_json_body(raw: &[u8]) -> Result<&[u8], String> {
    let sep = raw
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or_else(|| "malformed HTTP response: missing header terminator".to_owned())?;
    let headers = std::str::from_utf8(&raw[..sep])
        .map_err(|_| "malformed HTTP response: non-UTF-8 headers".to_owned())?;
    let status_line = headers
        .lines()
        .next()
        .ok_or_else(|| "empty HTTP status line".to_owned())?;
    let status_code = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(|| format!("malformed HTTP status line `{status_line}`"))?;
    if !(200..300).contains(&status_code) {
        return Err(format!("MCP HTTP endpoint returned status {status_code}"));
    }
    Ok(&raw[sep + 4..])
}

/// Parse one tool descriptor from an MCP `tools/list` response.
pub fn parse_mcp_tool_info(item: &JsonValue) -> Result<McpToolInfo, String> {
    let name = item
        .get("name")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "MCP tool object missing string `name`".to_owned())?
        .to_owned();
    let description = item
        .get("description")
        .and_then(JsonValue::as_str)
        .unwrap_or("")
        .to_owned();
    let input_schema = item
        .get("inputSchema")
        .or_else(|| item.get("input_schema"))
        .cloned()
        .unwrap_or_else(|| obj(vec![]));
    let output_schema = item
        .get("outputSchema")
        .or_else(|| item.get("output_schema"))
        .cloned();

    let tags = item
        .get("tags")
        .or_else(|| item.get("_meta").and_then(|m| m.get("tags")))
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(JsonValue::as_str)
                .map(str::to_owned)
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();

    let annotations = item.get("annotations").map(|a| {
        let bool_any = |k1: &str, k2: &str, default: bool| {
            a.get(k1)
                .or_else(|| a.get(k2))
                .and_then(JsonValue::as_bool)
                .unwrap_or(default)
        };
        ExpectedAnnotations {
            read_only: bool_any("readOnlyHint", "read_only", false),
            idempotent: bool_any("idempotentHint", "idempotent", false),
            destructive: bool_any("destructiveHint", "destructive", false),
            open_world_hint: bool_any("openWorldHint", "open_world_hint", false),
        }
    });

    let explicit_refusals = item
        .get("x-frob-refusals")
        .or_else(|| item.get("_meta").and_then(|m| m.get("refusals")))
        .and_then(JsonValue::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| {
                    if let Some(s) = v.as_str() {
                        s.strip_prefix("FROB-REF-").unwrap_or(s).parse::<u16>().ok()
                    } else {
                        v.as_u64().and_then(|n| u16::try_from(n).ok())
                    }
                })
                .collect::<Vec<_>>()
        });

    Ok(McpToolInfo {
        name,
        description,
        input_schema,
        output_schema,
        tags,
        annotations,
        explicit_refusals,
    })
}
