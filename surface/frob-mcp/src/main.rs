#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

//! `frob-mcp`: Model Context Protocol JSON-RPC 2.0 server binary for FrankenRobotics
//! (`BD-023`, `RCB-05A`, `NJL-02`, §32).
//!
//! Transports:
//! - `--stdio` (default): newline-delimited JSON-RPC 2.0 over stdin/stdout
//! - `--stdio-once <json>`: serve one JSON-RPC 2.0 request line and exit
//! - `--http 127.0.0.1:<port>`: loopback HTTP `POST /mcp` server (emits canonical
//!   `HttpBindError::to_json()` on port collision without affecting stdio)

mod protocol;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_mcp::try_bind_http_loopback;

use crate::protocol::{ServerConfig, handle_json_rpc_line, serve_http, serve_stdio};

const USAGE: &str = "\
usage: frob-mcp [options]

Options:
  --stdio                  Run newline-delimited JSON-RPC 2.0 over stdin/stdout (default)
  --stdio-once <json>      Process a single JSON-RPC 2.0 request string and print its response
  --http <127.0.0.1:port>  Run loopback HTTP POST /mcp JSON-RPC 2.0 server
  --port-file <path>       Write bound loopback host:port after HTTP listener binds
  --max-requests <n>       Exit cleanly after serving <n> HTTP requests (testing)
  --clusters <all|a,b>     Register tools from the named clusters or tasks (default: all)
  --with-verb-invoke       Enable the MCP-only `verb_invoke` tool for registered verbs
  --version                Print version and exit
  --help                   Print usage and exit
";

enum Mode {
    Stdio,
    StdioOnce(String),
    Http {
        addr: String,
        port_file: Option<PathBuf>,
        max_requests: Option<usize>,
    },
}

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let mut mode = Mode::Stdio;
    let mut cfg = ServerConfig {
        selected_verbs: None,
        bearer_token: env::var("FROB_SESSION_TOKEN")
            .ok()
            .filter(|s| !s.trim().is_empty()),
        advertise_verb_invoke: false,
    };
    let mut http_addr: Option<String> = None;
    let mut port_file: Option<PathBuf> = None;
    let mut max_requests: Option<usize> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "-h" | "--help" => {
                print!("{USAGE}");
                return ExitCode::SUCCESS;
            }
            "--version" | "-V" => {
                println!("frob-mcp {}", env!("CARGO_PKG_VERSION"));
                return ExitCode::SUCCESS;
            }
            "--stdio" => {
                mode = Mode::Stdio;
            }
            "--stdio-once" => {
                i += 1;
                let Some(payload) = args.get(i) else {
                    eprintln!("frob-mcp: --stdio-once requires a JSON-RPC payload");
                    return ExitCode::from(2);
                };
                mode = Mode::StdioOnce(payload.clone());
            }
            s if s.starts_with("--stdio-once=") => {
                let payload = &s["--stdio-once=".len()..];
                if payload.is_empty() {
                    eprintln!("frob-mcp: --stdio-once requires a JSON-RPC payload");
                    return ExitCode::from(2);
                }
                mode = Mode::StdioOnce(payload.to_owned());
            }
            "--http" => {
                i += 1;
                let Some(addr) = args.get(i) else {
                    eprintln!("frob-mcp: --http requires a loopback address (e.g. 127.0.0.1:0)");
                    return ExitCode::from(2);
                };
                http_addr = Some(addr.clone());
            }
            s if s.starts_with("--http=") => {
                let addr = &s["--http=".len()..];
                if addr.is_empty() {
                    eprintln!("frob-mcp: --http requires a loopback address (e.g. 127.0.0.1:0)");
                    return ExitCode::from(2);
                }
                http_addr = Some(addr.to_owned());
            }
            "--port-file" => {
                i += 1;
                let Some(p) = args.get(i) else {
                    eprintln!("frob-mcp: --port-file requires a path");
                    return ExitCode::from(2);
                };
                port_file = Some(PathBuf::from(p));
            }
            s if s.starts_with("--port-file=") => {
                let p = &s["--port-file=".len()..];
                if p.is_empty() {
                    eprintln!("frob-mcp: --port-file requires a path");
                    return ExitCode::from(2);
                }
                port_file = Some(PathBuf::from(p));
            }
            "--max-requests" => {
                i += 1;
                let Some(raw) = args.get(i) else {
                    eprintln!("frob-mcp: --max-requests requires an integer");
                    return ExitCode::from(2);
                };
                match raw.parse::<usize>() {
                    Ok(n) => max_requests = Some(n),
                    Err(_) => {
                        eprintln!("frob-mcp: invalid --max-requests `{raw}`");
                        return ExitCode::from(2);
                    }
                }
            }
            s if s.starts_with("--max-requests=") => {
                let raw = &s["--max-requests=".len()..];
                match raw.parse::<usize>() {
                    Ok(n) => max_requests = Some(n),
                    Err(_) => {
                        eprintln!("frob-mcp: invalid --max-requests `{raw}`");
                        return ExitCode::from(2);
                    }
                }
            }
            "--clusters" => {
                i += 1;
                let Some(c) = args.get(i) else {
                    eprintln!("frob-mcp: --clusters requires a cluster name or `all`");
                    return ExitCode::from(2);
                };
                if let Err(error) = cfg.select_clusters(c) {
                    eprintln!("frob-mcp: --clusters: {error}");
                    return ExitCode::from(2);
                }
            }
            s if s.starts_with("--clusters=") => {
                let c = &s["--clusters=".len()..];
                if let Err(error) = cfg.select_clusters(c) {
                    eprintln!("frob-mcp: --clusters: {error}");
                    return ExitCode::from(2);
                }
            }
            "--with-verb-invoke" => {
                cfg.advertise_verb_invoke = true;
            }
            other => {
                eprintln!("frob-mcp: unknown option `{other}`\n{USAGE}");
                return ExitCode::from(2);
            }
        }
        i += 1;
    }

    if let Some(addr) = http_addr {
        mode = Mode::Http {
            addr,
            port_file,
            max_requests,
        };
    }

    match mode {
        Mode::Stdio => {
            let stdin = io::stdin();
            let stdout = io::stdout();
            if let Err(err) = serve_stdio(stdin.lock(), stdout.lock(), &cfg) {
                eprintln!("frob-mcp stdio error: {err}");
                return ExitCode::from(9);
            }
            ExitCode::SUCCESS
        }
        Mode::StdioOnce(payload) => match handle_json_rpc_line(&payload, &cfg) {
            Ok(Some(reply)) => {
                let mut out = io::stdout().lock();
                if writeln!(out, "{reply}").is_err() || out.flush().is_err() {
                    return ExitCode::from(9);
                }
                ExitCode::SUCCESS
            }
            Ok(None) => ExitCode::SUCCESS,
            Err(err) => {
                eprintln!("frob-mcp error: {err}");
                ExitCode::from(9)
            }
        },
        Mode::Http {
            addr,
            port_file,
            max_requests,
        } => {
            if !addr.starts_with("127.0.0.1:")
                && !addr.starts_with("localhost:")
                && !addr.starts_with("[::1]:")
            {
                eprintln!("frob-mcp: refusing non-loopback HTTP bind address `{addr}`");
                return ExitCode::from(3);
            }
            let listener = match try_bind_http_loopback(&addr) {
                Ok(l) => l,
                Err(bind_err) => {
                    eprintln!("{}", bind_err.to_json());
                    return ExitCode::from(6);
                }
            };
            if let Some(ref pf) = port_file
                && let Ok(local) = listener.local_addr()
            {
                let mut tmp_os = pf.as_os_str().to_os_string();
                tmp_os.push(format!(".tmp.{}", std::process::id()));
                let tmp_path = PathBuf::from(tmp_os);
                if let Err(e) = fs::write(&tmp_path, format!("{local}\n"))
                    .and_then(|()| fs::rename(&tmp_path, pf))
                {
                    eprintln!("frob-mcp: failed writing port file {}: {e}", pf.display());
                    return ExitCode::from(9);
                }
            }
            if let Err(err) = serve_http(listener, &cfg, max_requests) {
                eprintln!("frob-mcp http error: {err}");
                return ExitCode::from(9);
            }
            ExitCode::SUCCESS
        }
    }
}
