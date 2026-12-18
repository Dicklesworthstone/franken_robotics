#![deny(unsafe_code)]

//! Mechanical `next_actions[]` & refusal `repairs[]` command round-trip validator
//! (`RCB-13`, Conventions 5, 14, and 16) plus `<= 7`-tool MCP cluster cap enforcer.
//!
//! Determinism class D0; zero `unsafe`; zero stdout/stderr printing (rule L-7).

use std::collections::BTreeSet;

use frob_verbs::envelope::Tree;
use frob_verbs::handlers::handler_table;
use frob_verbs::registry::{VERBS, lookup_input_schema};

use crate::grammar;

/// Maximum permitted tools in any single MCP task cluster (`README.md` §Surface, `RCB-13`).
pub const MAX_MCP_TOOLS_PER_CLUSTER: usize = 7;

/// Metadata for a candidate `next_actions[]` or `repairs[]` CLI recommendation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActionSpec {
    pub command: String,
    pub availability: Option<String>,
    pub required_feature: Option<String>,
}

/// Structured validation failure returned by [`validate_action_command`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ActionValidationError {
    EmptyCommand,
    MissingFrobPrefix { observed: String },
    UnknownVerb { command: String },
    UnlinkedVerbWithoutAvailability { verb: String },
    InvalidArguments { verb: String, detail: String },
    Convention16Violation { verb: String, detail: String },
    ClusterCapExceeded { cluster: String, count: usize, max: usize },
    DuplicateClusterTool { cluster: String, tool: String },
    UnregisteredMcpTool { cluster: String, tool: String },
}

/// Simple deterministic shell-like tokenizer supporting double-quoted arguments.
#[must_use]
pub fn tokenize_command(cmd: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_quotes = false;
    for ch in cmd.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !cur.is_empty() {
                    tokens.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

/// Mechanically validate one CLI command string (`frob <verb> [args...]`) against
/// the live `frob-verbs` registry, handler table, input JSON schema, and Conventions 5/14/16.
pub fn validate_action_command(spec: &ActionSpec) -> Result<String, ActionValidationError> {
    let raw_tokens = tokenize_command(&spec.command);
    let Some(first) = raw_tokens.first() else {
        return Err(ActionValidationError::EmptyCommand);
    };
    if first != "frob" {
        return Err(ActionValidationError::MissingFrobPrefix {
            observed: first.clone(),
        });
    }

    // Strip global CLI flags (`--json`, `--help`, `-h`, `--no-daemon`, `--session <val>`)
    // exactly as `main.rs` does before calling `grammar::locate`.
    let mut command_tokens: Vec<String> = Vec::new();
    let mut iter = raw_tokens.into_iter().skip(1).peekable();
    while let Some(tok) = iter.next() {
        match tok.as_str() {
            "--json" | "--help" | "-h" | "--no-daemon" => {}
            "--session" if iter.peek().is_some_and(|v| !v.starts_with("--")) => {
                let _ = iter.next();
            }
            _ => command_tokens.push(tok),
        }
    }

    let Some((entry, consumed)) = grammar::locate(&VERBS, &command_tokens) else {
        return Err(ActionValidationError::UnknownVerb {
            command: spec.command.clone(),
        });
    };

    // Convention 16 guard: reject retired flags (`--idempotency-key`, `--op`, `--wait-ms`)
    let arg_slice = command_tokens.get(consumed..).unwrap_or(&[]);
    for arg in arg_slice {
        if matches!(arg.as_str(), "--idempotency-key" | "--op" | "--wait-ms") {
            return Err(ActionValidationError::Convention16Violation {
                verb: entry.name.to_owned(),
                detail: format!("retired flag `{arg}` violates Convention 16 (--key / --action / --sync-wait-ms)"),
            });
        }
    }

    // Verify target verb is ACTUALLY LINKED unless explicitly marked `availability = "not-in-build"`
    let handlers = handler_table();
    let is_linked = handlers.contains(entry.name);
    if !is_linked {
        let marked_unlinked = spec.availability.as_deref() == Some("not-in-build")
            && spec
                .required_feature
                .as_deref()
                .is_some_and(|f| !f.trim().is_empty());
        if !marked_unlinked {
            return Err(ActionValidationError::UnlinkedVerbWithoutAvailability {
                verb: entry.name.to_owned(),
            });
        }
    }

    // Parse remaining arguments through the live verb schema (catches any bogus `--nonexistent-flag`!)
    if let Some(schema_json) = lookup_input_schema(entry.name)
        && let Ok(schema_tree) = Tree::parse(schema_json.as_bytes())
    {
        grammar::parse(entry, &schema_tree, arg_slice).map_err(|(msg, _ptr)| {
            ActionValidationError::InvalidArguments {
                verb: entry.name.to_owned(),
                detail: msg,
            }
        })?;
    }

    Ok(entry.name.to_owned())
}

/// Validate that an MCP task cluster has `<= 7` unique tools and every tool maps
/// 1-to-1 to a registered verb in `frob_verbs::registry::VERBS`.
pub fn validate_mcp_cluster(
    cluster_name: &str,
    verb_names: &[&str],
) -> Result<(), ActionValidationError> {
    if verb_names.len() > MAX_MCP_TOOLS_PER_CLUSTER {
        return Err(ActionValidationError::ClusterCapExceeded {
            cluster: cluster_name.to_owned(),
            count: verb_names.len(),
            max: MAX_MCP_TOOLS_PER_CLUSTER,
        });
    }
    let registered: BTreeSet<&str> = VERBS.iter().map(|v| v.name).collect();
    let mut seen: BTreeSet<&str> = BTreeSet::new();
    for &tool in verb_names {
        if !seen.insert(tool) {
            return Err(ActionValidationError::DuplicateClusterTool {
                cluster: cluster_name.to_owned(),
                tool: tool.to_owned(),
            });
        }
        if !registered.contains(tool) {
            return Err(ActionValidationError::UnregisteredMcpTool {
                cluster: cluster_name.to_owned(),
                tool: tool.to_owned(),
            });
        }
    }
    Ok(())
}
