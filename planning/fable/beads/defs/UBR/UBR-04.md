---
key: "UBR-04"
title: "swarm & rch unblock: repair trj/ovh-b rch fleet, parallelize central verification lanes, drain 15 batch_pending roots, flush issues.jsonl"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "workspace", "delivery", "ops", "solid"]
parent: "WP-81"
deps: ["BD-001", "STD-E2E"]
needs: []
related: ["BD-004", "N38a-09", "UBR-01", "UBR-02", "UBR-03", "WP-81"]
gates: ["GATE-WS-01"]
plan_refs: ["AGENTS.md", "§36.7", "§41.2"]
---
## Background

Two operational bottlenecks currently paralyze parallel implementation on `main`:

1. **Degraded `rch` remote build fleet:** `rch status` on `2026-11-29` shows `trj` (the dual RTX 4090 GPU host required for `spark/frob-spark-cuda`, incumbent benchmarks, and Track-B CUDA world-model work) failing with `RCH_SOURCE_TOPOLOGY_INCOMPATIBLE` (`/Users/jemanuel/projects` vs `/data/projects`), `ovh-b` at disk critical (`RCH-E330`), and `ovh-a`/`omarchy`/`mminiold` unreachable — triggering 3,073 local fallback builds in 24 hours, which violates `AGENTS.md` Rule 1.
2. **Deadlocked Beads verification queue:** `.beads/policy.yaml` sets `verification_debt` soft cap 12 / hard cap 16 (`allow_bypass: false`). Live `.beads/beads.db` holds **15 `batch_pending` + 1 stale `in_progress` (`NFp4-01`, since Nov 27) = 16/16 (`at-hard`)**, completely blocking new agent claims! Worse, `br ready` returns only 9 non-implementation items (3 spec reviews + 6 epics) because the 15 `batch_pending` beads sit at the root of massive downstream fan-out (`N38a-09` blocks 205 beads, `N40-01` blocks 52 beads, `N38a-04` blocks 24 beads), and `.beads/issues.jsonl` has lagged behind `.beads/beads.db` due to `--no-auto-flush`, making `bv --robot-triage` stale.

## Scope

In:
- Diagnose and fix `rch` fleet configuration/health so `trj` accepts remote builds from macOS `/Users/jemanuel/projects` (via documented `rch` topology/path-mapping configuration, never bypassing access controls), clear scratch/target bloat on `ovh-b` (with owner-approved scratch cleanup under `${RCH_TARGET_BASE}`), and verify `rch status` reports healthy workers with zero local fallbacks during a workspace build.
- Centrally verify and close (or honestly reopen with failing test output) all 15 `batch_pending` beads strictly ordered by downstream fan-out (`N38a-09` [205] → `N40-01` [52] → `N38a-04` [24] → remaining 12) plus resolve stale `NFp4-01`.
- Scale the central verification workflow into **parallel per-crate verifier lanes** (isolated `${RCH_TARGET_BASE}/verify-<crate>` target dirs per `AGENTS.md` Rule 2) and, once parallel lanes are demonstrated green, raise `.beads/policy.yaml` `verification_debt` soft/hard limits from `12/16` to `24/32` while keeping `allow_bypass: false` and orchestrator-only closing intact.
- Establish a deterministic post-wave `br sync --flush-only` step in the orchestrator loop so `.beads/issues.jsonl` and `bv --robot-triage` stay strictly synchronized with `.beads/beads.db`.
- Add `scripts/e2e/bridge_fleet_and_verify.sh`.

Out: editing staging bead descriptions in `defs/` to weaken any acceptance criterion (every `batch_pending` bead closes ONLY when its real tests pass); deleting any non-scratch project files (`AGENTS.md` Rule 6).

## Technical approach

1. **`rch` fleet restoration (Rule 1, Rule 2, Rule 3):**
   - Run `rch doctor --json` / `rch status` to inspect exact worker path-mapping and disk state.
   - Fix `trj` source-topology mapping in `rch` config so macOS `/Users/jemanuel/projects/franken_robotics` maps cleanly to `trj`'s worker staging path, then verify with a real `cargo check -p frob-core --all-targets` dispatched to `trj` (asserting remote worker execution and zero `[RCH] local` fallback).
   - Run disk preflight (`sh scripts/lib/envelope.sh disk-preflight`) and clean stale cargo build artifacts in `ovh-b`'s `rch` target cache so `RCH-E330` clears.

2. **Fan-out-ordered `batch_pending` drain & work-ahead reconciliation:**
   - Query `br list --status batch_pending --json` and sort by downstream transitive fan-out using `bv --robot-insights` / `planning/fable/beads/tools/graph_check.py`.
   - For each bead (starting with `N38a-09`, `N40-01`, `N38a-04`), run the exact unit tests and E2E script named in its transition comment on isolated `${RCH_TARGET_BASE}/verify-<key>` under `frob_envelope_run` (Rule 4). Close via `br close <id> --reason "<exact command + pass counts>"` only when 100% pass; otherwise transition back to `open` with a concrete failure note.
   - Reconcile already-written work-ahead code (`BD-003`..`BD-024`) by running their real test suites and recording PASS in `DEPENDENCY_ADMISSION.md` / `registries/gates.toml` rather than rewriting working code.

3. **Parallel per-crate verification & JSONL flush discipline:**
   - Partition central verification across disjoint crate groups (`xtask`/`frob-core`, `frob-lie`/`frob-kir`/`frob-kernels`, `frob-scene`/`frob-cert`/`frob-verbs`, `frob-weights`/`frob-worldmodel`) with isolated target dirs so multiple `rch` workers verify simultaneously without lock contention.
   - Run `br sync --flush-only` after every drain wave and verify `br stats --json` matches `issues.jsonl` line counts and `bv --robot-triage` surfaces concrete implementation tasks.

## Acceptance criteria

- [ ] `rch status` shows `trj` healthy and passing a remote `cargo check -p frob-core` with zero `[RCH] local` fallback, and `ovh-b` clear of `RCH-E330`.
- [ ] All 15 `batch_pending` beads from the 2026-11-29 backlog (starting with `N38a-09`, `N40-01`, `N38a-04`) are either honestly closed with cited test output or honestly returned to `open` with exact failure logs; stale `NFp4-01` is resolved or handed off.
- [ ] `verification_debt` drops below soft cap (`<= 12` prior to cap adjustment, then `24/32` with `allow_bypass: false` once parallel lanes are verified) and `br ready --json` exposes unblocked M0/M1/Nexar/WSP implementation tasks.
- [ ] `br sync --flush-only` completes cleanly, `br dep cycles` returns empty, and `bv --robot-triage` agrees with `br stats` on open/closed/ready counts.

## Test plan

### Unit tests
- `scripts/lib/tests/envelope_test.sh` (disk preflight and isolated target-dir contract pass 15/15).
- Verify `.beads/policy.yaml` parses cleanly via `br doctor` / `br config list` and retains `allow_bypass: false`.

### End-to-end script and logging
`scripts/e2e/bridge_fleet_and_verify.sh`: runs `rch status`, dispatches a pinned `cargo check -p frob-core` with isolated `CARGO_TARGET_DIR` (asserting remote offload and zero `[RCH] local`), checks `br stats --json` (`verification_debt` below hard cap and `br ready --json` contains non-epic implementation tasks), checks `br dep cycles` (empty), and compares `.beads/issues.jsonl` count with `br list --all --json`. Logs NDJSON per `STD-E2E` to `target/e2e-logs/bridge_fleet_and_verify/<utc>.ndjson`.

### Known answers and negative controls
Known answers: `br dep cycles` = 0; `allow_bypass = false`; `trj` remote build exits 0 without `[RCH] local`. Negative controls: (a) a simulated `allow_bypass: true` in a scratch policy check is rejected by policy validation; (b) invoking `frob_envelope_run` with an absolute `/cargo` path is refused (`Rule 1`). Determinism: D0 for graph/policy checks.

## Considerations

- Never force-close any `batch_pending` bead without executing its tests (`AGENTS.md` Swarm rules: an honest reopen beats a false close).
- Never use bare `bv` — always pass `--robot-triage`, `--robot-insights`, or `--robot-plan`.

## References

`.beads/policy.yaml`, `AGENTS.md` (Rules 1–4, 7, Swarm rules), `scripts/lib/envelope.sh`, `planning/fable/beads/tools/graph_check.py`; `BD-004`, `N38a-09`, `STD-E2E`.
