---
key: "UBR-05"
title: "docs & web sync: reconcile README honest-status contradiction from gates.toml, refresh REVIEW_LOG.md, bring web/ under maintenance"
type: "task"
priority: 1
milestone: "M0"
labels: ["m0", "workspace", "docs", "web", "solid"]
parent: "WP-81"
deps: ["BD-002", "UBR-01", "STD-E2E"]
needs: []
related: ["BD-004", "N00-02", "WP-81", "WP-82", "WP-83"]
gates: ["GATE-WS-01"]
plan_refs: ["§0.2", "§34.6", "README.md"]
---
## Background

A repository-wide audit on `2026-11-29` identified three documentation/surface drift gaps that currently have zero bead coverage:

1. **`README.md` internal contradiction and stale status:** Lines 50–58 of `README.md` still claim "there is no Rust source yet" (frozen at Nov 25), directly contradicting lines 785–787 (which list 12 existing crates and ~248 kLoC) and failing to reflect `WP-82` (`frob-weights`) and `WP-83` (`frob-worldmodel`). Under `EPIC-PROGRAM` and `N00-02`, the README honest-status table must be generated strictly from `registries/gates.toml` (`cargo xtask check-generated`) and never hand-fictionalized.
2. **Stale `docs/provenance/REVIEW_LOG.md`:** Last updated Nov 23 during planning, missing the implementation-stage transition, the 2026-11-29 reality check, and `ADR-WS-08`/`ADR-WS-09`.
3. **Unmonitored `web/` site:** `web/` (Vite + TypeScript showcase app with `web/src/home.ts`, `web/package.json`) exists in the repository with zero bead ownership, stale planning-era copy, and no build check.

## Scope

In:
- Reconcile `README.md` so all narrative status statements agree with the `registries/gates.toml`-generated Honest Status table (removing the Nov 25 "no Rust source yet" contradiction, summarizing the real 12+ crate state, noting `frob-weights` and `frob-worldmodel` as planned/in-progress with explicit `partial`/`not-yet-passed` gate badges, and preserving every anti-claim and `no-authorization` warning).
- Refresh `docs/provenance/REVIEW_LOG.md` with the 2026-11-29 implementation-stage reality check and `ADR-WS-08`/`ADR-WS-09` links.
- Audit `web/` (`web/src/home.ts`, `web/README.md`, `web/package.json`), align its status claims with `registries/gates.toml` (never overstating unpassed gates as shipped), and add an offline/locked build check to `scripts/e2e/bridge_docs_sync.sh`.

Out: building the interactive simulation `viewer/` (`WP-52`); writing unsolicited marketing copy or claiming unmeasured ten-fold speedups (`N00-02`).

## Technical approach

1. **README reconciliation (`README.md` + `xtask check-generated`):**
   - Run `cargo xtask check-generated` to verify how the Honest Status table is derived from `registries/gates.toml`.
   - Fix lines 50–58 to state the truthful implementation-stage snapshot (existing crates, `0/6` M0 gates passed until recorded, explicit distinction between implemented scaffolding and gated product capability).
   - Add a concise, strictly evidence-labeled (`DESIGN` / `HYPOTHESIS`) architecture summary of `frob-weights` (Algebraic Weight-Space Programming on `FrankenTorch` + `FrankenNumPy`) and `frob-worldmodel` (Nexar 1B World Model integration) with their falsifiable bets (`BET-WSP-01`, `BET-WM-01`) and kill gates (`KILL-WSP-BRICK`, `KILL-WM-NATIVE`).
   - Verify no unmeasured number appears without an evidence label (`FACT`/`DESIGN`/`HYPOTHESIS`/`TARGET`/`OPEN`), and the word `"verified"` is never applied to a simulation or patch result.

2. **`docs/provenance/REVIEW_LOG.md` update:**
   - Append a dated, factual entry referencing the 2026-11-29 end-to-end reality check, `ADR-WS-08`, `ADR-WS-09`, and the addition of `WP-81`, `WP-82`, `WP-83`.

3. **`web/` honesty & build check:**
   - Inspect `web/src/home.ts` for any status claims contradicting `registries/gates.toml` (e.g., outdated crate counts, "no Rust code", or unpassed capabilities stated as live) and update them so `web/` stays truthful.
   - Verify `web` typecheck/build (`npm run build` or `tsc --noEmit` if `node_modules` is present, cleanly logging `skip` with reason if offline without `node_modules`, never faking pass).

## Acceptance criteria

- [ ] `README.md` contains zero contradiction between top-of-file status and crate/honest-status tables, and `cargo xtask check-generated` exits 0.
- [ ] Every status claim in `README.md` and `web/src/home.ts` agrees with `registries/gates.toml` (zero unpassed gates claimed as passed; zero `"verified"` misuse).
- [ ] `docs/provenance/REVIEW_LOG.md` records the 2026-11-29 implementation-stage review and `ADR-WS-08`/`ADR-WS-09`.
- [ ] `scripts/e2e/bridge_docs_sync.sh` passes and emits a valid `STD-E2E` NDJSON log.

## Test plan

### Unit tests
- `xtask::check_generated::readme_honest_status_matches_gates_toml` (existing generator test passes on the reconciled `README.md`).
- `xtask::check_generated::readme_contains_no_stale_no_rust_source_claim`: asserts the contradicted Nov 25 sentence is absent and `ADR-WS-08`/`ADR-WS-09` references resolve on disk.

### End-to-end script and logging
`scripts/e2e/bridge_docs_sync.sh`: runs `cargo xtask check-generated --json`, verifies all `docs/adr/ADR-WS-08*` and `ADR-WS-09*` links in `README.md` and `docs/provenance/REVIEW_LOG.md` resolve to real files, checks `web/src/home.ts` for banned ungrounded claims, and runs `web` typecheck when local `node_modules` exist. Logs NDJSON per `STD-E2E` to `target/e2e-logs/bridge_docs_sync/<utc>.ndjson`.

### Known answers and negative controls
Known answer: `README.md` gate table equals `registries/gates.toml` output byte-for-byte. Negative control: hand-editing one gate row in a scratch copy of `README.md` from `pending` to `PASS` causes `cargo xtask check-generated` to fail with exit 2. Determinism: D0.

## Considerations

- Apply `/de-slopify` discipline to any revised README prose: keep it crisp, factual, and direct.
- Do not delete `web/` (`AGENTS.md` Rule 6).

## References

`README.md`, `registries/gates.toml`, `docs/provenance/REVIEW_LOG.md`, `web/src/home.ts`, `web/README.md`, `crates/xtask/src/check_generated.rs`; `BD-002`, `BD-004`, `UBR-01`, `STD-E2E`.
