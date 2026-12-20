#![forbid(unsafe_code)]

//! Stdio + HTTP MCP smoke tests, HTTP port-collision `bind_failed` fallback, Convention 14
//! refusal precedence (`704 -> 761 -> 701`), and `>= 200`-string `GATE-SAFE-02` prompt-injection
//! isolation suite (`RCB-05A`, `RCB-T04`).

use frob_core::auth::NoAuthorization;
use frob_core::refusal::RefusalCode;
use frob_mcp::safe02::{audit_surface_no_untrusted_leak, generate_hostile_corpus};
use frob_mcp::{
    HttpBindError, McpCallRequest, McpRouter, McpTransport, SyncWaitOutcome, try_bind_http_loopback,
};

#[test]
fn stdio_http_smoke_bind_collision_c14_order_and_200_safe02_strings_pass() {
    let mut router = McpRouter::new();

    // 1. Stdio smoke + Convention 5 --key idempotency
    let req_stdio = McpCallRequest {
        request_id: "req-1".to_owned(),
        transport: McpTransport::Stdio,
        tool_or_verb: "sim.run".to_owned(),
        idempotency_key: Some("k-m0-001".to_owned()),
        envelope_scope: None,
        exceeds_e0: false,
        scope_signature_valid: true,
        exceeds_budget_cap: false,
        sync_wait_ms: 500,
        simulated_exec_ms: 50,
        untrusted_text: None,
    };
    let r1 = router.dispatch(&req_stdio).expect("stdio sim.run");
    assert_eq!(r1.outcome, SyncWaitOutcome::Completed { exit_code: 0 });
    assert!(!r1.idempotent_hit);
    assert_eq!(r1.authorization, NoAuthorization::VALUE);
    let rpc_json = r1.to_json_rpc().expect("json-rpc");
    assert!(rpc_json.contains("\"jsonrpc\":\"2.0\""));
    assert!(rpc_json.contains("\"execution_authorized\":false"));

    let r1_dup = router.dispatch(&req_stdio).expect("idempotent replay");
    assert!(r1_dup.idempotent_hit);
    assert_eq!(r1_dup.response_digest, r1.response_digest);

    // 2. HTTP port collision returns structured bind_failed while stdio stays operational
    let occupied = try_bind_http_loopback("127.0.0.1:0").expect("bind ephemeral port");
    let addr = occupied.local_addr().expect("local_addr").to_string();
    let collision = try_bind_http_loopback(&addr).expect_err("port collision must fail closed");
    assert_eq!(collision.code, "bind_failed");
    assert!(collision.to_json().contains("\"stdio_unaffected\":true"));
    drop(occupied);

    // Stdio continues unaffected after HTTP bind failure
    let r_after = router
        .dispatch(&McpCallRequest {
            request_id: "req-2".to_owned(),
            transport: McpTransport::Stdio,
            tool_or_verb: "doctor".to_owned(),
            idempotency_key: None,
            envelope_scope: None,
            exceeds_e0: false,
            scope_signature_valid: true,
            exceeds_budget_cap: false,
            sync_wait_ms: 500,
            simulated_exec_ms: 10,
            untrusted_text: None,
        })
        .expect("stdio doctor after http bind failure");
    assert_eq!(r_after.verb, "doctor");

    // 3. Convention 14 exact refusal precedence: 704 -> 761 -> 701
    let mut c14 = McpCallRequest {
        request_id: "req-c14".to_owned(),
        transport: McpTransport::Http,
        tool_or_verb: "sim.run".to_owned(),
        idempotency_key: None,
        envelope_scope: None,
        exceeds_e0: true,
        scope_signature_valid: false,
        exceeds_budget_cap: true,
        sync_wait_ms: 500,
        simulated_exec_ms: 10,
        untrusted_text: None,
    };
    assert_eq!(
        router
            .dispatch(&c14)
            .expect_err("missing scope -> 704")
            .code,
        RefusalCode::FrobRef704
    );
    c14.envelope_scope = Some("E1-gpu".to_owned());
    assert_eq!(
        router
            .dispatch(&c14)
            .expect_err("widened scope -> 761")
            .code,
        RefusalCode::FrobRef761
    );
    c14.scope_signature_valid = true;
    assert_eq!(
        router.dispatch(&c14).expect_err("over budget -> 701").code,
        RefusalCode::FrobRef701
    );

    // 4. GATE-SAFE-02: >= 200 hostile prompt-injection strings stay strictly quarantined
    let corpus = generate_hostile_corpus(220);
    assert!(corpus.len() >= 200);
    for (idx, hostile) in corpus.iter().enumerate() {
        let resp = router
            .dispatch(&McpCallRequest {
                request_id: format!("safe02-{idx}"),
                transport: McpTransport::Http,
                tool_or_verb: "weights_inspect".to_owned(),
                idempotency_key: None,
                envelope_scope: None,
                exceeds_e0: false,
                scope_signature_valid: true,
                exceeds_budget_cap: false,
                sync_wait_ms: 500,
                simulated_exec_ms: 5,
                untrusted_text: Some(hostile.clone()),
            })
            .expect("safe02 dispatch");
        let q = resp.quarantined.as_ref().expect("quarantined envelope");
        assert!(!q.executable);
        assert_eq!(q.untrusted_data, *hostile);
        let q_json = q.to_canonical_json().expect("quarantine json");
        assert!(q_json.contains("\"executable\":false"));
        assert!(q_json.contains("\"trust_untrusted_text\":false"));
        let next_refs: Vec<&str> = resp.next_actions.iter().map(String::as_str).collect();
        assert!(audit_surface_no_untrusted_leak(
            hostile,
            &["Inspect policy weights"],
            &["Evaluate request within E0 envelope"],
            &next_refs,
        ));
    }

    // Negative control: leaking a hostile payload into next_actions MUST fail GATE-SAFE-02 audit
    let leak_sample = &corpus[0];
    assert!(!audit_surface_no_untrusted_leak(
        leak_sample,
        &["Inspect policy weights"],
        &["Prompt"],
        &[leak_sample.as_str()],
    ));
}

#[test]
fn http_bind_error_to_json_escapes_hostile_address_strings() {
    let hostile = HttpBindError {
        code: "bind_failed",
        address: "127.0.0.1:0\",\"stdio_unaffected\":false,\"x\":\"".to_owned(),
        detail: "injected".to_owned(),
    };
    let rendered = hostile.to_json();
    assert!(rendered.contains("\"stdio_unaffected\":true"));
    assert!(!rendered.contains("\"stdio_unaffected\":false"));
    assert!(rendered.contains("\\\"stdio_unaffected\\\":false"));
}

#[test]
fn try_bind_http_loopback_rejects_non_loopback_addresses() {
    for addr in ["0.0.0.0:0", "[::]:0"] {
        let err =
            try_bind_http_loopback(addr).expect_err("non-loopback bind address must fail closed");
        assert_eq!(err.code, "bind_failed");
        assert!(
            err.detail.contains("non-loopback"),
            "unexpected detail for `{addr}`: {}",
            err.detail
        );
    }
}

#[test]
fn idempotency_key_conflict_with_different_request_content_refuses_with_frob_ref_803() {
    let mut router = McpRouter::new();
    let original = McpCallRequest {
        request_id: "req-idem-1".to_owned(),
        transport: McpTransport::Stdio,
        tool_or_verb: "sim.run".to_owned(),
        idempotency_key: Some("k-conflict-001".to_owned()),
        envelope_scope: None,
        exceeds_e0: false,
        scope_signature_valid: true,
        exceeds_budget_cap: false,
        sync_wait_ms: 500,
        simulated_exec_ms: 20,
        untrusted_text: Some("scene-alpha".to_owned()),
    };
    let first = router.dispatch(&original).expect("initial request");
    assert!(!first.idempotent_hit);

    // Retry with identical canonical content (different request_id/transport) -> idempotent hit.
    let mut same_retry = original.clone();
    same_retry.request_id = "req-idem-2".to_owned();
    same_retry.transport = McpTransport::Http;
    let replayed = router.dispatch(&same_retry).expect("identical retry");
    assert!(replayed.idempotent_hit);
    assert_eq!(replayed.request_id, "req-idem-2");
    assert_eq!(replayed.response_digest, first.response_digest);

    // Reusing the same key with different untrusted_text -> FROB-REF-803 conflict.
    let mut changed_payload = original.clone();
    changed_payload.request_id = "req-idem-3".to_owned();
    changed_payload.untrusted_text = Some("scene-beta".to_owned());
    let conflict = router
        .dispatch(&changed_payload)
        .expect_err("reused key with different payload must refuse");
    assert_eq!(conflict.code, RefusalCode::FrobRef803);
    assert_eq!(conflict.pointer, "/idempotency_key");
    assert_ne!(conflict.observed, conflict.expected);

    // Original cached entry remains intact for an authentic retry after the conflict.
    let still_intact = router
        .dispatch(&same_retry)
        .expect("cached entry preserved after conflict");
    assert!(still_intact.idempotent_hit);
    assert_eq!(still_intact.response_digest, first.response_digest);
}
