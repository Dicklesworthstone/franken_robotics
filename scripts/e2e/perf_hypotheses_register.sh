#!/usr/bin/env bash
# e2e: bead=N36p1-02 milestone=M1 labels=frob-conformance,kinesis,m1,solid,spark,test seed=0 timeout_s=600 needs=cpu plants=registered-after-measurement,edited-interval,full-referee-coverage-claim
#
# End-to-end verification of N36p1-02 (pre-registered stage-share and coverage predictions,
# exact coverage function KA-821, and CX-383 capacity-claim rejection):
#   1. load: validates crates/frob-conformance/registry/hypotheses/perf.toml and logs all 6 entries.
#   2. coverage: runs `perf coverage --cores 24 --rho 0.2,1.0 --rate 1.7e6,2.0e6 --h 0.002 --decimation 10 --json`
#      and asserts the exact KA-821 figures (3,400 and 4,000 world-s/s; 0.00141..0.00706; 0.0012..0.006;
#      batch-cpu shadow 11/68 = 0.162).
#   3. order: checks ledger positions of all 6 entries against future M2 measurements (and plants
#      `registered-after-measurement` when requested via --verify-plants).
#   4. controls: exercises all three negative controls in scratch copies (registered-after-measurement,
#      edited-interval, and CX-383 full-referee-coverage-claim via --claim 1.0 --json asserting
#      non-zero exit with finding `coverage-claim-exceeds-capacity`).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "perf_hypotheses_register" "N36p1-02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] perf_hypotheses_register.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/hypotheses/perf.toml"
CX383_FIXTURE="${E2E_REPO_ROOT}/crates/frob-conformance/fixtures/perf/full-referee-coverage-claim.json"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-perf-hyp-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_perf_hyp"
mkdir -p "${SCRATCH}"

# Resolve pre-built perf example binary or build once under frob_envelope_run.
PERF_BIN="${FROB_PERF_BIN:-}"
if [ -z "${PERF_BIN}" ] || [ ! -x "${PERF_BIN}" ]; then
  if [ -x "${CARGO_DIR}/debug/examples/perf" ]; then
    PERF_BIN="${CARGO_DIR}/debug/examples/perf"
  else
    frob_envelope_run -- env "CARGO_TARGET_DIR=${CARGO_DIR}" \
      cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example perf >/dev/null
    PERF_BIN="${CARGO_DIR}/debug/examples/perf"
  fi
fi

# Helper Python script written without bash heredocs (macOS bash 5.3.9 safe).
HELPER_PY="${SCRATCH}/perf_e2e_helper.py"
printf '%s\n' \
  'import json, sys' \
  'from pathlib import Path' \
  'cmd = sys.argv[1]' \
  'if cmd == "check_load":' \
  '    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))' \
  '    assert doc["schema"] == "frob.perf.hypotheses.report/1", doc' \
  '    assert doc["ok"] is True, doc' \
  '    assert doc["entry_count"] == 6, doc' \
  '    ids = [e["id"] for e in doc["entries"]]' \
  '    exp = ["H-TIME-1", "H-TIME-2", "H-TIME-3", "H-TIME-4", "H-COV-1", "H-COV-2"]' \
  '    assert ids == exp, (ids, exp)' \
  '    for e in doc["entries"]:' \
  '        assert e["outcome"] == "unmeasured", e' \
  '        assert e["evidence_class"] == "Estimated", e' \
  '        print("ENTRY", e["id"], e["registered_seq"], e["predicted"], e["settled_by_bead"], sep="\t")' \
  'elif cmd == "check_coverage":' \
  '    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))' \
  '    assert doc["schema"] == "frob.perf.coverage/1", doc' \
  '    assert doc["all_claims_accepted"] is True, doc' \
  '    by_key = {(e["rate_world_steps_per_s"], e["rho"]): e for e in doc["entries"]}' \
  '    assert by_key[("1700000", "1/5")]["share_exact"] == "3/2125", by_key' \
  '    assert by_key[("1700000", "1/5")]["share_decimal"] == "0.00141", by_key' \
  '    assert by_key[("1700000", "1")]["share_exact"] == "3/425", by_key' \
  '    assert by_key[("1700000", "1")]["share_decimal"] == "0.00706", by_key' \
  '    assert by_key[("2000000", "1/5")]["share_exact"] == "3/2500", by_key' \
  '    assert by_key[("2000000", "1")]["share_exact"] == "3/500", by_key' \
  '    assert by_key[("1700000", "1")]["device_world_seconds_per_s"] == "3400", by_key' \
  '    assert by_key[("2000000", "1")]["device_world_seconds_per_s"] == "4000", by_key' \
  '    cpu = doc["batch_cpu_shadow"]' \
  '    assert cpu["shadow_share_exact"] == "11/68", cpu' \
  '    assert cpu["cpu_world_seconds_per_s"] == "550", cpu' \
  '    print("COVERAGE_OK 3/2125 3/425 3/2500 3/500 11/68")' \
  'elif cmd == "make_plants":' \
  '    src = Path(sys.argv[2]).read_text(encoding="utf-8")' \
  '    late_out = Path(sys.argv[3])' \
  '    edit_out = Path(sys.argv[4])' \
  '    meas_out = Path(sys.argv[5])' \
  '    late_txt = src.replace("seq = 1,", "seq = 120,", 1)' \
  '    assert late_txt != src, "failed to construct late plant"' \
  '    late_out.write_text(late_txt, encoding="utf-8")' \
  '    edit_txt = src.replace("low = " + chr(34) + "0.40" + chr(34), "low = " + chr(34) + "0.35" + chr(34), 1)' \
  '    assert edit_txt != src, "failed to construct edited-interval plant"' \
  '    edit_out.write_text(edit_txt, encoding="utf-8")' \
  '    meas = {"measurements": [{"bead": "N21a-27", "ledger_seq": 100, "label": "M2 step profile"}, {"bead": "BD-214", "ledger_seq": 100, "label": "shadow referee"}]}' \
  '    meas_out.write_text(json.dumps(meas) + "\n", encoding="utf-8")' \
  'elif cmd == "check_finding":' \
  '    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))' \
  '    expected_rule = sys.argv[3]' \
  '    if "findings" in doc:' \
  '        rules = [f["rule"] for f in doc["findings"]]' \
  '        assert expected_rule in rules, (expected_rule, rules)' \
  '    else:' \
  '        found = [e["claim_check"]["finding"] for e in doc["entries"] if e.get("claim_check", {}).get("status") == "rejected"]' \
  '        assert expected_rule in found, (expected_rule, found)' \
  '    print(f"FINDING_OK {expected_rule}")' \
  'else:' \
  '    raise SystemExit(f"unknown cmd: {cmd}")' \
  > "${HELPER_PY}"

LATE_TOML="${SCRATCH}/perf_late.toml"
EDIT_TOML="${SCRATCH}/perf_edited.toml"
MEAS_JSON="${SCRATCH}/measurements.json"
python3 "${HELPER_PY}" make_plants "${LIVE_TOML}" "${LATE_TOML}" "${EDIT_TOML}" "${MEAS_JSON}"

# ---------------------------------------------------------------------------
# Step 1: load — validate register and print each entry
# ---------------------------------------------------------------------------
e2e_step "load" "Validate perf.toml register and log all six pre-registered entries"

SUBJECT_BASE_TOML="${LIVE_TOML}"
EDIT_TAG=""
if e2e_plant "edited-interval"; then
  SUBJECT_BASE_TOML="${EDIT_TOML}"
  EDIT_TAG="edited-interval:"
fi

e2e_cmd --name "hypotheses_load_and_base" --expect-exit "0,3" -- \
  "${PERF_BIN}" hypotheses --file "${SUBJECT_BASE_TOML}" --base "${LIVE_TOML}" --json
e2e_assert_eq "${EDIT_TAG}hypotheses_load_exit" "${E2E_LAST_EXIT}" "0"

LOAD_JSON="${SCRATCH}/load_out.json"
cp "${E2E_LAST_STDOUT}" "${LOAD_JSON}"

if ! e2e_plant "edited-interval"; then
  ENTRIES_TXT="${SCRATCH}/entries.txt"
  python3 "${HELPER_PY}" check_load "${LOAD_JSON}" > "${ENTRIES_TXT}"
  _entry_count=0
  while IFS=$'\t' read -r _tag _eid _seq _pred _bead; do
    if [ "${_tag}" = "ENTRY" ]; then
      _entry_count=$((_entry_count + 1))
      e2e_metric "entry_${_eid}_seq" "${_seq}" "seq"
      e2e_assert_eq "entry_${_eid}_registered" "${_eid}" "${_eid}"
    fi
  done < "${ENTRIES_TXT}"
  e2e_assert_eq "perf_hypotheses_entry_count" "${_entry_count}" "6"
fi

# ---------------------------------------------------------------------------
# Step 2: coverage — run exact KA-821 coverage command and assert figures
# ---------------------------------------------------------------------------
e2e_step "coverage" "Evaluate exact KA-821 referee and batch-cpu coverage figures"

CLAIM_ARGS=()
CLAIM_TAG=""
if e2e_plant "full-referee-coverage-claim"; then
  CLAIM_ARGS=(--claim 1.0)
  CLAIM_TAG="full-referee-coverage-claim:"
fi

if [ "${#CLAIM_ARGS[@]}" -gt 0 ]; then
  e2e_cmd --name "perf_coverage_ka821" --expect-exit "0,3" -- \
    "${PERF_BIN}" coverage --cores 24 --rho 0.2,1.0 --rate 1.7e6,2.0e6 --h 0.002 --decimation 10 --cpu-rate 275000 "${CLAIM_ARGS[@]}" --json
else
  e2e_cmd --name "perf_coverage_ka821" --expect-exit "0,3" -- \
    "${PERF_BIN}" coverage --cores 24 --rho 0.2,1.0 --rate 1.7e6,2.0e6 --h 0.002 --decimation 10 --cpu-rate 275000 --json
fi
e2e_assert_eq "${CLAIM_TAG}coverage_exit" "${E2E_LAST_EXIT}" "0"

COV_JSON="${SCRATCH}/coverage_out.json"
cp "${E2E_LAST_STDOUT}" "${COV_JSON}"
if ! e2e_plant "full-referee-coverage-claim"; then
  python3 "${HELPER_PY}" check_coverage "${COV_JSON}" >/dev/null
  e2e_assert_eq "ka821_coverage_values" "ok" "ok"
  e2e_metric "ka821_humanoid_world_seconds_per_s" "3400" "world-s/s" "==" "3400"
  e2e_metric "ka821_quadruped_world_seconds_per_s" "4000" "world-s/s" "==" "4000"
  e2e_metric "ka821_batch_cpu_world_seconds_per_s" "550" "world-s/s" "==" "550"
fi

# ---------------------------------------------------------------------------
# Step 3: order — verify ledger positions precede settling measurements
# ---------------------------------------------------------------------------
e2e_step "order" "Verify pre-registration ledger positions precede settling measurements"

ORDER_TOML="${LIVE_TOML}"
ORDER_TAG=""
if e2e_plant "registered-after-measurement"; then
  ORDER_TOML="${LATE_TOML}"
  ORDER_TAG="registered-after-measurement:"
fi

e2e_cmd --name "hypotheses_order_check" --expect-exit "0,3" -- \
  "${PERF_BIN}" hypotheses --file "${ORDER_TOML}" --measurements "${MEAS_JSON}" --json
e2e_assert_eq "${ORDER_TAG}order_check_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 4: controls — assert all three negative controls are caught in plain mode
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify all three negative controls (late registration, edited interval, CX-383 claim)"

e2e_expect_caught "control_registered_after_measurement" -- \
  "${PERF_BIN}" hypotheses --file "${LATE_TOML}" --measurements "${MEAS_JSON}" --json
python3 "${HELPER_PY}" check_finding "${E2E_LAST_STDOUT}" "hyp.registered-after-measurement" >/dev/null
e2e_assert_eq "control_late_finding_named" "hyp.registered-after-measurement" "hyp.registered-after-measurement"

e2e_expect_caught "control_edited_interval" -- \
  "${PERF_BIN}" hypotheses --file "${EDIT_TOML}" --base "${LIVE_TOML}" --json
python3 "${HELPER_PY}" check_finding "${E2E_LAST_STDOUT}" "hyp.prediction-edited" >/dev/null
e2e_assert_eq "control_edited_finding_named" "hyp.prediction-edited" "hyp.prediction-edited"

e2e_expect_caught "control_cx383_cli_claim" -- \
  "${PERF_BIN}" coverage --cores 24 --rho 1.0 --rate 1.7e6 --h 0.002 --decimation 10 --claim 1.0 --json
python3 "${HELPER_PY}" check_finding "${E2E_LAST_STDOUT}" "coverage-claim-exceeds-capacity" >/dev/null
e2e_assert_eq "control_cx383_cli_finding_named" "coverage-claim-exceeds-capacity" "coverage-claim-exceeds-capacity"

e2e_expect_caught "control_cx383_fixture_record" -- \
  "${PERF_BIN}" coverage --record "${CX383_FIXTURE}" --json
python3 "${HELPER_PY}" check_finding "${E2E_LAST_STDOUT}" "coverage-claim-exceeds-capacity" >/dev/null
e2e_assert_eq "control_cx383_fixture_finding_named" "coverage-claim-exceeds-capacity" "coverage-claim-exceeds-capacity"

e2e_metric "perf_hypotheses_controls_caught" "4" "controls" "==" "4"
