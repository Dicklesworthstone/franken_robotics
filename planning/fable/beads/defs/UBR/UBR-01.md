---
key: "UBR-01"
title: "xtask: ADR-WS-08 (lift hard LoC-cap failures to telemetry) and ADR-WS-09 (register frob-weights L4r8, frob-worldmodel L4r9, controller inversion)"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "workspace", "xtask", "solid"]
parent: "WP-81"
deps: ["BD-001", "BD-005", "STD-E2E"]
needs: []
related: ["BD-003", "BD-004", "N22a-01", "N34-06", "UWSP-01", "UWM-01", "WP-81", "WP-82", "WP-83"]
gates: ["GATE-WS-01", "GATE-WS-02"]
plan_refs: ["AGENTS.md", "§34.2", "§34.3", "§34.6"]
---
## Background

Two workspace governance blockers currently stop `cargo xtask check-contracts` and prevent adding the Nexar 1B World Model (`frob-worldmodel`) and Algebraic Weight-Space Programming (`frob-weights`) crates:

1. **Hard LoC-cap failure (`RULE_CAP_OVER_115`):** In `crates/xtask/src/check_contracts.rs` (lines 361–379), any crate whose line count exceeds 115% of its original planning estimate emits an error-level `Finding` (`RULE_CAP_OVER_115`), causing `check-contracts` and `scripts/precommit.sh` to exit 2. As of 2026-11-29 three core crates fail this check (`xtask` at 520%, `frob-conformance` at 411%, `frob-core` at 203%). On 2026-11-29 the project owner explicitly lifted LoC budgets: line counts must remain observable telemetry (`facts`) so bloat is visible, but must **never** fail `check-contracts`, `check-all`, or `precommit.sh`.
2. **Closed crate map (`ADR-WS-01`) and L-10 inversion register:** `crates/xtask/src/crate_map.rs` enforces a closed 43-crate map (`ADR-WS-01.unlisted-crate`) and `crates/xtask/src/check_layers.rs` enforces strict layer (`L-1.upward`), intra-layer rank (`L-1.rank`), two-planes (`L-11.controller-in-compute-plane`), and inversion (`L-10.unlisted-implementor`) rules. Both `frob-weights` and `frob-worldmodel` have distinct dependency boundaries (`frankentorch` + `franken_numpy` tensor algebra vs. external video world-model IPC/GPU runtime) and must be formally admitted via an ADR before their crate directories can exist without tripping `check-layers`.

Note on ADR numbering: `ADR-WS-01` through `ADR-WS-07` are already assigned (`ADR-WS-06` is `N34-27` format rows; `ADR-WS-07` is `N34x-01` fork-service inversion). Therefore these two decisions take the next sequential numbers: **`ADR-WS-08`** and **`ADR-WS-09`**.

## Scope

In:
- `docs/adr/ADR-WS-08-loc-cap-informational.md`: formal decision record lifting hard LoC-cap failures (`RULE_CAP_OVER_115` and any hard >100% cap error) while retaining per-crate and total LoC telemetry in `check-contracts` JSON `facts`, and keeping `ADR-WS-01` crate-sprawl rules intact.
- `docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md`: formal decision record admitting `frob-weights` (`crates/frob-weights`, `Layer::Core(4)`, rank 8, tier `F`, distinct `FrankenTorch`/`FrankenNumPy` algebraic weight-surgery boundary) and `frob-worldmodel` (`crates/frob-worldmodel`, `Layer::Core(4)`, rank 9, tier `F`, distinct external/native video world-model boundary), plus admitting `frob-worldmodel` as an allowed implementor of `frob_dyn::loop_traits::Controller` in the L-10 inversion register.
- Code changes in `crates/xtask/src/check_contracts.rs`, `crates/xtask/src/crate_map.rs`, `crates/xtask/src/inversions.rs` (when the `controller` row exists or via the row-registration contract), and `registries/subsystems.toml`.
- Updated unit tests in `crates/xtask` and E2E script `scripts/e2e/bridge_contracts_and_map.sh`.

Out: creating `crates/frob-weights` (`UWSP-01`) or `crates/frob-worldmodel` (`UWM-01`); fixing `scripts/precommit.sh` (`UBR-02`); changing `frob-verbs` default features (`UBR-03`).

## Technical approach

1. **Informational-only LoC telemetry (`ADR-WS-08`, `crates/xtask/src/check_contracts.rs`):**
   - Retain line-counting computation (`non_blank_non_comment_loc` and ratio against `cap_kloc` where defined) and emit it in `CheckOutcome.facts` under `loc_telemetry.<crate>` (`lines`, `cap_kloc`, `ratio_pct`, `advisory_over_115: bool`).
   - Stop pushing `RULE_CAP_OVER_115` into `findings` (which forces exit 2). Preserve `RULE_CAP_OVER_115` constant (deprecated/informational) or telemetry flag so downstream parsers do not panic, and ensure ALL real structural contract checks (`CONTRACT.md` ten sections, `contract.toml` validity, evidence ceilings, `no-authorization` clauses, forbidden `unsafe` policy) still hard-fail with exit 2.
   - Update existing `xtask` unit tests that asserted `RULE_CAP_OVER_115` caused a hard failure so they assert (a) exit 0 with `advisory_over_115 = true` in `facts`, and (b) missing `CONTRACT.md` section still exits 2!

2. **Layer 4 rank 8 & rank 9 admission (`ADR-WS-09`, `crates/xtask/src/crate_map.rs`):**
   - Add two counted rows to `CRATE_MAP` (moving the counted table cleanly from 43 → 45 crates, citing `Reason::Adr` and `adr: Some("docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md")`):
     - `frob-weights`: `dir = "crates/frob-weights"`, `layer = Layer::Core(4)`, `rank = 8`, `tiers = F`, `chapters = &["WP-82"]`, `cap_kloc = 0` (informational / uncapped per `ADR-WS-08`).
     - `frob-worldmodel`: `dir = "crates/frob-worldmodel"`, `layer = Layer::Core(4)`, `rank = 9`, `tiers = F`, `chapters = &["WP-83"]`, `cap_kloc = 0`.
   - **Why Layer 4 ranks 8 & 9 (exact `L-1` & `L-11` proof):**
     - `frob-weights` (L4r8) can depend on Layers 0–3 (`frob-core`, `frob-lie`, `frob-algebra`, `frob-kernels`, `frob-dyn`, `frob-sense`) and Layer 4 ranks 1–7 (`frob-spec`, `frob-control`, `frob-analyze`, `frob-learn`, `frob-arena`, `frob-opt`), while Layer 5 (`frob-shield`, `frob-autopsy`, `frob-nemesis`, `frob-ground`, `frob-mission`) and Layer 6 (`frob-chronicle`, `frob-verbs`) can depend on `frob-weights`.
     - `frob-worldmodel` (L4r9) strictly follows `frob-weights` (L4r8), so `frob-worldmodel -> frob-weights` satisfies `L-1.rank` (`8 < 9`) while forbidding `frob-weights -> frob-worldmodel` (`9 >= 8`)!
     - Neither crate sits in Layers 1–3, satisfying `L-11` (no controllers in compute plane).
     - `frob-cert` (L6r1) remains strictly std-only with zero dependency on `frob-weights` or `frob-worldmodel`.
   - Note: `check-layers` only enforces `ADR-WS-01.unlisted-crate` for workspace members that exist on disk; unbuilt planned rows in `CRATE_MAP` (just like the 31 existing unbuilt rows) remain valid placeholders until `UWSP-01` and `UWM-01` create their crate directories.

3. **L-10 Inversion & Subsystem Registration (`ADR-WS-09`):**
   - Register two subsystem entries in `registries/subsystems.toml` (or attach `frob-weights` and `frob-worldmodel` under documented handles `Weights` / `WorldModel` consistent with `xtask check-generated`).
   - Document in `ADR-WS-09` that when `N22a-01` lands the `controller` row in `crates/xtask/src/inversions.rs`, `frob-worldmodel` is admitted beside `frob-control` and `frob-learn` as an allowed implementor of `frob_dyn::loop_traits::Controller` (citing `ADR-WS-09`). If `crates/xtask/src/inversions.rs` already contains the `controller` row when this bead runs, append `"frob-worldmodel"` to its `allowed_implementors` in the same commit; otherwise `UWM-03` appends it when implementing the trait.

## Acceptance criteria

- [ ] `docs/adr/ADR-WS-08-loc-cap-informational.md` and `docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md` exist with decision, rationale, rejected alternatives, and verification commands.
- [ ] `cargo xtask check-contracts` exits 0 on crates exceeding 115% of legacy `cap_kloc` (including `xtask`, `frob-conformance`, `frob-core`), emits `loc_telemetry` in its JSON `facts`, and still exits 2 when a `CONTRACT.md` section is missing or invalid.
- [ ] `CRATE_MAP` includes `frob-weights` (`Layer::Core(4)`, rank 8) and `frob-worldmodel` (`Layer::Core(4)`, rank 9) citing `ADR-WS-09`; `check-layers` admits `frob-worldmodel -> frob-weights`, refuses `frob-weights -> frob-worldmodel` with `L-1.rank`, and refuses `frob-dyn -> frob-worldmodel` with `L-1.upward`.
- [ ] `cargo test -p xtask` passes all `crate_map`, `check_layers`, and `check_contracts` unit tests with zero warnings.

## Test plan

### Unit tests
In `crates/xtask`:
- `check_contracts::loc_over_115_emits_telemetry_and_exits_zero`: synthetic crate at 300% of legacy cap passes `check-contracts` (0 findings) with `advisory_over_115 == true` in `facts`.
- `check_contracts::missing_contract_section_still_fails`: negative control — removing one of the ten `CONTRACT.md` sections still fails with exit 2.
- `crate_map::admits_weights_l4r8_and_worldmodel_l4r9`: asserts both rows exist with exact dirs, layers, ranks, and `ADR-WS-09` reference.
- `check_layers::worldmodel_depends_on_weights_allowed`: synthetic edge `frob-worldmodel -> frob-weights` produces 0 findings.
- `check_layers::weights_depends_on_worldmodel_refused_l1_rank`: planted reverse edge fails with `L-1.rank`.
- `check_layers::compute_plane_to_worldmodel_refused_l1_upward`: planted `frob-dyn -> frob-worldmodel` fails with `L-1.upward`.

### End-to-end script and logging
`scripts/e2e/bridge_contracts_and_map.sh`: runs `cargo xtask check-contracts --json` and `cargo xtask check-layers --json` on the live workspace (verifying exit 0 and `loc_telemetry` presence for `xtask`, `frob-conformance`, `frob-core`), then plants (a) a missing `CONTRACT.md` section and (b) a reverse `frob-weights -> frob-worldmodel` edge in a temporary scratch copy (inside `${TMPDIR:-/tmp}`) and asserts refusal exit 2 with the exact rule codes. Sources `STD-E2E` helper and logs NDJSON to `target/e2e-logs/bridge_contracts_and_map/<utc>.ndjson` with `ts`, `script`, `bead`, `step`, `cmd`, `exit`, `wall_ms`, `loc_telemetry` summary, planted control assertions, and `summary`.

### Known answers and negative controls
Known answers: `frob-weights` at `(Layer::Core(4), rank 8)`, `frob-worldmodel` at `(Layer::Core(4), rank 9)`, `CRATE_MAP` counted rows = 45. Negative controls: missing `CONTRACT.md` section (must exit 2); planted unlisted crate (must emit `ADR-WS-01.unlisted-crate`); planted `frob-weights -> frob-worldmodel` edge (must emit `L-1.rank`). Determinism: D0 (sorted findings and JSON facts byte-identical across runs).

## Considerations

- Do not remove `ADR-WS-01` (closed crate map) or `L-1`/`L-10`/`L-11` checks; only hard LoC-cap failure is lifted (`ADR-WS-08`).
- Check `git log -n 5 crates/xtask` before editing to respect concurrent swarm changes (e.g., `8cd18874`) and reserve files via Agent Mail.

## References

`crates/xtask/src/check_contracts.rs`, `crates/xtask/src/crate_map.rs`, `crates/xtask/src/check_layers.rs`, `crates/xtask/src/inversions.rs`, `registries/subsystems.toml`, `docs/adr/ADR-WS-01.md`; `N34-06`, `N22a-01`, `STD-E2E`.
