# Crate Contract: `frob-mcp`

Layer 7, Rank 1 — Decision plane — Tier Solid (`RCB-05A`, `RCB-12`, `RCB-13`, `BD-023`, §32; scope cap 6,000 lines of Rust including tests).

## Purpose

`frob-mcp` is the Model Context Protocol (MCP) surface of FrankenRobotics. It routes every MCP tool invocation directly against the static verb registry in `frob-verbs` (`registries/verbs.toml`), enforces the hard `<= 7` tools-per-cluster cap (`MAX_TOOLS_PER_TASK_CLUSTER`), isolates all untrusted imported text under `GATE-SAFE-02` opaque data envelopes, propagates `--key` idempotency and Convention 14 `--envelope-scope` refusal ordering (`FROB-REF-704 -> FROB-REF-761 -> FROB-REF-701`), and supports deterministic stdio and loopback HTTP JSON-RPC 2.0 handling with `--sync-wait-ms` exit-8 cancellation semantics.

## Inputs

- Canonical JSON-RPC 2.0 MCP requests over stdio or loopback HTTP, cluster dispatch queries, untrusted imported robot/world strings, idempotency `--key` tokens, and `--envelope-scope` / `--sync-wait-ms` options.

## Outputs

- Canonical MCP JSON-RPC 2.0 responses, `UntrustedDataEnvelope` delimited payloads (`GATE-SAFE-02`), bounded cluster descriptors, and structured `frob_core::refusal::Refusal` records carrying static `NoAuthorization::VALUE`.

## Invariants

- **Bounded tool clusters (`<= 7`):** Every registered MCP cluster contains at most 7 tools and maps 1:1 onto registered verbs in `frob_verbs::registry::VERBS` (zero surface drift).
- **Prompt-injection-as-data isolation (`GATE-SAFE-02`):** Untrusted text (URDF/MJCF comments, world names, telemetry strings) is wrapped strictly inside an opaque `untrusted_data` envelope and is never emitted in tool descriptions, prompts, or `next_actions[]`.
- **Convention 14 refusal ordering:** Requests exceeding E0 limits without a valid `--envelope-scope` fail closed strictly in order `FROB-REF-704 -> FROB-REF-761 -> FROB-REF-701`.
- **Single-stack & hygiene (L-1, L-5, L-6, L-7):** Layer 7, rank 1, decision plane; zero bare `f64` in public signatures; zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing in library code; zero duplicate `asupersync` dependency.

## Refusals

No crate-local refusal codes at initial landing (`refusals = []`); emits `frob-core` `FROB-REF-704`, `FROB-REF-761`, `FROB-REF-701`, and `FROB-REF-805` through structured `Refusal` envelopes.

## Determinism class

`D0` (Exact) for cluster validation, `GATE-SAFE-02` envelope delimiting, idempotency lookup, and JSON-RPC routing.

## Evidence class of outputs

`Tested` (verified via stdio/HTTP smoke, >=200-string `GATE-SAFE-02` adversarial suite, `--sync-wait-ms` DST, and `<=7`-tool cluster parity tests).

## Validity domain

- Well-formed UTF-8 JSON-RPC 2.0 objects, registered verbs in `registries/verbs.toml`, and finite `u64` `--sync-wait-ms` / virtual-clock timestamps.

## Oracles

- `tests/conformance.rs`, `tests/smoke_and_safe02.rs`, `tests/dst_cancel.rs`, and `tests/cluster_parity.rs` (including planted 8th-tool cluster and missing-seqlock-check negative controls).

## Known gaps

- Linking `fastmcp_rust` directly waits on upstream `FD-FMCP-01` moving `fastmcp_rust` from `asupersync =0.6.2` onto workspace `asupersync =0.7.0` (`nightly-2026-08-31`) to preserve single-`asupersync` (`asup.duplicate`).
