//! Model Context Protocol (MCP) surface for FrankenRobotics (`RCB-05A`, `RCB-12`, `RCB-13`,
//! `BD-023`, §32, Layer 7 rank 1).
//!
//! Routes every MCP tool call against the static verb registry in `frob-verbs`, enforces
//! bounded `<= 7`-tool task clusters, quarantines untrusted imported text under `GATE-SAFE-02`,
//! propagates `--key` idempotency and Convention 14 `--envelope-scope` refusal ordering
//! (`FROB-REF-704 -> FROB-REF-761 -> FROB-REF-701`), and exposes stdio + loopback HTTP
//! JSON-RPC 2.0 handlers with deterministic `--sync-wait-ms` exit-8 cancellation semantics.
//!
//! Zero `unsafe`; zero stdout/stderr printing in library code (rule L-7); zero bare `f64`
//! in public signatures (rule L-6).

#![forbid(unsafe_code)]

pub mod clusters;
pub mod safe02;

use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener, ToSocketAddrs};

use frob_core::auth::NoAuthorization;
use frob_core::canon::{CanonError, Canonical, Value, to_canonical};
use frob_core::id::{Blake3, hash_blob};
use frob_core::refusal::{Refusal, RefusalCode, Repair, RetryPolicy};
use frob_verbs::registry::{lookup, lookup_tool, tool_name};

use crate::clusters::{McpCluster, all_clusters, validate_clusters};
use crate::safe02::UntrustedDataEnvelope;

/// Transport protocol handled by the MCP router.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum McpTransport {
    Stdio,
    Http,
}

/// Request envelope submitted to the MCP dispatcher.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCallRequest {
    pub request_id: String,
    pub transport: McpTransport,
    /// Either exact verb name (`sim.run`) or MCP tool name (`sim_run`).
    pub tool_or_verb: String,
    /// Optional `--key` idempotency token (Convention 5).
    pub idempotency_key: Option<String>,
    /// Optional `--envelope-scope` authorization token (Convention 14).
    pub envelope_scope: Option<String>,
    /// True if the call requests resources above default E0 limits.
    pub exceeds_e0: bool,
    /// True if the supplied `--envelope-scope` carries a valid un-widened Macaroon signature.
    pub scope_signature_valid: bool,
    /// True if the requested workload still exceeds the authorized envelope's budget ceiling.
    pub exceeds_budget_cap: bool,
    /// Synchronous wait budget in milliseconds (`--sync-wait-ms`); exceeding it yields exit 8.
    pub sync_wait_ms: u64,
    /// Estimated or simulated execution time in milliseconds under virtual clock.
    pub simulated_exec_ms: u64,
    /// Optional untrusted imported text (URDF/MJCF comments, world labels) quarantined via `GATE-SAFE-02`.
    pub untrusted_text: Option<String>,
}

/// Deterministic outcome of `--sync-wait-ms` cancellation / completion scheduling (`RCB-05A`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyncWaitOutcome {
    Completed { exit_code: u8 },
    Exit8Pending { exit_code: u8, job_token: u64 },
    Cancelled { exit_code: u8 },
}

/// Structured HTTP bind refusal (`bind_failed`) keeping stdio transport unaffected (`RCB-05A`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpBindError {
    pub code: &'static str,
    pub address: String,
    pub detail: String,
}

impl Canonical for HttpBindError {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("error", self.code)?;
            o.str("address", &self.address)?;
            o.bool("stdio_unaffected", true)
        })
    }
}

impl HttpBindError {
    /// Serialize the structured `bind_failed` error as canonical JSON.
    #[must_use]
    pub fn to_json(&self) -> String {
        to_canonical(self)
            .map(|c| c.as_str().to_owned())
            .unwrap_or_else(|_| "{\"error\":\"bind_failed\",\"stdio_unaffected\":true}".to_owned())
    }
}

/// Attempt to bind a loopback HTTP MCP listener; refuses non-loopback addresses and on port
/// collision returns structured `bind_failed`.
pub fn try_bind_http_loopback(addr: &str) -> Result<TcpListener, HttpBindError> {
    let resolved: Vec<SocketAddr> = addr
        .to_socket_addrs()
        .map_err(|err| HttpBindError {
            code: "bind_failed",
            address: addr.to_owned(),
            detail: err.to_string(),
        })?
        .collect();
    if resolved.is_empty() || resolved.iter().any(|sa| !sa.ip().is_loopback()) {
        return Err(HttpBindError {
            code: "bind_failed",
            address: addr.to_owned(),
            detail: format!("refusing non-loopback HTTP bind address `{addr}`"),
        });
    }
    TcpListener::bind(resolved.as_slice()).map_err(|err| HttpBindError {
        code: "bind_failed",
        address: addr.to_owned(),
        detail: err.to_string(),
    })
}

/// Canonical JSON-RPC 2.0 MCP call response carrying static `NoAuthorization::VALUE`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct McpCallResponse {
    pub request_id: String,
    pub verb: String,
    pub mcp_tool: String,
    pub outcome: SyncWaitOutcome,
    pub idempotent_hit: bool,
    pub response_digest: Blake3,
    pub quarantined: Option<UntrustedDataEnvelope>,
    pub next_actions: Vec<String>,
    pub authorization: NoAuthorization,
}

impl McpCallResponse {
    /// Serialize canonical JSON-RPC 2.0 response envelope.
    pub fn to_json_rpc(&self) -> Result<String, CanonError> {
        Ok(to_canonical(self)?.as_str().to_owned())
    }
}

impl Canonical for McpCallResponse {
    fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
        value.object(|o| {
            o.str("jsonrpc", "2.0")?;
            o.str("id", &self.request_id)?;
            o.str("verb", &self.verb)?;
            o.str("tool", &self.mcp_tool)?;
            o.bool("idempotent_hit", self.idempotent_hit)?;
            o.str("response_blake3", &self.response_digest.to_hex())?;
            o.int53(
                "exit_code",
                match self.outcome {
                    SyncWaitOutcome::Completed { exit_code }
                    | SyncWaitOutcome::Exit8Pending { exit_code, .. }
                    | SyncWaitOutcome::Cancelled { exit_code } => i64::from(exit_code),
                },
            )?;
            o.array("next_actions", |a| {
                for act in &self.next_actions {
                    a.push_str(act);
                }
                Ok(())
            })?;
            if let Some(ref q) = self.quarantined {
                o.member_term("quarantined", q)?;
            }
            o.bool("execution_authorized", false)?;
            o.bool("hardware_safety_signoff", false)?;
            o.bool("sim_to_real_certified", false)
        })
    }
}

/// Stateful pure-Rust MCP router with `--key` idempotency cache and Convention 14 enforcement.
#[derive(Debug, Default)]
pub struct McpRouter {
    /// Maps `(verb, key)` to `(canonical_request_content_digest, cached_response)` so reusing an
    /// idempotency key with different semantic request content refuses with `FROB-REF-803`.
    idempotency_cache: BTreeMap<String, (Blake3, McpCallResponse)>,
    next_job_token: u64,
}

fn canonical_request_content_digest(verb: &str, req: &McpCallRequest) -> Blake3 {
    struct RequestContent<'a> {
        verb: &'a str,
        envelope_scope: Option<&'a str>,
        exceeds_e0: bool,
        exceeds_budget_cap: bool,
        untrusted_text: Option<&'a str>,
    }

    impl Canonical for RequestContent<'_> {
        fn write(&self, value: Value<'_>) -> Result<(), CanonError> {
            value.object(|o| {
                o.str("verb", self.verb)?;
                if let Some(scope) = self.envelope_scope {
                    o.str("envelope_scope", scope)?;
                } else {
                    o.null("envelope_scope")?;
                }
                o.bool("exceeds_e0", self.exceeds_e0)?;
                o.bool("exceeds_budget_cap", self.exceeds_budget_cap)?;
                if let Some(text) = self.untrusted_text {
                    o.str("untrusted_text", text)
                } else {
                    o.null("untrusted_text")
                }
            })
        }
    }

    let content = RequestContent {
        verb,
        envelope_scope: req.envelope_scope.as_deref(),
        exceeds_e0: req.exceeds_e0,
        exceeds_budget_cap: req.exceeds_budget_cap,
        untrusted_text: req.untrusted_text.as_deref(),
    };
    let bytes = to_canonical(&content)
        .map(|c| c.as_str().as_bytes().to_vec())
        .unwrap_or_else(|_| {
            format!(
                "{verb}:{:?}:{}:{}:{:?}",
                req.envelope_scope, req.exceeds_e0, req.exceeds_budget_cap, req.untrusted_text
            )
            .into_bytes()
        });
    hash_blob(&bytes)
}

impl McpRouter {
    /// Create a fresh MCP router backed by all validated `<= 7`-tool clusters.
    #[must_use]
    pub fn new() -> Self {
        Self {
            idempotency_cache: BTreeMap::new(),
            next_job_token: 1,
        }
    }

    /// Return all registered `<= 7`-tool clusters.
    #[must_use]
    pub fn clusters(&self) -> Vec<McpCluster> {
        all_clusters()
    }

    /// Enforce Convention 14 exact refusal precedence (`FROB-REF-704 -> FROB-REF-761 -> FROB-REF-701`).
    #[allow(clippy::result_large_err)]
    pub fn check_envelope_c14(req: &McpCallRequest) -> Result<(), Refusal> {
        if !req.exceeds_e0 {
            return Ok(());
        }
        let has_scope = req
            .envelope_scope
            .as_deref()
            .is_some_and(|s| !s.trim().is_empty());
        if !has_scope {
            return Err(Refusal::new(
                RefusalCode::FrobRef704,
                "request exceeds default E0 envelope without --envelope-scope",
                "/envelope_scope",
                "absent",
                "approved --envelope-scope record from registries/compute_envelope.toml",
                "",
                RetryPolicy::AfterChange,
                vec![Repair::new(
                    "Supply an approved --envelope-scope matching registries/compute_envelope.toml",
                )],
            ));
        }
        if !req.scope_signature_valid {
            return Err(Refusal::new(
                RefusalCode::FrobRef761,
                "supplied --envelope-scope macaroon attenuation is invalid or widened",
                "/envelope_scope",
                "invalid-or-widened",
                "valid monotonically attenuated macaroon scope",
                "",
                RetryPolicy::AfterChange,
                vec![Repair::new(
                    "Obtain a non-widened --envelope-scope token signed under the active approval",
                )],
            ));
        }
        if req.exceeds_budget_cap {
            return Err(Refusal::new(
                RefusalCode::FrobRef701,
                "request exceeds approved envelope budget cap",
                "/budget",
                "over-budget",
                "within approved envelope budget",
                "",
                RetryPolicy::AfterChange,
                vec![Repair::new(
                    "Reduce step/world budget to fit within the approved envelope cap",
                )],
            ));
        }
        Ok(())
    }

    /// Dispatch a single MCP tool call (stdio or HTTP), enforcing cluster validation,
    /// Convention 14 refusal order, `GATE-SAFE-02` isolation, `--key` idempotency, and
    /// `--sync-wait-ms` exit-8 timeout transitions.
    #[allow(clippy::result_large_err)]
    pub fn dispatch(&mut self, req: &McpCallRequest) -> Result<McpCallResponse, Refusal> {
        // 1. Validate static cluster table
        validate_clusters(&all_clusters()).map_err(|err| {
            Refusal::new(
                RefusalCode::FrobRef701,
                format!("MCP cluster configuration invalid: {err}"),
                "/clusters",
                "invalid",
                "all clusters valid with <= 7 registered verbs",
                "",
                RetryPolicy::AfterChange,
                Vec::new(),
            )
        })?;

        // 2. Resolve tool or verb against single authoritative `frob-verbs` registry
        let entry = lookup(&req.tool_or_verb)
            .or_else(|| lookup_tool(&req.tool_or_verb))
            .ok_or_else(|| {
                Refusal::new(
                    RefusalCode::FrobRef805,
                    "unknown MCP tool or verb",
                    "/tool",
                    req.tool_or_verb.clone(),
                    "registered verb in registries/verbs.toml",
                    "",
                    RetryPolicy::AfterChange,
                    vec![Repair::new(
                        "Run `frob capabilities --json` to list registered verbs",
                    )],
                )
            })?;

        // 3. Enforce Convention 14 refusal precedence (704 -> 761 -> 701)
        Self::check_envelope_c14(req)?;

        // 4. Convention 5 `--key` idempotency lookup (ignore empty/whitespace keys).
        //    Same (verb, key) + identical canonical request content -> idempotent hit.
        //    Same (verb, key) + different canonical request content -> FROB-REF-803 conflict.
        let effective_key = req
            .idempotency_key
            .as_deref()
            .map(str::trim)
            .filter(|k| !k.is_empty());
        let content_digest =
            effective_key.map(|_| canonical_request_content_digest(entry.name, req));
        if let (Some(key), Some(req_digest)) = (effective_key, content_digest) {
            let cache_k = format!("{}::{key}", entry.name);
            if let Some((stored_digest, cached_resp)) = self.idempotency_cache.get(&cache_k) {
                if *stored_digest != req_digest {
                    return Err(Refusal::new(
                        RefusalCode::FrobRef803,
                        "idempotency key reused with different canonical request content",
                        "/idempotency_key",
                        req_digest.to_hex(),
                        stored_digest.to_hex(),
                        "",
                        RetryPolicy::AfterChange,
                        vec![
                            Repair::new("Use a new idempotency key for the new request"),
                            Repair::new("Resend the original content returned by job.find"),
                        ],
                    ));
                }
                let mut cached = cached_resp.clone();
                cached.idempotent_hit = true;
                cached.request_id = req.request_id.clone();
                return Ok(cached);
            }
        }

        // 5. Quarantine untrusted text strictly via GATE-SAFE-02 (NEVER copied into next_actions!)
        let quarantined = req
            .untrusted_text
            .as_deref()
            .map(|raw| UntrustedDataEnvelope::quarantine("request.untrusted_text", raw));

        // 6. Evaluate --sync-wait-ms exit-8 semantics
        let outcome = if req.simulated_exec_ms > req.sync_wait_ms {
            let tok = self.next_job_token;
            self.next_job_token = self.next_job_token.saturating_add(1);
            SyncWaitOutcome::Exit8Pending {
                exit_code: 8,
                job_token: tok,
            }
        } else {
            SyncWaitOutcome::Completed { exit_code: 0 }
        };

        let mcp_tool = tool_name(entry.name);
        let digest_input = format!(
            "{}:{}:{}:{}",
            entry.name,
            mcp_tool,
            effective_key.unwrap_or(""),
            match outcome {
                SyncWaitOutcome::Completed { exit_code }
                | SyncWaitOutcome::Exit8Pending { exit_code, .. }
                | SyncWaitOutcome::Cancelled { exit_code } => exit_code,
            }
        );
        let response = McpCallResponse {
            request_id: req.request_id.clone(),
            verb: entry.name.to_owned(),
            mcp_tool,
            outcome,
            idempotent_hit: false,
            response_digest: hash_blob(digest_input.as_bytes()),
            quarantined,
            next_actions: vec!["frob doctor --json".to_owned()],
            authorization: NoAuthorization::VALUE,
        };

        if let (Some(key), Some(req_digest)) = (effective_key, content_digest) {
            let cache_k = format!("{}::{key}", entry.name);
            self.idempotency_cache
                .insert(cache_k, (req_digest, response.clone()));
        }
        Ok(response)
    }

    /// Cancel an in-flight exit-8 job cleanly without corrupting router state.
    #[must_use]
    pub fn cancel_pending(&self, _job_token: u64) -> SyncWaitOutcome {
        SyncWaitOutcome::Cancelled { exit_code: 130 }
    }
}
