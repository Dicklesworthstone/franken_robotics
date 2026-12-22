#!/usr/bin/env bash
# e2e: bead=N38b-04 milestone=M0 labels=gauntlet,registry gates=GATE-GAUNT-01 plants=noop-mutation,stale-feature,never-caught
#
# End-to-end verification of the negative-control runner and the five rules of
# the negative-control registry (`N38b-04`, `GATE-GAUNT-01`):
#   1. Run the control, guard, review and tier suites.
#   2. Run `GATE-GAUNT-01` via `e2e_tier g0_laws GATE-GAUNT-01` on the clean tree,
#      expecting `pass` and emitting per-control caught/missed/stale/not-yet-due metrics.
#   3. Plant three negative controls in scratch copies:
#      - `noop-mutation`: no-op mutation -> `missed` -> gate line `fail`.
#      - `stale-feature`: removed feature -> `stale` -> gate line `not-eligible`.
#      - `never-caught`: never-caught control at a simulated milestone exit
#        (`FROB_MILESTONE_EXIT=1`) -> `control_review` blocks with `suspect-undisposed`.
#
# Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "control_runner" "N38b-04"
e2e_gate "GATE-GAUNT-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] control_runner.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" 3
TARGET_BASE="$(frob_target_dir "frob-n38b-04-${E2E_RUN_ID}")"
mkdir -p "${TARGET_BASE}"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
export CARGO_BUILD_BUILD_DIR="${CARGO_TARGET_DIR}"
mkdir -p "${CARGO_TARGET_DIR}"
frob_disk_preflight "${CARGO_TARGET_DIR}" 10
frob_disk_preflight "${TARGET_BASE}" 10
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"

# Read both verdicts from the scratch run. A zero-test filter, duplicate
# observation or missing evidence must never pass this assertion.
_verify_plant() {
  local label="$1" test_name="$2" nc="$3" gate="$4" status="$5" verdict="$6"
  local evidence="${E2E_WORK_DIR}/evidence_${label}" actual
  mkdir -p "${evidence}"
  e2e_cmd --name "verify_${label}" -- \
    env "FROB_TEST_EVIDENCE_DIR=${evidence}" \
    cargo test --manifest-path "${MANIFEST}" -p frob-conformance \
      --test control_runner -- "${test_name}" --exact
  e2e_assert_eq "${label}_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  actual="$(python3 - "${evidence}" "${nc}" "${gate}" <<'PY'
import json, pathlib, sys
root, nc, gate = sys.argv[1:]
rows = [json.loads(line) for path in pathlib.Path(root).glob("*.ndjson")
        for line in path.read_text(encoding="utf-8").splitlines()]
def observed(kind, key):
    matches = [r["status"] for r in rows if r["kind"] == kind and r["id"] == key]
    return matches[0] if len(matches) == 1 else f"{len(matches)}-records"
print(observed("nc", nc), observed("gate", gate))
PY
)"
  e2e_assert_eq "${label}_verdict" "${actual}" "${status} ${verdict}" --gate "GATE-GAUNT-01"
}

_require_observable() {
  local result=absent
  if grep -Eq -- "$2" "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}"; then
    result=present
  fi
  e2e_assert_eq "$1" "${result}" "present" --gate "GATE-GAUNT-01"
}

_make_scratch_exit_ws() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry"
  cp "${E2E_REPO_ROOT}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${E2E_REPO_ROOT}/rust-toolchain.toml" "${dst}/rust-toolchain.toml"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml" \
    "${dst}/crates/frob-conformance/registry/controls.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/control_reviews.toml" \
    "${dst}/crates/frob-conformance/registry/control_reviews.toml"
  : > "${dst}/crates/frob-conformance/registry/control_history.ndjson"
  printf '%s' "${dst}"
}

_inspect_tier_receipt() {
  local stdout_file="$1"
  python3 - "${stdout_file}" "${E2E_REPO_ROOT}" <<'PY'
import json, os, sys, tomllib
stdout_path, repo_root = sys.argv[1], sys.argv[2]
lines = [ln.strip() for ln in open(stdout_path, "r", encoding="utf-8", errors="replace").read().splitlines() if ln.strip()]
if not lines or not lines[-1].startswith("receipt: "):
    sys.exit(2)
rel = lines[-1][len("receipt: "):].strip()
full = rel if os.path.isabs(rel) else os.path.join(repo_root, rel)
data = json.load(open(full, "r", encoding="utf-8"))
gate = "GATE-GAUNT-01"
controls = [c for c in data["controls"] if c["gate"] == gate]
registry = os.path.join(repo_root, "crates/frob-conformance/registry/controls.toml")
with open(registry, "rb") as source:
    due = {c["id"]: c.get("due", "M0") for c in tomllib.load(source)["control"] if gate in c["gate"]}
if not due or [c["id"] for c in controls] != sorted(due):
    sys.exit(f"expected one ordered observation for each of {sorted(due)}, received {controls}")
milestone = int(os.environ.get("FROB_MILESTONE", "M0").removeprefix("M"))
future = {key for key, value in due.items() if int(value.removeprefix("M")) > milestone}
for c in controls:
    if c["id"] in future and not any(c["id"] in ln and f'due={due[c["id"]]}' in ln for ln in lines):
        sys.exit(f'missing due milestone for {c["id"]}')
caught = sum(1 for c in controls if c.get("outcome") == "caught")
missed = sum(1 for c in controls if c.get("outcome") == "missed")
stale = sum(1 for c in controls if c.get("outcome") == "stale")
not_yet_due = sum(1 for c in controls if c.get("outcome") == "not-yet-due")
gates = {g["id"]: g["line"] for g in data.get("gates", [])}
gline = gates.get("GATE-GAUNT-01", "")
print(os.path.basename(full)[:-5], gline, caught, missed, stale, not_yet_due,
      len(due) - len(future), len(future), sep="\t")
for c in controls:
    expected = "not-yet-due" if c["id"] in future else "caught"
    print(c["id"], c["outcome"], expected, due[c["id"]], sep="\t")
PY
}

# ---------------------------------------------------------------------------
# Step 1: Run control_runner, mutation_guard, and control_review suites
# ---------------------------------------------------------------------------
e2e_step "unit_suites" "Run control_runner, mutation_guard, and control_review tests"
e2e_cmd --name control_runner_units -- \
  cargo test --manifest-path "${MANIFEST}" -p frob-conformance \
    --test control_runner --test mutation_guard --test control_review --test tier_runner
e2e_assert_eq "unit_suites_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Clean-tree gate run (`GATE-GAUNT-01` via `e2e_tier`)
# ---------------------------------------------------------------------------
e2e_step "clean_gate_run" "Run GATE-GAUNT-01 with its controls on the clean tree"

if e2e_plant "never-caught"; then
  # Under E2E_PLANT_FAILURE=never-caught, run control_review at a simulated M0 exit
  # with empty history and require exit 0 (which fails because review blocks the exit).
  WS_ENV_NC="$(_make_scratch_exit_ws "env_never_caught")"
  e2e_cmd --name plant_never-caught --expect-exit 0 -- \
    env "FROB_MILESTONE=M0" "FROB_MILESTONE_EXIT=1" \
    "FROB_CONFORMANCE_ROOT=${WS_ENV_NC}" "FROB_REGISTRY_ROOT=${WS_ENV_NC}" \
    cargo test --manifest-path "${MANIFEST}" -p frob-conformance \
      --test control_review -- control_review_workspace --exact
  e2e_assert_eq "never-caught_env_plant" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
else
  e2e_tier "g0_laws" "GATE-GAUNT-01"
  e2e_assert_eq "clean_g0_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
  INFO="$(_inspect_tier_receipt "${E2E_LAST_STDOUT}")"
  IFS=$'\t' read -r DIGEST GATE_LINE C_CAUGHT C_MISSED C_STALE C_NYD DUE FUTURE <<< "${INFO}"
  e2e_assert_eq "clean_gate_line" "${GATE_LINE}" "pass" --gate "GATE-GAUNT-01"
  e2e_metric "controls_caught" "${C_CAUGHT}" "controls" "==" "${DUE}" --gate "GATE-GAUNT-01"
  e2e_metric "controls_missed" "${C_MISSED}" "controls" "==" "0" --gate "GATE-GAUNT-01"
  e2e_metric "controls_stale" "${C_STALE}" "controls" "==" "0" --gate "GATE-GAUNT-01"
  e2e_metric "controls_not_yet_due" "${C_NYD}" "controls" "==" "${FUTURE}" --gate "GATE-GAUNT-01"
  while IFS=$'\t' read -r id outcome expected due; do
    e2e_metric "${id}_due_${due}" "${outcome}" "status"
    e2e_assert_eq "${id}_outcome" "${outcome}" "${expected}" --gate "GATE-GAUNT-01"
  done < <(printf '%s\n' "${INFO}" | tail -n +2)
  e2e_metric "clean_receipt_digest" "${DIGEST}" "blake3"
fi

# ---------------------------------------------------------------------------
# Step 3: Three planted negative controls in scratch copies
# ---------------------------------------------------------------------------
e2e_step "planted_controls" "Verify noop-mutation, stale-feature, and never-caught review block"

# 3a/b. Failure injection asks for a clean pass on the real defective run.
noop_line=fail
stale_line=not-eligible
if e2e_plant "noop-mutation"; then noop_line=pass; fi
if e2e_plant "stale-feature"; then stale_line=pass; fi
_verify_plant noop-mutation missed_makes_gate_fail NC-0501 GATE-DEMO-01 missed "${noop_line}"
_verify_plant stale-feature stale_control NC-0503 GATE-DEMO-03 stale "${stale_line}"

# 3c. Real cx-262 mutation build on the host stand-in wheel-loop row (expect failure = caught!).
e2e_expect_caught "nc-0412-wheel-loop-cx-262" --gate "GATE-GAUNT-01" --nc "NC-0412" -- \
  env "FROB_PLANTED=frob-conformance/cx-262" \
  cargo test --manifest-path "${MANIFEST}" -p frob-conformance \
    --features planted \
    --test control_runner -- wheel_loop_host_standin_row --exact
_require_observable "wheel_loop_radius" 'wheel-loop row reports spectral radius 1[.]497 where 0[.]9207'

# 3d. Simulated M0 milestone exit with a never-caught control in a scratch copy (must block!).
WS_EXIT="$(_make_scratch_exit_ws "never_caught_exit")"
e2e_expect_caught "never-caught-blocks-exit" --gate "GATE-GAUNT-01" -- \
  env "FROB_MILESTONE=M0" "FROB_MILESTONE_EXIT=1" \
  "FROB_CONFORMANCE_ROOT=${WS_EXIT}" "FROB_REGISTRY_ROOT=${WS_EXIT}" \
  cargo test --manifest-path "${MANIFEST}" -p frob-conformance \
    --test control_review -- control_review_workspace --exact
_require_observable "undisposed_suspect" "reason=suspect-undisposed"

# 3e. Negative control: release-profile build with planted feature must not compile!
e2e_expect_caught "release-mutation-compile-fail" --gate "GATE-GAUNT-01" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/release" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/release" \
  cargo check --manifest-path "${MANIFEST}" -p frob-conformance --release --features planted --offline
# An umbrella dependency can reject conformance before rustc reaches the
# host crate. The mutation_guard suite also probes the host guard directly.
_require_observable "umbrella_release_guard" 'error: .*(conformance|planted).*forbidden (in|under) release builds'
e2e_expect_caught "actuator-release-mutation-compile-fail" --gate "GATE-GAUNT-01" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/release" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/release" \
  cargo check --manifest-path "${MANIFEST}" -p frob-actuate --release --features planted --offline
_require_observable "actuator_release_guard" "error: frob-actuate conformance and planted features"
