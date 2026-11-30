---
key: "VERBS-wm"
title: "frob-verbs registry: cluster `wm`, nine rows (load, infer, audit-physics, probe-latent, dream-vs-referee, decode-check, rollout, head-refine, export-audit), with parity, e2e and schema-snapshot checks"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "tether", "worldmodel", "frob-verbs", "frob-worldmodel", "nexar", "frontier", "registry", "verb", "test"]
parent: "WP-83"
deps: ["BD-005", "NWM-REF", "UBR-01", "STD-E2E"]
needs: []
related: ["BD-022", "NJL-01", "NJL-02", "NJL-03", "NJL-04", "NJL-05", "UWM-01", "UWM-02", "UWM-03", "UWM-04", "UWM-05", "UWM-06", "UWM-08", "UWM-09", "UWM-10", "VERBS-weights"]
gates: ["GATE-TETHER-02", "GATE-WM-01"]
plan_refs: ["Appendix J (J.1, J.2, J.3, J.5)", "§32.6", "§32.12.3", "§32.21 (GATE-TETHER-02)"]
---
## Background

Every capability in FrankenRobotics is declared once in `registries/verbs.toml` (`frob-verbs`, Layer 6), generating the `frob` CLI, `frobd` daemon protocol, `frob-mcp` tools, JSON schemas, refusal tables, and `frob robot-docs` guide with parity by construction (`ADR-TETHER-01`, `NJL-01`, `GATE-TETHER-02`).

This bead is the authoritative registry of record for cluster **`wm`** (owner crate `frob-worldmodel`, Layer 4 rank 9, admitted by `ADR-WS-09`). It registers the nine World-Model verbs spanning world-model checkpoint admission, deterministic inference + latent caching, Ackermann/friction-circle physics-lawfulness auditing, SVD/ridge latent-physics probing, closed-loop visual embodied rollouts, horizon trust profiling against FrankenSim `f64` referee, latent-to-video cosmetic/causal disentanglement, hybrid gradient-trained head + WSP refinement, and reproducible privacy-safe partner audit export. Release facts in the rows below (window length, heads, model size) are HYPOTHESIS until the `wm.load` manifest states them; the handlers read them from the manifest.

## Scope

In: the nine `[[verb]]` entries for cluster `wm` in `registries/verbs.toml`; MCP tool names (`wm_*`); bounded task clusters (`wm-audit` and `wm-control`, each `<= 7` tools per `NJL-05`); golden help-schema snapshots under `fixtures/golden/verbs/wm/`; unit tests `cluster_wm`; and conformance script `scripts/e2e/verbs_wm.sh`.

Out: handler implementations (`UWM-01`..`UWM-06`; the `wm.rollout` handler is `UWM-10`'s); refusal code definitions (`NWM-REF`); general verb derivation rules (`NJL-01`); parity harness (`NJL-02`).

## Technical approach

**The nine rows of cluster `wm`:**

| Verb | Kind | First milestone | Tier | Capabilities | Output schema | Purpose |
|---|---|---|---|---|---|---|
| `wm.load` | `mutate` | M0 | S | `wm:write` | `frob.wm.load.out/1` | Verify license, SHA-256/BLAKE3 manifest, and `frob.authorization/1` flags to register a world-model bundle (`ModelWeightId`) out-of-tree |
| `wm.infer` | `run` | M0 | F | `wm:run` | `frob.wm.infer.out/1` | Run deterministic windowed inference (window length from the `wm.load` manifest; Track A worker or Track B `FrankenTorch`) emitting head outputs + content-addressed `.npz` latent cache |
| `wm.audit-physics` | `run` | M0 | F | `wm:run` | `frob.wm.audit-physics.out/1` | Score predicted trajectories/speeds/controls against exact Ackermann kinematics (`KA-266`) and friction-circle bounds ($\sqrt{a_x^2+a_y^2} \le \mu g$) |
| `wm.probe-latent` | `run` | M0 | F | `wm:run` | `frob.wm.probe-latent.out/1` | Run layer-by-layer SVD/ridge probes (frob-core `f64`) from latents $z_t$: mode `decode` (`UWM-02`: $R^2$ above the best trivial baseline for speed, yaw rate, curvature and longitudinal/lateral acceleration on real clips; $\mu$, mass and TTC on synthetic fixtures only), mode `causal` (`UWM-08`, M1: erasure and interchange interventions), mode `domain-gap` (`UWM-09`, M6: real-vs-render equivalence and ranking predictivity) |
| `wm.export-audit` | `run` | M0 | S | `wm:run`, `export:audit` | `frob.wm.export-audit.out/1` | Export a self-contained, privacy-redacted `frob.nexar.audit/1` reproducible partner bundle with `frob-verify` receipts |
| `wm.rollout` | `run` | M6 | F | `wm:run` | `frob.wm.rollout.out/1` | Execute closed-loop visual control (`Sensorium` RGB window → world-model backbone → Action Head → `frob-shield` → `Kinesis`/`Traction`) via `Controller` trait; handler `UWM-10` |
| `wm.dream-vs-referee` | `run` | M1 | F | `wm:run` | `frob.wm.dream-vs-referee.out/1` | Compare world-model latent/trajectory rollouts side-by-side with FrankenSim `f64` referee across 0.5 s–6.4 s to quantify physical trust horizon $\epsilon_{\text{phys}}(h)$ |
| `wm.decode-check` | `run` | M2 | F | `wm:run` | `frob.wm.decode-check.out/1` | Perturb latent neurons via Nexar's latent-to-video decoder to run G3 metamorphic cosmetic invariance (day→night) vs. causal physical sensitivity checks |
| `wm.head-refine` | `run` | M2 | F | `wm:run` | `frob.wm.head-refine.out/1` | Orchestrate the repair loop (`UWM-04`): baseline head → failing/passing `run.fork` pairs with an action-replay arm → `weights.xray` brief → `frob-weights` Algebraic WSP patch → `weights.eval` / `weights.promote` with a `frob-verify` receipt; `Nemesis`-sourced failures and blinded `eval.qualify` (M3) are not used at M2 |

**Chapter refusals per verb (plus `NJL-01` kind-appended surface codes):**
- `wm.load`: `["FROB-REF-511", "FROB-REF-512"]`
- `wm.infer`: `["FROB-REF-511", "FROB-REF-512", "FROB-REF-513", "FROB-REF-514", "FROB-REF-515", "FROB-REF-517"]`
- `wm.audit-physics`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-515"]`
- `wm.probe-latent`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-515"]`
- `wm.export-audit`: `["FROB-REF-512", "FROB-REF-518"]`
- `wm.rollout`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-514", "FROB-REF-515", "FROB-REF-517"]`
- `wm.dream-vs-referee`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-514", "FROB-REF-515"]`
- `wm.decode-check`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-515", "FROB-REF-516"]`
- `wm.head-refine`: `["FROB-REF-512", "FROB-REF-513", "FROB-REF-515"]`

**Representative TOML entry (`wm.audit-physics` — all 9 entries follow `NJL-01` field for field, with all `run` rows carrying `wait = { cli = "to-completion", mcp_ms = 5000, mcp_max_ms = 30000 }` and `--key` in every `run`/`mutate` example):**
```toml
[[verb]]
name = "wm.audit-physics"
cluster = "wm"
kind = "run"
tier = "F"
capabilities = ["wm:run"]
input_schema = "frob.wm.audit-physics.in/1"
output_schema = "frob.wm.audit-physics.out/1"
refusals = ["FROB-REF-512", "FROB-REF-513", "FROB-REF-515"]
idempotent = false
cost_model = "estimated: `--estimate` returns CPU core-seconds, GPU/worker seconds, memory and disk with a conformal interval"
first_milestone = "M0"
task_clusters = ["wm-audit"]
examples = ["frob wm audit-physics wm:nexar-1b --clips clips.toml --mu 0.85 --key wma-1 --json"]
owner = "frob-worldmodel"
purpose = "Score predicted trajectories, speeds and controls against exact Ackermann kinematics and friction-circle bounds"
wait = { cli = "to-completion", mcp_ms = 5000, mcp_max_ms = 30000 }
```

**Task-cluster sizing (`NJL-05` <= 7 tools per cluster):**
- `wm-audit` (5 tools): `wm.load`, `wm.infer`, `wm.audit-physics`, `wm.probe-latent`, `wm.export-audit`.
- `wm-control` (5 tools): `wm.load`, `wm.rollout`, `wm.dream-vs-referee`, `wm.decode-check`, `wm.head-refine`.
Both task clusters stay strictly `<= 7` tools!

## Acceptance criteria

- [ ] `registries/verbs.toml` holds exactly 9 entries with `cluster = "wm"` (1 `mutate`, 8 `run`), complete per `NJL-01`, valid examples, task clusters `<= 7`, and zero alias collisions (`NJL-04`).
- [ ] `frob-surface-diff parity --cluster wm` exits 0 across registry, CLI, and MCP (`wm_load` .. `wm_export_audit`).
- [ ] `frob wm <verb> --help --json` matches `fixtures/golden/verbs/wm/<verb>.help.json` byte-for-byte (D0); a planted renamed output property is caught as `breaking`.
- [ ] Every refusal code listed resolves in `registries/refusals.toml` (`NWM-REF` + `NJL-01`), misspelt flags return `FROB-REF-802` (exit 3), missing `--key` returns `FROB-REF-805` (exit 3), and unlinked M1/M2/M6 handlers return `FROB-REF-724` (exit 5).
- [ ] `scripts/e2e/verbs_wm.sh` passes and leaves a receipt for `record_gate` (`GATE-TETHER-02`).

## Test plan

### Unit tests
`cargo test -p frob-verbs --test cluster_wm`:
- `rows_present_exact_nine`: asserts exact 9 names, kinds, milestones, tiers, schemas, capabilities.
- `refusal_lists_match_nwm_ref_and_kind_rules`: asserts exact refusal sets; planted unraised code fails lint.
- `mcp_names_one_to_one_and_task_clusters_bounded`: asserts 9 distinct `wm_*` names and `len(task_cluster) <= 7`.
- `run_rows_have_six_common_properties_and_wait_bounds`: checks all six common properties and `sync_wait_ms = 30001` → `802`.
- `examples_parse_against_generated_cli`: verifies all 9 registry examples parse cleanly.

### End-to-end script and logging
`scripts/e2e/verbs_wm.sh` (header: `bead=VERBS-wm milestone=M0 labels=tether,verbs,worldmodel gates=GATE-TETHER-02,GATE-WM-01 seed=1 needs=cpu plants=alias,missing-row,renamed-field`): sources `STD-E2E` helper, runs `verbs_cluster_conformance wm` verifying capabilities, CLI/MCP parity, golden help snapshots, registry examples (or `FROB-REF-724` when absent), misspelt parameter (`802`), missing `--key` (`805`), single envelope, and zero exit 1. Logs NDJSON to `target/e2e-logs/verbs_wm/<utc>.ndjson`.

### Known answers and negative controls
Known answers: 9 verbs (1 `mutate`, 8 `run`); exact MCP mapping; exit-code table `KA-755`. Negative controls: planted alias spelling; planted missing MCP tool; planted renamed output property. Determinism: D0 byte-identical schemas and snapshots.

## Considerations

- `wm.export-audit` carries `export:audit` beside `wm:run` obeying `BD-258`'s `export:*` scope rule, and enforces `private:*` privacy quarantine (`FROB-REF-518`).
- M0 registers all 9 rows so `UWM-01`/`UWM-02` ship real CLI/MCP surfaces for release day (the expected early-December release, date not confirmed) while `wm.dream-vs-referee` returns `FROB-REF-724` until `UWM-03` (M1) lands, `wm.decode-check` and `wm.head-refine` until `UWM-04` (M2) lands, and `wm.rollout` until `UWM-10` (M6) lands: closed-loop rollout on rendered pixels needs the RGB policy camera `N20a-28`, so its first milestone is M6.

## References

`NJL-01`, `NJL-02`, `NJL-04`, `NJL-05`, `VERBS-policy`, `VERBS-weights`, `NWM-REF`, `UBR-01`, `BD-022`, `STD-E2E`; `GATE-TETHER-02`, `KA-755`.
