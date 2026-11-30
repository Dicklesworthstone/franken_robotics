# ADR-WS-08: Convert Per-Crate LoC Caps to Informational-Only Telemetry

**Status:** Accepted  
**Date:** 2026-11-29  
**Bead:** `UBR-01` (`WP-81`)  
**Decision Owner:** Project owner (Jeffrey)

## Context

`crates/xtask/src/check_contracts.rs` previously enforced hard per-crate line-of-code (LoC) budgets (`RULE_CAP_OVER_115 = "cap.over-115"`, exiting `2` whenever a crate exceeded 115% of its planning-era `cap_kloc` estimate). As of 2026-11-29, real implementation + exhaustive unit/property/conformance test density pushed three core crates past 115% (`xtask`, `frob-conformance`, `frob-core`), causing `cargo xtask check-contracts` and `scripts/precommit.sh` to fail on line count even when every contract section, schema, layering invariant, and test passed.

## Decision

1. **Remove hard LoC-cap failures completely.** `check-contracts` continues to count exact non-generated and generated Rust lines per crate and workspace totals, and continues to emit `crates`, `watch`, `over_115`, `loc_telemetry` (per crate: `lines`, `cap_kloc`, `ratio_pct`, `advisory_over_115`), `workspace_total`, and `cap_enforcement = "informational-only (ADR-WS-08)"` inside `frob.xtask.report/1` `facts`. It no longer pushes `RULE_CAP_OVER_115` into `findings` and never exits non-zero solely due to line count.
2. **Preserve all structural contract and crate-sprawl checks.** All ten mandatory `CONTRACT.md` sections, `contract.toml` schema/layer/refusal/gate/safe-mode validation, `tests/conformance.rs` existence, `ADR-WS-01` closed crate-map admission, `L-1`/`L-3`/`L-10`/`L-11` layering checks, `check-deps`, `check-unsafe`, `check-generated`, and `check-stack` remain hard-failing gates.
3. **Keep `RULE_CAP_OVER_115` registered in `OWNED_RULES`** as a retired/informational identifier so rule-ownership tables remain backward compatible and no other check can reuse `"cap.over-115"`.

## Rejected Alternatives

- **Repeatedly bumping `cap_kloc` numbers every sprint:** Pure process ceremony (`AGENTS.md` Rule 11) that discourages thorough inline unit tests and wastes engineering turns negotiating arbitrary kLoC ceilings.
- **Deleting line counting altogether:** Loses useful visibility into process-vs-product code ratios (`facts.crates` and `facts.workspace_total` remain cheap, D0 deterministic telemetry).

## Verification

- `cargo test -p xtask --test check_contracts` verifies that a crate at 115%+ of its nominal `cap_kloc` exits `0` with `facts.over_115` populated, while a missing `CONTRACT.md` section still exits `2`.
- `scripts/e2e/bridge_contracts_and_map.sh` runs those tests (the planted missing section, reverse `frob-weights -> frob-worldmodel` edge and `frob-dyn -> frob-worldmodel` edge are refused in synthetic scratch workspaces), then runs `check-contracts` and `check-layers` on the live workspace and asserts exit `0` and `facts.loc_telemetry.<crate>.advisory_over_115 = true` for `xtask`, `frob-conformance` and `frob-core`.
