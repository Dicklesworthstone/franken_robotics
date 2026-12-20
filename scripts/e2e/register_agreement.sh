#!/usr/bin/env bash
# e2e: bead=N40-09 milestone=M1 labels=delivery,frob-conformance,gate,gauntlet,m1,registry,solid,test gates=GATE-GAUNT-10 seed=0 timeout_s=600 needs=cpu plants=wrong-claim,wrong-milestone,changed-trigger,missing-owner,diagnostic-as-trigger
#
# End-to-end verification of the gate-register vs chapter-declaration agreement lint
# (`N40-09`, `N40-KA` R-21, `N40-CX` RC-28..RC-32, `GATE-GAUNT-10`):
#   1. Builds `frob-conformance` example `register_agreement` once and runs the lint on the
#      clean live repository tree (exit 0, 25 resolved rows by group 6, 4, 1, 11, 3, and
#      `declarations_read == raw [[gate]] count` across `crates/*/contract.toml`).
#   2. Runs the unit/property suite `cargo test -p frob-conformance --test register_agreement`.
#   3. Exercises all five `N40-CX` negative-control plants in isolated scratch copies:
#        - RC-28 (`wrong-claim`): `claim = "method"` -> `owner-claim-method`
#        - RC-29 (`wrong-milestone`): `GATE-HAB-11` at `M3` -> `owner-milestone-differs`
#        - RC-30 (`changed-trigger`): changed trigger number on `KILL-SPECIALIZE` -> `owner-trigger-differs`
#        - RC-31 (`missing-owner`): missing owner declaration on due M1 row `GATE-TETHER-02` -> `row-without-owner`
#        - RC-32 (`diagnostic-as-trigger`): consumer `KILL-DR` promoting effective-sample-size clause to trigger -> `consumer-diagnostic-as-trigger`
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "register_agreement" "N40-09" "$@"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] register_agreement.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n40-09-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

LINT_BIN="${FROB_REGISTER_AGREEMENT_BIN:-${CARGO_DIR}/debug/examples/register_agreement}"
if [ ! -x "${LINT_BIN}" ]; then
  e2e_step "build_lint" "Build frob-conformance register_agreement example binary"
  e2e_cmd --name "cargo_build_register_agreement" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example register_agreement
  e2e_assert_eq "build_register_agreement_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
fi
e2e_assert_file "register_agreement_bin_exists" "${LINT_BIN}" --gate "GATE-GAUNT-10"

_make_scratch_root() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p "${dst}/registries" "${dst}/crates/frob-conformance/registry" \
           "${dst}/crates/frob-conformance/tests/fixtures/register"
  cp "${E2E_REPO_ROOT}/registries/gates.toml" "${dst}/registries/gates.toml"
  cp "${E2E_REPO_ROOT}/registries/subsystems.toml" "${dst}/registries/subsystems.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/registry/resolved_discrepancies.toml" \
     "${dst}/crates/frob-conformance/registry/resolved_discrepancies.toml"
  cp "${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/register/exit_listings.txt" \
     "${dst}/crates/frob-conformance/tests/fixtures/register/exit_listings.txt"
  printf '%s' "${dst}"
}

_write_synthetic_crate() {
  local root="$1"
  local crate_name="$2"
  local body="$3"
  mkdir -p "${root}/crates/${crate_name}"
  printf '[package]\nname = "%s"\nversion = "0.0.1"\nedition = "2024"\n' "${crate_name}" \
    > "${root}/crates/${crate_name}/Cargo.toml"
  cat > "${root}/crates/${crate_name}/contract.toml" <<EOF
[crate]
name = "${crate_name}"
layer = 4
rank = 1
plane = "compute"
determinism = "D0"
evidence = "Tested"
gates = []
refusals = []

[budgets]
wall_ms = 50
memory_mib = 64

[safe_mode]
on_budget = "reference-path"
on_calibration = "reference-path"

${body}
EOF
}

_plant_rc28_wrong_claim() {
  local root="$1"
  _write_synthetic_crate "${root}" "frob-verbs" '[[gate]]
id = "GATE-TETHER-02"
role = "owner"
claim = "method"
milestone_parts = ["M1: whole"]
threshold_numbers = []'
}

_plant_rc29_wrong_milestone() {
  local root="$1"
  _write_synthetic_crate "${root}" "frob-scene" '[[gate]]
id = "GATE-HAB-11"
role = "owner"
claim = "known-answer"
milestone_parts = ["M3: whole"]
threshold_numbers = []'
}

_plant_rc30_changed_trigger() {
  local root="$1"
  _write_synthetic_crate "${root}" "frob-kernels" '[[gate]]
id = "KILL-SPECIALIZE"
role = "owner"
trigger = "The specialized kernel below 1.9 on the whole step in the pilot, or a compile above 90 s"
fallback = "Generic kernels only"
decided = "M4"
mode = "pilot-before-funding"
reads = ["GATE-SPARK-14"]'
}

_plant_rc31_missing_owner() {
  local root="$1"
  # Scoped single-row register with GATE-TETHER-02 due at M1 and NO owner declaration.
  cat > "${root}/registries/gates.toml" <<'EOF'
schema = "frob.gates/1"

[[gate]]
id = "GATE-TETHER-02"
kind = "convergence"
claim = "known-answer"
claim_id = "GATE-TETHER-02"
section = "32.21"
threshold = "CLI and MCP surfaces are generated from the registry."
milestone = "M1"
tier = ["unassigned"]
controls = []

[[gate.part]]
milestone = "M1"
status = "not-run"
measured = ""
evidence = []
recorded = { date = "", session = "", implemented_by = "" }
EOF
  printf '[M1]\nGATE-TETHER-02\n' \
    > "${root}/crates/frob-conformance/tests/fixtures/register/exit_listings.txt"
  _write_synthetic_crate "${root}" "frob-verbs" ""
}

_plant_rc32_diag_as_trigger() {
  local root="$1"
  _write_synthetic_crate "${root}" "frob-dyn" '[[gate]]
id = "KILL-DR"
role = "consumer"
trigger = "rho below 0.7 on 200 battery addresses, or effective sample size below 30% of the audited count in more than a tenth of promotions"'
}

# ---------------------------------------------------------------------------
# Step 1: Live clean tree (or active E2E_PLANT_FAILURE override)
# ---------------------------------------------------------------------------
e2e_step "clean_tree_agreement" "Run register_agreement on the live clean tree and verify raw [[gate]] count and 25 resolved rows"

RUN_ROOT="${E2E_REPO_ROOT}"
EXTRA_ARGS=()
ACTIVE_PLANT=""
if e2e_plant "wrong-claim"; then
  ACTIVE_PLANT="wrong-claim"
  RUN_ROOT="$(_make_scratch_root "active_rc28")"
  _plant_rc28_wrong_claim "${RUN_ROOT}"
elif e2e_plant "wrong-milestone"; then
  ACTIVE_PLANT="wrong-milestone"
  RUN_ROOT="$(_make_scratch_root "active_rc29")"
  _plant_rc29_wrong_milestone "${RUN_ROOT}"
elif e2e_plant "changed-trigger"; then
  ACTIVE_PLANT="changed-trigger"
  RUN_ROOT="$(_make_scratch_root "active_rc30")"
  _plant_rc30_changed_trigger "${RUN_ROOT}"
elif e2e_plant "missing-owner"; then
  ACTIVE_PLANT="missing-owner"
  RUN_ROOT="$(_make_scratch_root "active_rc31")"
  _plant_rc31_missing_owner "${RUN_ROOT}"
  EXTRA_ARGS=(--exit M1)
elif e2e_plant "diagnostic-as-trigger"; then
  ACTIVE_PLANT="diagnostic-as-trigger"
  RUN_ROOT="$(_make_scratch_root "active_rc32")"
  _plant_rc32_diag_as_trigger "${RUN_ROOT}"
fi
PLANT_SUFFIX="${ACTIVE_PLANT:+_${ACTIVE_PLANT}}"

e2e_cmd --name "live_register_agreement" --expect-exit "0,2" -- \
  "${LINT_BIN}" --root "${RUN_ROOT}" --check-raw-count --json ${EXTRA_ARGS[@]+"${EXTRA_ARGS[@]}"}
e2e_assert_eq "live_register_agreement_exit${PLANT_SUFFIX}" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "live_agreement_ok${PLANT_SUFFIX}" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_total" "/resolved_count" "25" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_kill_two_chapters" "/resolved_groups/kill-two-chapters" "6" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_admission_twice" "/resolved_groups/admission-twice" "4" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_kill_mcp" "/resolved_groups/kill-mcp" "1" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_milestone_skeleton" "/resolved_groups/milestone-skeleton" "11" --gate "GATE-GAUNT-10"
e2e_assert_json "live_resolved_milestone_lists" "/resolved_groups/milestone-lists" "3" --gate "GATE-GAUNT-10"

ROWS_COMPARED="$(e2e_get /rows_compared)"
DECLS_READ="$(e2e_get /declarations_read)"
PENDING_COUNT="$(e2e_get /pending_count)"
RESOLVED_COUNT="$(e2e_get /resolved_count)"
FINDINGS_COUNT="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    doc = json.load(fh)
print(len(doc.get("findings", [])))
PY
)"
RAW_GATE_COUNT="$(python3 - "${RUN_ROOT}" <<'PY'
import sys
from pathlib import Path
root = Path(sys.argv[1])
total = 0
for sub in ("crates", "spark", "surface", "derive", "bindings"):
    d = root / sub
    if not d.is_dir():
        continue
    for c in d.glob("*/contract.toml"):
        if (c.parent / "Cargo.toml").is_file():
            total += sum(1 for ln in c.read_text(encoding="utf-8").splitlines() if ln.split("#", 1)[0].strip() == "[[gate]]")
print(total)
PY
)"

e2e_assert_eq "declarations_read_matches_raw_blocks${PLANT_SUFFIX}" "${DECLS_READ}" "${RAW_GATE_COUNT}" --gate "GATE-GAUNT-10"
# Thresholded metrics carry the active plant's name too: run-all --verify-plants counts a plant as caught only when
# every failed assert names it, and a planted register fails these clean-tree thresholds as well.
e2e_metric "rows_compared${PLANT_SUFFIX}" "${ROWS_COMPARED}" "rows" ">=" "1" --gate "GATE-GAUNT-10"
e2e_metric "declarations_read${PLANT_SUFFIX}" "${DECLS_READ}" "blocks" "==" "${RAW_GATE_COUNT}" --gate "GATE-GAUNT-10"
e2e_metric "pending_rows" "${PENDING_COUNT}" "rows" --observe
e2e_metric "resolved_discrepancies${PLANT_SUFFIX}" "${RESOLVED_COUNT}" "rows" "==" "25" --gate "GATE-GAUNT-10"
e2e_metric "differences_found${PLANT_SUFFIX}" "${FINDINGS_COUNT}" "findings" "==" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Unit and property tests (`register_agreement`)
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-conformance register_agreement unit and property tests"
e2e_cmd --name "cargo_test_register_agreement" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test register_agreement -- --test-threads=1
e2e_assert_eq "cargo_test_register_agreement_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: Five planted negative controls (N40-CX RC-28 to RC-32)
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify all five N40-CX plants (RC-28 to RC-32) fail with exact gate id and reason"

_check_plant() {
  local name="$1"
  local cx="$2"
  local scratch="$3"
  local expected_gate="$4"
  local expected_reason="$5"
  shift 5

  e2e_expect_caught "${name}" --gate "GATE-GAUNT-10" --cx "${cx}" -- \
    "${LINT_BIN}" --root "${scratch}" --json "$@"
  local matched="0"
  if [ "${E2E_LAST_EXIT}" != "0" ] \
    && grep -F "${expected_gate}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
    && grep -F "${expected_reason}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
    matched="1"
  fi
  e2e_assert_eq "${name}_gate_and_reason" "${matched}" "1" --gate "GATE-GAUNT-10" --cx "${cx}"
}

WS_RC28="$(_make_scratch_root "neg_rc28")"
_plant_rc28_wrong_claim "${WS_RC28}"
_check_plant "plant_rc28_wrong_claim" "RC-28" "${WS_RC28}" "GATE-TETHER-02" "owner-claim-method"

WS_RC29="$(_make_scratch_root "neg_rc29")"
_plant_rc29_wrong_milestone "${WS_RC29}"
_check_plant "plant_rc29_wrong_milestone" "RC-29" "${WS_RC29}" "GATE-HAB-11" "owner-milestone-differs"

WS_RC30="$(_make_scratch_root "neg_rc30")"
_plant_rc30_changed_trigger "${WS_RC30}"
_check_plant "plant_rc30_changed_trigger" "RC-30" "${WS_RC30}" "KILL-SPECIALIZE" "owner-trigger-differs"

WS_RC31="$(_make_scratch_root "neg_rc31")"
_plant_rc31_missing_owner "${WS_RC31}"
_check_plant "plant_rc31_missing_owner" "RC-31" "${WS_RC31}" "GATE-TETHER-02" "row-without-owner" --exit M1

WS_RC32="$(_make_scratch_root "neg_rc32")"
_plant_rc32_diag_as_trigger "${WS_RC32}"
_check_plant "plant_rc32_diagnostic_as_trigger" "RC-32" "${WS_RC32}" "KILL-DR" "consumer-diagnostic-as-trigger"

# ---------------------------------------------------------------------------
# Step 4: N40-05 §5a attached exit-review check (`scripts/exit/register-agreement.sh M1 --root DIR --json`)
# ---------------------------------------------------------------------------
e2e_step "attached_exit_check" "Verify scripts/exit/register-agreement.sh obeys the N40-05 §5a runner contract"

EXIT_CHECK_SCRIPT="${E2E_REPO_ROOT}/scripts/exit/register-agreement.sh"
e2e_assert_file "exit_register_agreement_script_exists" "${EXIT_CHECK_SCRIPT}" --gate "GATE-GAUNT-10"

# 4a. Clean agreeing M1 scratch root -> exit 0, check/milestone/section/blocks/warnings valid, blocks=[].
WS_EXIT_CLEAN="$(_make_scratch_root "exit_clean_m1")"
_plant_rc31_missing_owner "${WS_EXIT_CLEAN}"
_write_synthetic_crate "${WS_EXIT_CLEAN}" "frob-verbs" '[[gate]]
id = "GATE-TETHER-02"
role = "owner"
claim = "known-answer"
milestone_parts = ["M1: whole"]
threshold_numbers = []'

e2e_cmd --name "exit_check_clean_m1" -- \
  env "FROB_REGISTER_AGREEMENT_BIN=${LINT_BIN}" \
  "${EXIT_CHECK_SCRIPT}" M1 --root "${WS_EXIT_CLEAN}" --json
e2e_assert_eq "exit_check_clean_m1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_clean_check_id" "/check" "register-agreement" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_clean_milestone" "/milestone" "M1" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_clean_blocked" "/blocked" "false" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_clean_resolved" "/counts/resolved" "25" --gate "GATE-GAUNT-10"

EXIT_CLEAN_OK="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    doc = json.load(fh)
ok = (
    doc.get("check") == "register-agreement"
    and doc.get("milestone") == "M1"
    and isinstance(doc.get("section"), str)
    and "## Register Agreement (M1)" in doc["section"]
    and doc.get("blocks") == []
    and doc.get("warnings") == []
)
print("1" if ok else "0")
PY
)"
e2e_assert_eq "exit_check_clean_schema" "${EXIT_CLEAN_OK}" "1" --gate "GATE-GAUNT-10"

# 4b. Planted RC-31 (missing owner at M1) -> MUST exit 0 (check ran) and report block in blocks[].
e2e_cmd --name "exit_check_rc31_m1" -- \
  env "FROB_REGISTER_AGREEMENT_BIN=${LINT_BIN}" \
  "${EXIT_CHECK_SCRIPT}" M1 --root "${WS_RC31}" --json
e2e_assert_eq "exit_check_rc31_m1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10" --cx "RC-31"
e2e_assert_json "exit_check_rc31_blocked" "/blocked" "true" --gate "GATE-GAUNT-10" --cx "RC-31"

EXIT_RC31_OK="$(python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
with open(sys.argv[1], encoding="utf-8") as fh:
    doc = json.load(fh)
blocks = doc.get("blocks", [])
ok = (
    doc.get("check") == "register-agreement"
    and doc.get("milestone") == "M1"
    and isinstance(doc.get("section"), str)
    and any(b.get("id") == "GATE-TETHER-02" and b.get("reason") == "row-without-owner" for b in blocks)
    and isinstance(doc.get("warnings"), list)
)
print("1" if ok else "0")
PY
)"
e2e_assert_eq "exit_check_rc31_blocks" "${EXIT_RC31_OK}" "1" --gate "GATE-GAUNT-10" --cx "RC-31"

# 4c. Live repository root via `M1 --root <repo> --json` -> exit 0 with valid N40-05 §5a payload.
e2e_cmd --name "exit_check_live_m1" -- \
  env "FROB_REGISTER_AGREEMENT_BIN=${LINT_BIN}" \
  "${EXIT_CHECK_SCRIPT}" M1 --root "${E2E_REPO_ROOT}" --json
e2e_assert_eq "exit_check_live_m1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_live_check_id" "/check" "register-agreement" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_live_milestone" "/milestone" "M1" --gate "GATE-GAUNT-10"
e2e_assert_json "exit_check_live_resolved" "/counts/resolved" "25" --gate "GATE-GAUNT-10"

# 4d. Invalid milestone (`M9`) -> non-zero exit (check could not run).
e2e_cmd --name "exit_check_invalid_milestone" --expect-exit "1,2,3" -- \
  env "FROB_REGISTER_AGREEMENT_BIN=${LINT_BIN}" \
  "${EXIT_CHECK_SCRIPT}" M9 --root "${WS_EXIT_CLEAN}" --json
EXIT_BAD_MS_NONZERO="0"
if [ "${E2E_LAST_EXIT}" != "0" ]; then
  EXIT_BAD_MS_NONZERO="1"
fi
e2e_assert_eq "exit_check_invalid_milestone_nonzero" "${EXIT_BAD_MS_NONZERO}" "1" --gate "GATE-GAUNT-10"
