---
key: "UBR-02"
title: "precommit & xtask tests: scope cargo fmt to workspace crates and fix check_deps/plants offline test regressions"
type: "bug"
priority: 0
milestone: "M0"
labels: ["m0", "workspace", "xtask", "precommit", "solid"]
parent: "WP-81"
deps: ["BD-001", "STD-E2E"]
needs: []
related: ["BD-003", "BD-004", "UBR-01", "UBR-03", "WP-81"]
gates: ["GATE-WS-01"]
plan_refs: ["AGENTS.md", "§34.6", "§34.10"]
---
## Background

Live execution of `scripts/precommit.sh` and `cargo test -p xtask` on `2026-11-29` exposed three concrete defects that keep `main` red even when all FrankenRobotics code is clean:

1. **`scripts/precommit.sh` Step 2 (`cargo fmt --all -- --check`) leaks into `[patch]` siblings and hangs/fails:** `cargo fmt --all` follows path-patched sibling packages outside this repository (`../asupersync/src/bin/asupersync/trace_recover.rs` and other sibling files), failing on formatting diffs owned by other repositories and hitting the 30 s timeout (`exit 124`). Under `AGENTS.md` Rules 7 and 10, precommit must format-check **this workspace's members only**, never sibling repositories.
2. **`crates/xtask/tests/check_deps.rs` regression (`clean_tree_passes_check_deps`):** The test fixture asserts an outdated dependency set for `crates/xtask/Cargo.toml`, failing after `xtask` legitimately added `frob-verbs`, `semver`, and `unicode-normalization`.
3. **`crates/xtask/tests/plants.rs` network failure offline:** Two of six tests in `plants.rs` invoke Cargo resolution on synthetic workspaces without offline/vendor pinning and fail in offline/airlocked environments attempting to fetch `js-sys` from crates.io (violating `--offline` determinism and `AGENTS.md` Rule 1/7).

## Scope

In:
- Fix `scripts/precommit.sh` so Step 2 enumerates only workspace member packages (via `cargo metadata --no-deps --format-version 1` or explicit `-p <member>` list from root `Cargo.toml`) and passes `-- --check` to `cargo fmt` with an explicit envelope timeout via `scripts/lib/envelope.sh`.
- Reconcile `crates/xtask/tests/check_deps.rs` (`clean_tree_passes_check_deps` and related assertions) against `xtask`'s real admitted dependencies (`frob-verbs`, `semver`, `unicode-normalization`), preserving every forbidden-edge negative control (`L-2`, `L-4`, `L-5`, `L-9`, proof-boundary edges).
- Make every test in `crates/xtask/tests/plants.rs` 100% offline-hermetic using local synthetic path crates only (zero crates.io resolution, zero `js-sys` download).
- Add `scripts/e2e/bridge_precommit_offline.sh`.

Out: modifying sibling formatting (`../asupersync`), lifting `RULE_CAP_OVER_115` (`UBR-01`), decoupling `frob-verbs` from `frob-fsim/referee` (`UBR-03`).

## Technical approach

1. **Workspace-scoped `cargo fmt --check` in `scripts/precommit.sh`:**
   - Replace `cargo fmt --all -- --check` with a deterministic member loop or single invocation `cargo fmt $(python3/jq workspace-member -p flags) -- --check` derived solely from `workspace.members` inside this repository (filtering strictly to manifests whose canonical path starts with `$REPO_ROOT/`).
   - Never touch `[patch]` or path dependencies outside `$REPO_ROOT/`.
   - Preserve `AGENTS.md` Rule 1 (call plain `cargo`, never an absolute path) and Rule 4 (bounded wall-time timeout).

2. **`crates/xtask/tests/check_deps.rs` reconciliation:**
   - Inspect commit `8cd18874` and current `crates/xtask/Cargo.toml` + `crates/xtask/src/check_deps.rs` allowlists.
   - Update the expected `xtask` dependency allowlist so `clean_tree_passes_check_deps` passes on the real tree, while keeping planted forbidden-dependency tests (e.g., `frob-cert` depending on a non-std crate, duplicate `asupersync`, `L-2`/`L-4`/`L-5`/`L-9` violations) strictly failing as negative controls.

3. **Offline hermetic `crates/xtask/tests/plants.rs`:**
   - Identify the two tests triggering crates.io `js-sys` resolution (typically synthetic `Cargo.toml` fixtures pointing to real external crates instead of local stub path crates inside the `TempDir`).
   - Replace external registry stubs in those synthetic fixtures with minimal local path stub crates inside the test's `TempDir` and pass `--offline` wherever `cargo metadata` is invoked in `plants.rs`.
   - Verify all 6/6 `plants` tests pass with `CARGO_NET_OFFLINE=true`.

## Acceptance criteria

- [ ] `scripts/precommit.sh` format step checks 100% of this repository's workspace crates, skips all sibling `[patch]` paths (`../asupersync`, `../frankensim`, etc.), and finishes in < 10 s.
- [ ] A planted formatting violation inside a `crates/` file causes `scripts/precommit.sh` to fail; an unformatted file in a sibling directory does not.
- [ ] `CARGO_NET_OFFLINE=true cargo test -p xtask --test check_deps --test plants` passes 100% of tests with 0 skips and 0 network accesses.
- [ ] All planted forbidden-dependency negative controls in `check_deps` and `plants` still trigger their expected error codes.

## Test plan

### Unit tests
- `cargo test -p xtask --test check_deps` (including `clean_tree_passes_check_deps` and all planted L-2/L-4/L-5/L-9 negative controls).
- `CARGO_NET_OFFLINE=true cargo test -p xtask --test plants` (all 6/6 offline tests pass).
- `scripts/lib/tests/agents_rules_test.sh` and `scripts/lib/tests/envelope_test.sh` continue passing 100%.

### End-to-end script and logging
`scripts/e2e/bridge_precommit_offline.sh`: runs the workspace-scoped format step from `scripts/precommit.sh` (asserting 0 sibling paths inspected and exit 0), tests a planted misformatted file in a scratch copy (asserting non-zero failure), and runs `CARGO_NET_OFFLINE=true cargo test -p xtask --test check_deps --test plants`. Logs NDJSON via `STD-E2E` helper to `target/e2e-logs/bridge_precommit_offline/<utc>.ndjson` with `ts`, `script`, `bead`, `step`, `cmd`, `exit`, `wall_ms`, workspace crate count formatted, offline assertion results, and `summary`.

### Known answers and negative controls
Known answer: workspace member list matches root `Cargo.toml` members only. Negative controls: (a) a planted unformatted `.rs` file inside workspace `crates/` fails the format check; (b) a planted forbidden edge in `check_deps` fails with its exact rule ID; (c) setting `CARGO_NET_OFFLINE=true` proves zero network dependency in `plants`. Determinism: D0.

## Considerations

- Never relax any forbidden-edge lint just to make `clean_tree_passes_check_deps` green; only update legitimate admitted `xtask` dependencies (`frob-verbs`, `semver`, `unicode-normalization`) and document why in the commit message.
- Verify no absolute `/cargo` path enters `scripts/precommit.sh` (`frob_envelope_selftest` enforces Rule 1).

## References

`scripts/precommit.sh`, `crates/xtask/tests/check_deps.rs`, `crates/xtask/tests/plants.rs`, `AGENTS.md` (Rules 1, 4, 7, 10); `BD-003`, `BD-004`, `STD-E2E`.
