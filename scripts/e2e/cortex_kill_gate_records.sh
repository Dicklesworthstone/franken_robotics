#!/usr/bin/env bash
# e2e: bead=N23b-16 milestone=M2 labels=cortex,registry,frob-conformance gates=GATE-GAUNT-10 seed=0 timeout_s=1800 needs=cpu plants=killed-without-fallback
# Check the 22 Cortex rows and the nine kill decisions. A pilot result
# never sets a gate part. This script never records a measurement.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# Gate tags contribute to measured_ok in the shared harness. Keep the inspected
# records in the transcript and reserve the measurement for GATE-GAUNT-10.
_cortex_log_records() {
  local id count status unit gates=0 kills=0 scope=()
  while read -r id count status; do
    case "$id" in
      GATE-CORTEX-*) unit=parts; gates=$((gates + 1)) ;;
      KILL-*) unit=decisions; kills=$((kills + 1)) ;;
      *) printf 'Unexpected Cortex record %s\n' "$id" >&2; return 1 ;;
    esac
    scope+=("$id")
    e2e_step "record_${id}" "$id $status"
    e2e_metric "record_${id}" "$count" "$unit" --observe
  done < "$1"
  e2e_step "registry_summary" "Records inspected: ${scope[*]}"
  e2e_assert_eq "cortex_gates" "$gates" 22
  e2e_assert_eq "cortex_kill_gates" "$kills" 9
  e2e_metric "cortex_registry_rows" "$((gates + kills))" "rows" "==" 31
  printf 'summary gates_checked=%d kills_checked=%d records=%s\n' "$gates" "$kills" "${scope[*]}"
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi

if [ "${1:-}" = --plant ]; then
  export E2E_PLANT_FAILURE="${2:?missing plant name}"
  shift 2
fi
case "${E2E_PLANT_FAILURE:-}" in
  ""|killed-without-fallback) ;;
  *) printf 'Unknown Cortex plant %s\n' "$E2E_PLANT_FAILURE" >&2; exit 2 ;;
esac
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
e2e_init "cortex_kill_gate_records" "N23b-16" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
cd "$E2E_REPO_ROOT" || exit 1
e2e_gate "GATE-GAUNT-10"

GATES="${E2E_REPO_ROOT}/registries/gates.toml"
IDS="${E2E_REPO_ROOT}/crates/frob-conformance/tests/fixtures/kill_ledger/cortex.ids"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "frob-cortex-kill-records-${E2E_RUN_ID}")}"
frob_disk_preflight "$CARGO_DIR" 6
mkdir -p "$CARGO_DIR"
export CARGO_TARGET_DIR="$CARGO_DIR"
VALIDATE_REGISTER=(cargo run --locked -q -p frob-conformance --example validate_register --
                   --repo-root "$E2E_REPO_ROOT" --check-adr-files --json)

e2e_step "registry_tests" "Check the register, owner declarations, carriers and published controls"
e2e_cmd --name "cargo_test_gates_cortex" --expect-exit "0,101" -- \
  cargo test --locked -p frob-conformance --test gates_cortex -- --format pretty
e2e_assert_eq "gates_cortex_exit" "$E2E_LAST_EXIT" "0"
python3 -I -B - "$E2E_LAST_STDOUT" <<'PY'
from pathlib import Path
import sys

lines = Path(sys.argv[1]).read_text(encoding="utf-8").splitlines()
required = ("rows_present", "declarations_agree_with_records", "claims_valid",
            "milestones", "controls_nonempty", "published_cortex_plants", "carriers_resolve",
            "pass_refused_without_controls", "pass_refused_self_recorded", "thresholds_numbers",
            "decisions_and_status_agree")
for name in required:
    if lines.count(f"test gates_cortex::{name} ... ok") != 1:
        raise SystemExit(f"Cortex test did not pass exactly once: {name}")
if not any(line.startswith("test result: ok.") and " 0 failed;" in line for line in lines):
    raise SystemExit("missing passing Rust test summary")
PY
e2e_cmd --name "check_generated" -- cargo xtask check-generated --root "$E2E_REPO_ROOT"
e2e_assert_eq "generated_views_current" "$E2E_LAST_EXIT" 0
e2e_step "live_ids" "kill_gate_records.sh --live --ids on the nine Cortex kill gates"
e2e_assert_file "seed_list_exists" "${IDS}" --gate "GATE-GAUNT-10"
e2e_cmd --name "kill_gate_records_live" -- \
  env "FROB_E2E_CARGO_TARGET_DIR=${CARGO_DIR}" \
  bash "${SCRIPT_DIR}/kill_gate_records.sh" --live --ids "${IDS}"
e2e_assert_eq "live_ids_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

e2e_step "decisions" "Resolve receipts and check each decision against its ADR"
e2e_cmd --name "validate_committed_register" --expect-exit "0,3" -- \
  "${VALIDATE_REGISTER[@]}" --file "$GATES" --apply-decisions
e2e_assert_eq "committed_register_exit" "$E2E_LAST_EXIT" 0 --gate "GATE-GAUNT-10"
e2e_assert_json "validate_register_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_cmd --name "cortex_decisions" -- python3 -I -B "$SCRIPT_DIR/cortex_kill_gate_records.py" \
  "$E2E_REPO_ROOT" "$GATES" "$IDS"
e2e_assert_eq "all_decisions_agree" "$E2E_LAST_EXIT" 0 --gate "GATE-GAUNT-10"
RECORDS="$E2E_LAST_STDOUT"
e2e_step "negative_control" "A killed part that names no kill gate and no fallback is refused"
SCRATCH="${E2E_WORK_DIR}/scratch_cortex_kill_gate_records"
mkdir -p "${SCRATCH}"
PLANTED="${SCRATCH}/gates_killed_without_fallback.toml"
python3 -I -B "$SCRIPT_DIR/cortex_kill_gate_records.py" --plant-killed "$GATES" "$PLANTED"
if e2e_plant killed-without-fallback; then
  e2e_cmd --name "killed-without-fallback" --expect-exit "0,3" -- "${VALIDATE_REGISTER[@]}" --file "$PLANTED"
  e2e_assert_eq "killed-without-fallback_valid_register" "$E2E_LAST_EXIT" 0 --gate "GATE-GAUNT-10"
  e2e_assert_json "killed-without-fallback" "/ok" "true" --gate "GATE-GAUNT-10"
else
  e2e_expect_caught "plant_killed_without_fallback" --gate "GATE-GAUNT-10" -- \
    "${VALIDATE_REGISTER[@]}" --file "$PLANTED"
  e2e_assert_eq "planted_register_exit" "$E2E_LAST_EXIT" 3 --gate "GATE-GAUNT-10"
fi
e2e_assert_json "plant_rejected" "/ok" "false" --gate "GATE-GAUNT-10"
e2e_assert_json "refusal_names_gate" "/violations/0/gate_id" "GATE-CORTEX-02" --gate "GATE-GAUNT-10"
e2e_assert_json "refusal_names_rule" "/violations/0/reason" "killed-without-decision" --gate "GATE-GAUNT-10"

_cortex_log_records "$RECORDS"
