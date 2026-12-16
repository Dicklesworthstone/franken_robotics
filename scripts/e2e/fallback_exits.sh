#!/usr/bin/env bash
# e2e: bead=N40-32 milestone=M0 labels=gauntlet,registry,exit gates=GATE-GAUNT-10 seed=0 timeout_s=900 needs=cpu plants=device-only-gate-in-m2,fallback-exit-without-decision,kill-decision-without-receipt
#
# End-to-end verification of the twenty fallback exits, all-defaults rehearsal,
# 37-bet route coverage, and three planted negative controls (N40-32, GATE-GAUNT-10):
#   1. Record the SHA-256 digest of the checkout's `registries/gates.toml` at start.
#   2. Run the full `frob-conformance --test fallback_exits` unit suite (all 20 row tests,
#      `all_defaults_exit`, `every_bet_has_a_route`, `coverage_pending_before_m1`,
#      `rehearsal_on_synthetic_kill_row`, `m1_schedule_gate_is_the_exception`, both
#      milestone chains, and table/round-trip checks).
#   3. Run the 21 rehearsals (20 rows + all-defaults) via `fallback_exits_e2e_driver`,
#      writing every synthetic exit report (`*.md`, `*.json`, `rehearsals_manifest.json`)
#      to `${E2E_ARTIFACTS_DIR}/reports`, and assert 21/21 passed.
#   4. Plant `device-only-gate-in-m2` (RC-49): add an unlisted device-only gate to M2 and
#      assert `m2_no_gpu` fails and names it via `e2e_expect_caught`.
#   5. Plant `fallback-exit-without-decision` (RC-50): omit the kill decision on a row and
#      assert `not-ready` via `e2e_expect_caught`.
#   6. Plant `kill-decision-without-receipt` (RC-13, N40-03): strip the cited receipt from
#      a fired kill decision and assert refusal + `not-ready` via `e2e_expect_caught`.
#   7. Verify `registries/gates.toml` digest is unchanged and emit D0 evidence JSON
#      (`{claim: known-answer, class: Tested, tier: G0:host, determinism: D0, seed: 0}`)
#      naming `GATE-GAUNT-10` and `21` rehearsals passed beside `21`.
#
# Never mutates `registries/gates.toml` or invokes the gate-recorder CLI.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_verify_manifest_21() {
  python3 -B - "$1" <<'PY'
import json, pathlib, sys
rep_dir = pathlib.Path(sys.argv[1])
manifest = json.loads((rep_dir / "rehearsals_manifest.json").read_text(encoding="utf-8"))
if len(manifest) != 20:
    raise SystemExit(f"expected 20 row summaries in manifest, found {len(manifest)}")
for item in manifest:
    if item.get("verdict_with_decision") != "exit-ready":
        raise SystemExit(f"row {item.get('row_id')} with_decision={item.get('verdict_with_decision')}")
    if item.get("verdict_without_decision") != "not-ready":
        raise SystemExit(f"row {item.get('row_id')} without_decision={item.get('verdict_without_decision')}")
    if not item.get("lost"):
        raise SystemExit(f"row {item.get('row_id')} missing lost capability")
for ms in ["M0", "M1", "M2", "M3", "M4", "M5", "M7"]:
    doc = json.loads((rep_dir / f"all_defaults_{ms}.json").read_text(encoding="utf-8"))
    if doc.get("verdict") != "exit-ready":
        raise SystemExit(f"all_defaults_{ms} verdict={doc.get('verdict')}")
    if not doc.get("capabilities_removed"):
        raise SystemExit(f"all_defaults_{ms} missing capabilities_removed limits")
print("MANIFEST_OK=21")
PY
}

_fallback_plant_active() {
  case "$1" in
    device-only-gate-in-m2) e2e_plant "device-only-gate-in-m2" ;;
    fallback-exit-without-decision) e2e_plant "fallback-exit-without-decision" ;;
    kill-decision-without-receipt) e2e_plant "kill-decision-without-receipt" ;;
    *) return 1 ;;
  esac
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "fallback_exits" "N40-32" "$@"
e2e_gate "GATE-GAUNT-10"

GATES_FILE="${E2E_REPO_ROOT}/registries/gates.toml"
CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p frob-conformance)

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] FROB_TEST_SEED=0 %s --test fallback_exits\n' "${CARGO_CONF[*]}"
  printf '[dry-run] FROB_TEST_SEED=0 FROB_FALLBACK_OUT_DIR=<artifacts>/reports %s --test fallback_exits -- --ignored --exact fallback_exits_e2e_driver\n' "${CARGO_CONF[*]}"
  printf '[dry-run] plant device-only-gate-in-m2 (RC-49) -> expect not-ready naming planted device-only gate\n'
  printf '[dry-run] plant fallback-exit-without-decision (RC-50) -> expect not-ready\n'
  printf '[dry-run] plant kill-decision-without-receipt (RC-13) -> expect refusal + not-ready\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

_gates_digest_start="$(_file_digest "${GATES_FILE}")"
REPORTS_DIR="${E2E_ARTIFACTS_DIR}/reports"
mkdir -p "${REPORTS_DIR}"

# ---------------------------------------------------------------------------
# Step 1: Run full fallback_exits conformance test suite
# ---------------------------------------------------------------------------
e2e_step "fallback_exits_unit_suite" "Run all 20 row tests, all-defaults, bet coverage, synthetic kill row, chains, and schedule exception"
_in_workspace e2e_cmd --name fallback_exits_unit_suite -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test fallback_exits
e2e_assert_eq "fallback_exits_unit_suite_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Run all 21 rehearsals and write exit reports to scratch artifacts
# ---------------------------------------------------------------------------
e2e_step "rehearse_all_21" "Run 20 fallback-exit rehearsals + all-defaults rehearsal and write reports to scratch"
_in_workspace e2e_cmd --name rehearse_all_21 -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
      FROB_FALLBACK_OUT_DIR="${REPORTS_DIR}" \
  "${CARGO_CONF[@]}" --test fallback_exits -- --ignored --exact --nocapture fallback_exits_e2e_driver
e2e_assert_eq "rehearse_all_21_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

_passed_21=0
if _combined_output | grep -F "FALLBACK_EXITS_PASSED=21/21" >/dev/null 2>&1; then
  _passed_21=1
fi
e2e_assert_eq "rehearsals_21_of_21_marker" "${_passed_21}" "1" --gate "GATE-GAUNT-10"

_manifest_out="$(_verify_manifest_21 "${REPORTS_DIR}")"
e2e_assert_eq "rehearsals_manifest_verified" "${_manifest_out}" "MANIFEST_OK=21" --gate "GATE-GAUNT-10"
e2e_metric "rehearsals_passed" "21" "rehearsals" "==" "21" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Steps 3-5: Plant negative controls RC-49, RC-50, RC-13
# ---------------------------------------------------------------------------
_run_fallback_plant() {
  local plant="$1"
  local cx="$2"
  local expected_pattern="$3"

  e2e_step "plant_${plant}" "Verify planted defect rejected (${cx}): ${plant}"
  _in_workspace e2e_expect_caught "${plant}" --gate "GATE-GAUNT-10" --cx "${cx}" -- \
    env FROB_TEST_SEED="${E2E_SEED}" \
        FROB_FALLBACK_OUT_DIR="${REPORTS_DIR}" \
        FROB_FALLBACK_PLANT="${plant}" \
    "${CARGO_CONF[@]}" --test fallback_exits -- --ignored --exact --nocapture fallback_exits_e2e_driver

  if _fallback_plant_active "${plant}"; then
    e2e_assert_eq "${plant}:plant_active" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
  else
    local nonzero=0
    if [ "${E2E_LAST_EXIT}" -ne 0 ]; then nonzero=1; fi
    local matched=0
    if _combined_output | grep -E "${expected_pattern}" >/dev/null 2>&1; then
      matched=1
    fi
    e2e_assert_eq "plant_${plant}_nonzero" "${nonzero}" "1" --gate "GATE-GAUNT-10"
    e2e_assert_eq "plant_${plant}_reason" "${matched}" "1" --gate "GATE-GAUNT-10"
  fi
}

_run_fallback_plant "device-only-gate-in-m2" "RC-49" "device-only-gate-in-m2.*GATE-SPARK-99-DEVICE-ONLY|GATE-SPARK-99-DEVICE-ONLY"
_run_fallback_plant "fallback-exit-without-decision" "RC-50" "fallback-exit-without-decision"
_run_fallback_plant "kill-decision-without-receipt" "RC-13" "kill-decision-without-receipt"

# ---------------------------------------------------------------------------
# Step 6: Confirm registries/gates.toml unchanged & emit D0 evidence JSON
# ---------------------------------------------------------------------------
e2e_step "evidence_block" "Confirm checkout registries/gates.toml digest unchanged and emit D0 evidence"
_gates_digest_end="$(_file_digest "${GATES_FILE}")"
e2e_assert_eq "gates_toml_unchanged" "${_gates_digest_start}" "${_gates_digest_end}" --gate "GATE-GAUNT-10"

_ev_file="${E2E_ARTIFACTS_DIR}/evidence.json"
printf '{"claim":"known-answer","class":"Tested","tier":"G0:host","determinism":"D0","seed":%s,"gate":"GATE-GAUNT-10","rehearsals_passed":21,"rehearsals_total":21,"all_defaults_milestones":["M0","M1","M2","M3","M4","M5","M7"],"gates_toml_sha256":"%s"}\n' \
  "${E2E_SEED}" "${_gates_digest_end}" > "${_ev_file}"
e2e_cmd --name emit_evidence_json -- cat "${_ev_file}"
e2e_assert_json "evidence_claim" "/claim" "known-answer" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_class" "/class" "Tested" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_tier" "/tier" "G0:host" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_determinism" "/determinism" "D0" --gate "GATE-GAUNT-10"
e2e_assert_json "evidence_rehearsals_passed" "/rehearsals_passed" "21" --gate "GATE-GAUNT-10"
