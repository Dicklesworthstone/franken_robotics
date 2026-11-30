---
key: "VERBS-weights"
title: "frob-verbs registry: cluster `weights`, nine rows (inspect, xray, dormant, patch, compose, diff, bisect, eval, promote), with parity, e2e and schema-snapshot checks"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "tether", "wsp", "frob-verbs", "frob-weights", "frontier", "registry", "verb", "test"]
parent: "WP-82"
deps: ["BD-005", "N37-REF", "NWSP-REF", "UBR-01", "STD-E2E"]
needs: []
related: ["BD-022", "NJL-01", "NJL-02", "NJL-03", "NJL-04", "NJL-05", "UWSP-01", "UWSP-02", "UWSP-03", "UWSP-04", "VERBS-wm"]
gates: ["GATE-TETHER-02", "GATE-WSP-01"]
plan_refs: ["Appendix J (J.1, J.2, J.3, J.5)", "§32.6", "§32.12.3", "§32.21 (GATE-TETHER-02)"]
---
## Background

Every capability in FrankenRobotics is declared once in `registries/verbs.toml` (`frob-verbs`, Layer 6), from which the `frob` CLI, `frobd` daemon protocol, `frob-mcp` tool definitions, input/output JSON schemas, refusal tables, and `frob robot-docs` guide are mechanically generated (`ADR-TETHER-01`, `NJL-01`). Gate `GATE-TETHER-02` checks that the registry, CLI, and MCP surfaces match with zero drift.

This bead is the authoritative registry of record for cluster **`weights`** (owner crate `frob-weights`, Layer 4 rank 8, admitted by `ADR-WS-09`). It registers the nine Algebraic Weight-Space Programming verbs that allow offline frontier coding agents and human engineers to inspect SafeTensors checkpoints, extract compact counterfactual X-Rays, scan stratified neuron dormancy, author algebraically projected surgical patches (`.fwpatch`), compose/diff/bisect patch stacks, evaluate patches against paired anytime-valid e-processes + exploit detectors, and promote passing patches with offline `frob-verify` audit receipts.

**Critical design rule (`§6.3`):** None of these nine verbs runs an LLM inside a control loop. Every verb operates strictly offline on immutable content-addressed SafeTensors artifacts (`WeightId` = `w:<blake3>`), returning one `frob.envelope/1` with `ClaimProduct` and constant-`false` no-authorization flags (`execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`).

## Scope

In: the nine `[[verb]]` entries for cluster `weights` in `registries/verbs.toml`; MCP tool names (`weights_*`); task-cluster assignment (`wsp-surgery`, 6 tools, and `wsp-lineage`, 4 tools, each within `NJL-05`'s <= 7-tool cluster cap); golden help-schema snapshots under `fixtures/golden/verbs/weights/`; unit tests `cluster_weights`; and conformance script `scripts/e2e/verbs_weights.sh`.

Out: handler implementations (`UWSP-01`..`UWSP-04`); refusal definitions (`NWSP-REF`); general verb derivation rules (`NJL-01`); parity harness (`NJL-02`).

## Technical approach

**The nine rows of cluster `weights`:**

| Verb | Kind | First milestone | Tier | Capabilities | Output schema | Purpose |
|---|---|---|---|---|---|---|
| `weights.inspect` | `read` | M0 | S | `weights:read` | `frob.weights.inspect.out/1` | Inspect SafeTensors or `.fwpatch` tensors, dtypes, `WeightId`, `frob.digests/1`, and `frob.authorization/1` flags |
| `weights.diff` | `read` | M0 | S | `weights:read` | `frob.weights.diff.out/1` | Compute exact tensor-wise delta stats (`% params modified`, $\|\Delta W\|_F$, max abs/ULP delta, lineage) between two `WeightId`s |
| `weights.xray` | `run` | M0 | F | `weights:run` | `frob.weights.xray.out/1` | Compute counterfactual latent diff $\Delta z_t$, its top-$k$ singular vectors (the crate's own Jacobi SVD), action-head Jacobian conditioning SVD, and optional <4 KB `agent-brief` |
| `weights.dormant` | `run` | M0 | F | `weights:run` | `frob.weights.dormant.out/1` | Scan action heads and MLP blocks across stratified regimes to emit a signed dormancy receipt of safe candidate neurons |
| `weights.patch` | `mutate` | M0 | F | `weights:write` | `frob.weights.patch.out/1` | Apply a typed surgical operator (`DormantNeuronInject`, `SafeResidualSlot`, `RankKCausalEdit`, `NeuronSteerClamp`, `AnalyticalWeightCompile`) with Tikhonov $P_\lambda$, Dual Symmetry, cosmetic-twin, and ULP guards to emit a `.fwpatch` + patched `WeightId` |
| `weights.compose` | `mutate` | M0 | F | `weights:write` | `frob.weights.compose.out/1` | Compose two or more `.fwpatch` files onto a parent `WeightId` with orthogonality and cumulative anchor-conflict detection |
| `weights.bisect` | `run` | M0 | F | `weights:run` | `frob.weights.bisect.out/1` | Binary-search (`O(log N)`) a stack of composed `.fwpatch` edits to isolate the exact offending patch causing a regression |
| `weights.eval` | `run` | M1 | F | `weights:run` | `frob.weights.eval.out/1` | Run the 5-stage anti-bricking gauntlet on a patched `WeightId` through the platform's stage owners (paired anytime-valid e-process, weight-specific detectors with the ten exploitation detectors through `eval.detect`, referee sample, blinded qualification), labelling any interim stage |
| `weights.promote` | `mutate` | M1 | F | `weights:write` | `frob.weights.promote.out/1` | Promote a gauntlet-passing `.fwpatch` onto the active protected-anchor bank and emit an offline-checkable `frob-verify` (`weight-patch-audit`) bundle |

**Chapter refusals per verb (plus `NJL-01` kind-appended surface codes 720, 723, 724, 802; 701–704, 761, 803, 805, 808 for `run`; 725, 803, 804, 805 for `mutate`; 734, 828 for file paths; 891–893 for canonical artifacts):**
- `weights.inspect`: `["FROB-REF-503", "FROB-REF-816", "FROB-REF-832"]`
- `weights.diff`: `["FROB-REF-503", "FROB-REF-816", "FROB-REF-832"]`
- `weights.xray`: `["FROB-REF-503", "FROB-REF-816", "FROB-REF-832"]`
- `weights.dormant`: `["FROB-REF-503", "FROB-REF-507", "FROB-REF-816", "FROB-REF-832"]`
- `weights.patch`: `["FROB-REF-503", "FROB-REF-504", "FROB-REF-505", "FROB-REF-507", "FROB-REF-508", "FROB-REF-509", "FROB-REF-510", "FROB-REF-816", "FROB-REF-832"]`
- `weights.compose`: `["FROB-REF-503", "FROB-REF-504", "FROB-REF-505", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"]`
- `weights.bisect`: `["FROB-REF-503", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"]`
- `weights.eval`: `["FROB-REF-503", "FROB-REF-505", "FROB-REF-816", "FROB-REF-832"]`
- `weights.promote`: `["FROB-REF-503", "FROB-REF-505", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"]`

`FROB-REF-832` (`N37-REF`: a checkpoint or `.fwpatch` over the bounded reader's caps) is on every row because every verb reads one through `UWSP-01`'s reader, which also raises `FROB-REF-828` (already appended to file-path parameters by `NJL-01` variation 9). `FROB-REF-816` (`N37-REF`: authorization flags missing on a file this system wrote, or not the literal `false`) is on every row for the same reason: the reader checks the flags with `frob_core::auth::check_carried`. `weights.patch` runs `UWSP-02`'s admissibility check, whose refusal is `FROB-REF-509` (`reason` `chiral-channel` or `undeclared-channel`, `NWSP-REF`).

**Representative TOML entry (`weights.patch` — all 9 entries follow `NJL-01` field for field, with `run` rows carrying `wait = { cli = "to-completion", mcp_ms = 5000, mcp_max_ms = 30000 }` and all `run`/`mutate` examples carrying `--key`):**
```toml
[[verb]]
name = "weights.patch"
cluster = "weights"
kind = "mutate"
tier = "F"
capabilities = ["weights:write"]
input_schema = "frob.weights.patch.in/1"
output_schema = "frob.weights.patch.out/1"
refusals = ["FROB-REF-503", "FROB-REF-504", "FROB-REF-505", "FROB-REF-507", "FROB-REF-508", "FROB-REF-509", "FROB-REF-510", "FROB-REF-816", "FROB-REF-832"]
idempotent = false
cost_model = "static: bounded CPU f64 tensor projection in frob-weights and SafeTensors write"
first_milestone = "M0"
task_clusters = ["wsp-surgery"]
examples = ["frob weights patch w:0000 --spec patch.json --anchor-bank anchors.safetensors --key wp-1 --json"]
owner = "frob-weights"
purpose = "Apply a typed algebraically guarded weight patch to emit a canonical .fwpatch and patched WeightId"
```

**Task-cluster sizing (`NJL-05` <= 7 tools per cluster):**
- `wsp-surgery` (6 tools): `weights.inspect`, `weights.xray`, `weights.dormant`, `weights.patch`, `weights.eval`, `weights.promote`.
- `wsp-lineage` (4 tools): `weights.inspect`, `weights.diff`, `weights.compose`, `weights.bisect`.
Neither task cluster exceeds 7 tools!

**Unimplemented milestone behavior:** Any verb whose handler is not yet linked returns one `frob.envelope/1` with `FROB-REF-724` (exit 5) on both CLI and MCP and is listed absent by `frob capabilities --json`.

## Acceptance criteria

- [ ] `registries/verbs.toml` holds exactly 9 entries with `cluster = "weights"` (2 `read`, 4 `run`, 3 `mutate`), each complete per `NJL-01`, with valid examples and task clusters of size `<= 7`; alias lint (`NJL-04`) finds zero collisions.
- [ ] `frob-surface-diff parity --cluster weights` exits 0 across registry, CLI, and MCP (`tools/list` yields `weights_inspect` .. `weights_promote` with zero diffs).
- [ ] `frob weights <verb> --help --json` matches `fixtures/golden/verbs/weights/<verb>.help.json` byte-for-byte on two runs, debug and release (D0); a planted renamed output property is caught as `breaking`.
- [ ] Every refusal listed on every row exists in `registries/refusals.toml` (`NWSP-REF`, `FROB-REF-816` and `FROB-REF-832` from `N37-REF`, + `NJL-01` kind codes), a misspelt flag returns `FROB-REF-802` (exit 3), and a `run`/`mutate` call missing `--key` returns `FROB-REF-805` (exit 3) once admission is active.
- [ ] `scripts/e2e/verbs_weights.sh` runs all 9 verbs and writes a valid receipt (`record_gate` records `GATE-TETHER-02` in an independent review session).

## Test plan

### Unit tests
`cargo test -p frob-verbs --test cluster_weights`:
- `rows_present_exact_nine`: verifies all 9 names, kinds, tiers, milestones, schemas, and capabilities.
- `refusal_lists_match_nwsp_ref_and_kind_rules`: asserts exact union of chapter codes (including `816` and `832` on all nine rows) + `NJL-01` appended codes; planted unraised code fails lint.
- `mcp_names_one_to_one_and_task_clusters_bounded`: asserts 9 distinct `weights_*` tool names and `len(task_cluster) <= 7`.
- `run_rows_have_six_common_properties_and_wait_bounds`: checks `sync_wait_ms`, `idempotency_key` (`x-frob-key: "required"`), `budget`, `estimate_only`, `on_cancel`, `envelope_scope`; asserts `sync_wait_ms = 30001` refuses with `802`.
- `examples_parse_against_generated_cli`: parses all 9 example strings against the generated CLI table.

### End-to-end script and logging
`scripts/e2e/verbs_weights.sh` (header: `bead=VERBS-weights milestone=M0 labels=tether,verbs,wsp gates=GATE-TETHER-02,GATE-WSP-01 seed=1 needs=cpu plants=alias,missing-row,renamed-field`): sources `STD-E2E` helper and runs `verbs_cluster_conformance weights` — checking `frob capabilities --json`, `frob-surface-diff parity --cluster weights`, `frob-surface-diff snapshot --check --cluster weights`, each verb's registry example (expecting result or `FROB-REF-724` matching capabilities), misspelt parameter (`FROB-REF-802`, exit 3), missing `--key` on `run`/`mutate`, single envelope per call, and zero exit 1. Logs NDJSON to `target/e2e-logs/verbs_weights/<utc>.ndjson`.

### Known answers and negative controls
Known answers: 9 verbs (2 `read`, 4 `run`, 3 `mutate`); exact MCP name mapping; exit-code table `KA-755`. Negative controls: planted alias spelling (build fails alias lint); planted missing MCP tool (`missing_mcp` non-empty); planted renamed output field (snapshot check flags `breaking`). Determinism: D0 byte-identical schemas and snapshots across runs and OSes.

## Considerations

- Keeping `VERBS-weights` in M0 lets `UWSP-01..03` expose real CLI/MCP verbs immediately for the partner's open-weights release, expected in early December (date not confirmed), while `weights.eval` and `weights.promote` cleanly answer `FROB-REF-724` until `UWSP-04` lands in M1.
- Scope naming obeys `BD-258` (`weights:read`, `weights:run`, `weights:write`).
- The admissibility refusal of `weights.patch` is `NWSP-REF`'s `509` (M0, a dependency), so no row of this cluster waits on a registry of a later milestone.

## References

`NJL-01`, `NJL-02`, `NJL-04`, `NJL-05`, `VERBS-policy`, `NWSP-REF`, `N37-REF` (`FROB-REF-816`, `FROB-REF-832`), `UBR-01`, `BD-022`, `STD-E2E`; `GATE-TETHER-02`, `INV-TETHER-01`, `INV-TETHER-02`, `KA-755`.
