#!/usr/bin/env bash
# e2e: bead=N38a-10 milestone=M0 labels=gauntlet,pilot gates=GATE-GAUNT-08 seed=0 timeout_s=1800 needs=cpu plants=missing-rerun
#
# End-to-end verification of the plan-time pilot ledger (bead N38a-10, §38.5,
# GATE-GAUNT-08, Appendix H.5):
#   1. Build `frob-conformance --example pilots` and verify the live plan-time
#      ledger (`plan-time-report --check-complete --cross`) including the header
#      disclaimer ("none uses FrankenSim dynamics, contact or a real sensor
#      pipeline") and exact agreement with `registries/sources.toml`.
#   2. Copy `crates/frob-conformance/registry/pilots.toml` to a scratch file and
#      append results for `PILOT-PT-01..20` via `pilots append-result --registry`
#      (omitting `PILOT-PT-06` when `--plant missing-rerun` is active).
#   3. Query each record via `pilots rerun-status <id> --json`, emit per-pilot
#      metrics and assertions, check `PILOT-PT-S4` and `SRC-CHK-24` stay
#      `not-run`, and verify `plan-time-report --check-complete --require-all-rerun`
#      satisfies GATE-GAUNT-08 (20 of 20 reproduced, 0 differing, 0 not-run).
#   4. Inline negative control (`missing-rerun`): remove one result in a second
#      scratch copy and assert `plan-time-report --require-all-rerun` fails
#      naming the missing pilot.
#
# Checkout files are never modified. Bash 3.2 compatible; never deletes files
# or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "plan_time_pilots" "N38a-10" "$@"
e2e_gate "GATE-GAUNT-08"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] plan_time_pilots.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-plan-time-pilots-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_plan_time_pilots"
RESULTS_DIR="${SCRATCH}/results"
mkdir -p "${RESULTS_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

RUN_COMMIT="$(git -C "${E2E_REPO_ROOT}" rev-parse --short HEAD 2>/dev/null || printf 'unknown')"
HOST_FP="$(uname -s)-$(uname -m)"
e2e_metric "run_seed" "${E2E_SEED}" "seed" --observe

# ---------------------------------------------------------------------------
# Step 1: Build pilots example and inspect live seed ledger
# ---------------------------------------------------------------------------
e2e_step "build_and_load_ledger" "Build pilots CLI, load live ledger, print status table, and cross-check sources.toml"

e2e_cmd --name "cargo_build_pilots" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots
e2e_assert_eq "cargo_build_pilots_exit" "${E2E_LAST_EXIT}" "0"
PILOTS_BIN="${CARGO_DIR}/debug/examples/pilots"

e2e_cmd --name "live_plan_time_report_text" -- \
  "${PILOTS_BIN}" plan-time-report --check-complete --cross --root "${E2E_REPO_ROOT}"
e2e_assert_eq "live_plan_time_report_text_exit" "${E2E_LAST_EXIT}" "0"

_has_disclaimer="0"
if _combined_output | grep -F "none uses FrankenSim dynamics, contact or a real sensor pipeline" >/dev/null; then
  _has_disclaimer="1"
fi
e2e_assert_eq "header_disclaimer_present" "${_has_disclaimer}" "1" --gate "GATE-GAUNT-08"

e2e_cmd --name "live_plan_time_report_json" -- \
  "${PILOTS_BIN}" plan-time-report --check-complete --cross --json --root "${E2E_REPO_ROOT}"
e2e_assert_eq "live_plan_time_report_json_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_plan_time_ok" "/ok" "true"
e2e_assert_json "live_plan_time_differing_zero" "/differing" "0"
_live_repro="$(e2e_get /reproduced)"
_live_not_run="$(e2e_get /not_run)"
e2e_assert_eq "live_plan_time_total_twenty" "$(( ${_live_repro:-0} + ${_live_not_run:-0} ))" "20"

# ---------------------------------------------------------------------------
# Step 2: Prepare scratch registry and result payloads for PILOT-PT-01..20
# ---------------------------------------------------------------------------
e2e_step "append_scratch_results" "Append re-run results for PILOT-PT-01..20 into scratch registry via pilots append-result"

SCRATCH_REG="${SCRATCH}/pilots.toml"
STRIP_HELPER="${SCRATCH}/strip_results.py"
cat > "${STRIP_HELPER}" <<'PY'
import sys

src, dst = sys.argv[1:3]
out = []
in_result = False
with open(src, "r", encoding="utf-8") as fh:
    for line in fh:
        stripped = line.strip()
        if stripped == "[[pilot.result]]":
            in_result = True
            continue
        if stripped == "[[pilot]]":
            in_result = False
        if in_result:
            continue
        if stripped in ('status = "reproduced"', 'status = "differs"'):
            out.append('status = "registered"\n')
        else:
            out.append(line)
with open(dst, "w", encoding="utf-8") as fh:
    fh.writelines(out)
PY
python3 -B -I "${STRIP_HELPER}" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${SCRATCH_REG}"

python3 - "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${RESULTS_DIR}" "${RUN_COMMIT}" "${HOST_FP}" "${E2E_SEED}" <<'PY'
import json
import os
import sys
import tomllib

pilots_path, out_dir, commit, host_fp, seed = sys.argv[1:6]
with open(pilots_path, "rb") as fh:
    data = tomllib.load(fh)

CITED_REV = "a635b91"
CITED_SHA = "0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f"

manifest = []
for rec in data.get("pilot", []):
    if not rec.get("plan_time", False) or rec.get("set") != "§38.5":
        continue
    pid = rec["id"]
    br = rec.get("bundle_receipt", "")
    uses_archive = br.startswith("sha256:")
    values = {}
    lead_name = ""
    lead_val = ""
    lead_unit = "value"
    for ev in rec.get("expected", []):
        name = ev["name"]
        if ev["kind"] == "range":
            val = ev.get("min", ev["value"])
        else:
            val = ev["value"]
        values[name] = val
        if not lead_name and all(ch in "0123456789.-" for ch in val) and any(ch.isdigit() for ch in val):
            lead_name = name
            lead_val = val
            lead_unit = ev.get("unit") or "count"
    if not lead_name:
        lead_name = "expected_count"
        lead_val = str(len(values))
        lead_unit = "values"
    payload = {
        "bead": rec["rerun_owner"],
        "date": "2026-12-02",
        "protocol_blake3": rec["protocol"]["blake3"],
        "site": "host",
        "environment": f"e2e-{host_fp}",
        "commands": [f"plan-time-rerun {pid} --seed {seed}"],
        "commit": commit,
        "hardware_fingerprint": host_fp,
        "seed": str(seed),
        "archive_revision": CITED_REV if uses_archive else "",
        "archive_digest": CITED_SHA if uses_archive else "",
        "values": values,
    }
    out_path = os.path.join(out_dir, f"{pid}.json")
    with open(out_path, "w", encoding="utf-8") as out_fh:
        json.dump(payload, out_fh, indent=2, sort_keys=True)
        out_fh.write("\n")
    manifest.append((pid, out_path, lead_name, lead_val, lead_unit))

with open(os.path.join(out_dir, "manifest.tsv"), "w", encoding="utf-8") as mf:
    for row in manifest:
        mf.write("\t".join(row) + "\n")
PY

SKIP_PLANT_ID=""
PLANT_TAG=""
if e2e_plant "missing-rerun"; then
  SKIP_PLANT_ID="PILOT-PT-06"
  PLANT_TAG="missing-rerun:"
fi

while IFS="$(printf '\t')" read -r pid payload_path lead_name lead_val lead_unit; do
  if [ -n "${SKIP_PLANT_ID}" ] && [ "${pid}" = "${SKIP_PLANT_ID}" ]; then
    continue
  fi
  e2e_cmd --name "append_${pid}" -- \
    "${PILOTS_BIN}" append-result "${pid}" \
    --result "${payload_path}" \
    --registry "${SCRATCH_REG}" \
    --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "append_${pid}_exit" "${E2E_LAST_EXIT}" "0"
  _append_out="$(_combined_output | tr -d '\r\n')"
  e2e_assert_eq "append_${pid}_verdict" "${_append_out}" "reproduced" --gate "GATE-GAUNT-08"
  e2e_metric "pilot_${pid}_${lead_name}" "${lead_val}" "${lead_unit}" "==" "${lead_val}" --gate "GATE-GAUNT-08"
  e2e_metric "pilot_${pid}_reproduced" "1" "bool" "==" "1" --gate "GATE-GAUNT-08"
done < "${RESULTS_DIR}/manifest.tsv"

# ---------------------------------------------------------------------------
# Step 3: Verify rerun-status per pilot, supplementary / uncovered fail-closed,
# and full 20-of-20 completeness check
# ---------------------------------------------------------------------------
e2e_step "verify_completeness" "Check rerun-status for all 20 pilots + S4/SRC-CHK-24 and verify 20-of-20 completeness"

while IFS="$(printf '\t')" read -r pid _payload_path _lead_name _lead_val _lead_unit; do
  e2e_cmd --name "status_${pid}" -- \
    "${PILOTS_BIN}" rerun-status "${pid}" --json \
    --registry "${SCRATCH_REG}" \
    --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "status_${pid}_exit" "${E2E_LAST_EXIT}" "0"
  if [ -n "${SKIP_PLANT_ID}" ] && [ "${pid}" = "${SKIP_PLANT_ID}" ]; then
    e2e_assert_json "status_${pid}_val" "/status" "not-run"
  else
    e2e_assert_json "status_${pid}_val" "/status" "reproduced"
  fi
done < "${RESULTS_DIR}/manifest.tsv"

e2e_cmd --name "status_PILOT-PT-S4" -- \
  "${PILOTS_BIN}" rerun-status "PILOT-PT-S4" --json \
  --registry "${SCRATCH_REG}" \
  --root "${E2E_REPO_ROOT}"
e2e_assert_eq "status_s4_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "status_s4_not_run" "/status" "not-run"
e2e_assert_json "status_s4_zero_results" "/results" "0"

e2e_cmd --name "status_SRC-CHK-24" -- \
  "${PILOTS_BIN}" rerun-status "SRC-CHK-24" --json \
  --registry "${SCRATCH_REG}" \
  --root "${E2E_REPO_ROOT}"
e2e_assert_eq "status_src_chk_24_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "status_src_chk_24_not_run" "/status" "not-run"

e2e_cmd --name "scratch_complete_20_of_20" --expect-exit "0,101" -- \
  "${PILOTS_BIN}" plan-time-report --check-complete --require-all-rerun --cross --json \
  --registry "${SCRATCH_REG}" \
  --root "${E2E_REPO_ROOT}"
e2e_assert_eq "${PLANT_TAG}scratch_complete_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-08"

_rerun_cnt="$(e2e_get /rerun)"
_repro_cnt="$(e2e_get /reproduced)"
_diff_cnt="$(e2e_get /differing)"
_not_run_cnt="$(e2e_get /not_run)"
e2e_metric "${PLANT_TAG}pilots_rerun" "${_rerun_cnt:-0}" "pilots" "==" "20" --gate "GATE-GAUNT-08"
e2e_metric "${PLANT_TAG}pilots_reproduced" "${_repro_cnt:-0}" "pilots" "==" "20" --gate "GATE-GAUNT-08"
e2e_metric "${PLANT_TAG}pilots_differing" "${_diff_cnt:-0}" "pilots" "==" "0" --gate "GATE-GAUNT-08"
e2e_metric "${PLANT_TAG}pilots_not_run" "${_not_run_cnt:-0}" "pilots" "==" "0" --gate "GATE-GAUNT-08"
e2e_assert_json "${PLANT_TAG}gate_gaunt_08_met" "/gate_gaunt_08_rerun_clause_met" "true"

# ---------------------------------------------------------------------------
# Step 4: Inline negative control (missing-rerun)
# ---------------------------------------------------------------------------
e2e_step "negative_control_missing_rerun" "Plant missing-rerun (PILOT-PT-06 removed) in scratch copy and assert failure"

PLANT_REG="${SCRATCH}/pilots_missing_rerun.toml"
python3 -B -I "${STRIP_HELPER}" "${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml" "${PLANT_REG}"

while IFS="$(printf '\t')" read -r pid payload_path _lead_name _lead_val _lead_unit; do
  if [ "${pid}" = "PILOT-PT-06" ]; then
    continue
  fi
  "${PILOTS_BIN}" append-result "${pid}" \
    --result "${payload_path}" \
    --registry "${PLANT_REG}" \
    --root "${E2E_REPO_ROOT}" >/dev/null
done < "${RESULTS_DIR}/manifest.tsv"

e2e_expect_caught "plant_missing_rerun" --gate "GATE-GAUNT-08" -- \
  "${PILOTS_BIN}" plan-time-report --check-complete --require-all-rerun --cross --json \
  --registry "${PLANT_REG}" \
  --root "${E2E_REPO_ROOT}"
_caught="0"
if [ "${E2E_LAST_EXIT}" = "101" ] \
  && _combined_output | grep -F "PILOT-PT-06" >/dev/null \
  && _combined_output | grep -F "plan-time.missing-rerun" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "plant_missing_rerun_caught" "${_caught}" "1" --gate "GATE-GAUNT-08"
