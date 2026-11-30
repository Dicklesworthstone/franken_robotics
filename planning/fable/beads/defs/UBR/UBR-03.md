---
key: "UBR-03"
title: "frob-verbs & airlock boundary: decouple default features from frob-fsim/referee, re-lock Cargo.lock, update kill-fsim ledger"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "workspace", "airlock", "frob-verbs", "frob-fsim", "solid"]
parent: "WP-81"
deps: ["BD-001", "BD-005", "STD-E2E"]
needs: []
related: ["BD-004", "BD-006", "BD-007", "BD-022", "BD-038", "FD-FSIM-08", "UBR-01", "UBR-02", "WP-81"]
gates: ["GATE-WS-01", "INT-FSIM-01", "INT-FSIM-18"]
plan_refs: ["AGENTS.md", "§33.4", "§33.10 (KILL-FSIM)", "§32.3 (ADR-TETHER-02)"]
---
## Background

On 2026-11-29, `cargo metadata --locked --offline` and all six `cargo xtask` checks failed on `main` (exit 101: `cannot update the lock file Cargo.lock because --locked was passed`) and clean-HEAD workspace checks failed with `E0583` (`fs-mbd-material` missing `lowering_services.rs` in `../frankensim`, which had 230 dirty files). Because `crates/frob-verbs/Cargo.toml` currently enables `frob-fsim/referee` inside its **default features**, every build of `xtask`, `frob-verbs`, `frob-cli`, `frob-weights`, or `frob-worldmodel` pulls in the entire volatile `../frankensim` `fs-mbd` graph and breaks whenever another agent edits `../frankensim`.

Under `ADR-TETHER-02`, `frob-verbs` must remain decoupled from volatile physics/airlock crates when serving registry/schema/operator/non-referee verbs, and under `AGENTS.md` Rule 10, sibling drift is never fixed by rewinding a sibling checkout — it is classified by `cargo xtask check-stack` (`N33a-04`), tracked honestly in `docs/delivery/kill-fsim/ledger.toml`, and defended via feature decoupling plus `BD-038`'s `frob-fsim-worker` remote isolation.

## Scope

In:
- Decouple `crates/frob-verbs/Cargo.toml` default features from `frob-fsim/referee`: set `default = ["handlers"]` (including operator, registry, schema, weights, and worldmodel handlers that need no `frob-fsim/referee`), and put in-process FrankenSim referee simulation behind an explicit opt-in feature `referee = ["dep:frob-fsim", "frob-fsim/referee"]` (enabled by `frob-cli` when `--features referee` is passed and by referee conformance suites).
- Ensure `frob sim run` returns `FROB-REF-724` (exit 5, capability absent in build) cleanly when built without `--features referee`, and runs the real G1 referee path when built with `--features referee`.
- Run `cargo xtask check-stack`, classify `../frankensim`'s off-pin state (`fast-forward` vs `divergence` per `N33a-04`) without rewinding `../frankensim`, coordinate clean sibling state via Agent Mail / upstream `FD-*` if dirty, and refresh `Cargo.lock` + stack receipt (`cargo xtask check-stack --write-receipt ...`) once `../frankensim` is clean.
- Append the honest 2026-11-26 to 2026-11-29 breakage & build-failure entries to `docs/delivery/kill-fsim/ledger.toml` (per §33.10 `KILL-FSIM` accounting rule).
- Verify `BD-038` (`frob-fsim-worker` remote mode) smoke path works cleanly as the airlock isolation backstop.
- Add `scripts/e2e/bridge_fsim_decouple.sh`.

Out: editing files inside `../frankensim` directly (handled strictly in `../frankensim` under its own `AGENTS.md` and `FD-FSIM-*` beads); implementing M1 contact physics (`frob-dyn`, `frob-contact`).

## Technical approach

1. **Feature decoupling (`crates/frob-verbs/Cargo.toml` & `src/`):**
   - Audit `crates/frob-verbs/Cargo.toml` and every `#[cfg(feature = "referee")]` call site in `crates/frob-verbs/src/handlers/`.
   - Ensure `default = ["handlers"]` compiles `frob-verbs`, `xtask`, `frob-cli --no-default-features`, `frob-weights`, and `frob-worldmodel` with **zero** Cargo dependency edge to `fs-mbd` or `frob-fsim/referee` (verified via `cargo tree -p frob-verbs --no-default-features --features handlers`).
   - Keep `frob-verbs --features referee` compiling and passing all existing M0 G1 `sim.run` tests unchanged.
   - Update `crates/xtask/src/check_deps.rs` (if needed) to assert that `frob-verbs --features registry-only` and `frob-verbs --no-default-features --features handlers` never pull `frob-fsim/referee`.

2. **Stack classification and lockstep (`AGENTS.md` Rule 10):**
   - Run `cargo xtask check-stack --json` first and inspect the exact drift class of every sibling in `franken-stack.lock`.
   - Never run `git checkout` / `git reset` in any sibling repo. Once `../frankensim`'s working tree is clean on `main`, re-lock `Cargo.lock` with plain `cargo` (through `rch`), update `franken-stack.lock` if the pin moves forward, and write a fresh resolution receipt via `cargo xtask check-stack --write-receipt --reason "UBR-03 lockstep after clean frankensim head" --gate GATE-WS-01`.

3. **Honest `KILL-FSIM` ledger accounting (`docs/delivery/kill-fsim/ledger.toml`):**
   - Record the Nov 26–29 `fs-mbd-material` `E0583` and lockfile-drift breakage events with exact timestamps, commit SHAs, affected commands, and wall-time impact (citing `docs/delivery/sessions/first/step-1/record.json`), keeping the ledger truthful for `KILL-FSIM` threshold evaluation.

## Acceptance criteria

- [ ] `cargo tree -p frob-verbs` (default features) contains zero occurrences of `frob-fsim` or `fs-mbd`.
- [ ] `cargo check -p xtask -p frob-core -p frob-verbs -p frob-cert --all-targets` succeeds cleanly via `rch` without requiring `frob-fsim/referee`.
- [ ] `frob sim run` built without `--features referee` returns one valid `frob.envelope/1` with `FROB-REF-724` (exit 5); built with `--features referee` executes the M0 G1 free-fall smoke run identically to before.
- [ ] `cargo metadata --locked --offline` exits 0 and `cargo xtask check-stack` exits 0 with a valid resolution receipt.
- [ ] `docs/delivery/kill-fsim/ledger.toml` records the Nov 26–29 `frankensim` breakage events truthfully and parses cleanly under its schema test.

## Test plan

### Unit tests
- `frob-verbs::handlers::sim_run_without_referee_feature_returns_724`: verifies exit 5 and `FROB-REF-724` envelope when compiled without `referee`.
- `frob-verbs::handlers::sim_run_with_referee_feature_matches_g1_digest`: compiled under `--features referee`, verifies M0 G1 digest unchanged.
- `xtask::check_deps::verbs_default_features_do_not_link_fsim_referee`: parses `cargo metadata --no-deps` / feature graph and asserts no `frob-fsim` edge under default features.
- `xtask::kill_fsim_ledger_parses_and_monotone_dates`: validates `docs/delivery/kill-fsim/ledger.toml` schema.

### End-to-end script and logging
`scripts/e2e/bridge_fsim_decouple.sh`: checks `cargo tree -p frob-verbs` for zero `frob-fsim`/`fs-mbd` edges, runs `frob sim run --key ubr03-no-ref --json` (built without `referee`, asserting `FROB-REF-724`, exit 5), runs `cargo metadata --locked --offline` and `cargo xtask check-stack --json`, and verifies `docs/delivery/kill-fsim/ledger.toml` contains the Nov 26–29 entries. Logs NDJSON per `STD-E2E` to `target/e2e-logs/bridge_fsim_decouple/<utc>.ndjson`.

### Known answers and negative controls
Known answers: default-feature `frob-verbs` has 0 `fs-mbd` edges; absent-referee `sim.run` returns `FROB-REF-724` with exit 5. Negative control: planting `frob-fsim/referee` back into `frob-verbs` default features in a scratch manifest fails `verbs_default_features_do_not_link_fsim_referee`. Determinism: D0 for manifest/metadata checks, D2 for G1 referee smoke digest.

## Considerations

- `BD-038` (`frob-fsim-worker`) provides the complementary runtime isolation boundary when `referee` IS needed; decoupling default features ensures non-referee crates (`xtask`, `frob-weights`, `frob-worldmodel`) never pay `../frankensim` churn cost in the first place.
- Never rewind `../frankensim` to an older pin (`AGENTS.md` Rule 10).

## References

`crates/frob-verbs/Cargo.toml`, `docs/delivery/kill-fsim/ledger.toml`, `docs/delivery/sessions/first/step-1/record.json`, `AGENTS.md` (Rule 10), §33.10 (`KILL-FSIM`), `ADR-TETHER-02`; `BD-006`, `BD-022`, `BD-038`, `STD-E2E`.
