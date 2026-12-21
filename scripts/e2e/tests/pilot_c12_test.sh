#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/pilot_c12.sh (N10a-19).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/pilot_c12.sh"
E2E_TOOL="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"

WORK="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n10a-19-test-$$"
LOGS_ROOT="${WORK}/logs"
SCRATCH_ROOT="${WORK}/scratch"
mkdir -p "${LOGS_ROOT}" "${SCRATCH_ROOT}"

PASS=0
FAIL=0

check() {
  local name="$1"
  local cond="$2"
  if [ "${cond}" = "1" ]; then
    printf '  PASS: %s\n' "${name}"
    PASS=$((PASS + 1))
  else
    printf '  FAIL: %s\n' "${name}" >&2
    FAIL=$((FAIL + 1))
  fi
}

latest_log() {
  local sub="$1"
  local stamp
  stamp="$(cat "${LOGS_ROOT}/${sub}/pilot_c12/LATEST")"
  printf '%s/%s/pilot_c12/%s.ndjson' "${LOGS_ROOT}" "${sub}" "${stamp}"
}

# 1. Header checks
check "header_bead" "$(grep -c 'bead=N10a-19' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_gates" "$(grep -c 'gates=GATE-GAUNT-08,GATE-SKEL-06' "${TARGET}" | awk '{print ($1>=1)?1:0}')"
check "header_plants" "$(grep -c 'plants=omit-bus-influence,hash-only-reuse,no-memo-aa,additive-peak-bus' "${TARGET}" | awk '{print ($1>=1)?1:0}')"

# 2. Dry run exits 77
DRY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/dry" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/dry" \
  /bin/bash "${TARGET}" --dry-run >"${WORK}/dry.out" 2>"${WORK}/dry.err" || DRY_RC=$?
check "dry_run_exits_77 (${DRY_RC})" "$([ "${DRY_RC}" = "77" ] && echo 1 || echo 0)"

# 3. Happy path (full 64-edit pilot + 4 potency controls + 7 unit tests + receipt digest match)
HAPPY_RC=0
E2E_LOGS_ROOT="${LOGS_ROOT}/happy" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/happy" \
  /bin/bash "${TARGET}" >"${WORK}/happy.out" 2>"${WORK}/happy.err" || HAPPY_RC=$?
HAPPY_LOG="$(latest_log "happy")"
check "happy_exit_0 (${HAPPY_RC})" "$([ "${HAPPY_RC}" = "0" ] && echo 1 || echo 0)"
check "happy_log_exists" "$([ -f "${HAPPY_LOG}" ] && echo 1 || echo 0)"
check "log_edits_64" "$(grep -c '"name":"edits_completed","value":64' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_stale_0" "$(grep -c '"name":"stale_count","value":0' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_pilots_toml_verified_output" "$(grep -c '"name":"pilots_toml_verified_output","kind":"eq","status":"pass"' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "log_receipt_matches_committed" "$(grep -c '"name":"receipt_matches_committed","kind":"eq","status":"pass"' "${HAPPY_LOG}" | awk '{print ($1>=1)?1:0}')"
check "out_summary_verdict" "$(grep -c 'summary pilot=PILOT-C-12 verdict=falsifier-rejected' "${WORK}/happy.out" | awk '{print ($1>=1)?1:0}')"
MEANS_OK=0
if sed -n 's/^summary pilot=PILOT-C-12 .* means=//p' "${WORK}/happy.out" | jq -es '
    . == [{leaf_local:"133/24", mirror_swap:"139/12", shared_resource:"23/12",
           torso:"10", cross_branch_closure:"8", no_read:"0"}]' >/dev/null; then
  MEANS_OK=1
fi
check "summary_six_exact_means" "${MEANS_OK}"

# Anti-false-pass: verify registration_check and receipt_sync_check actually wrote non-empty stdout
SYNC_STDOUT="$(find "${LOGS_ROOT}/happy" "${SCRATCH_ROOT}/happy" -name '*.stdout' -exec grep -lF 'pilots.toml PILOT-C-12 verified:' {} + 2>/dev/null | head -n 1 || true)"
SYNC_NONEMPTY=0
if [ -n "${SYNC_STDOUT}" ] && [ -s "${SYNC_STDOUT}" ]; then
  SYNC_NONEMPTY=1
fi
check "registration_check_stdout_nonempty_and_verified" "${SYNC_NONEMPTY}"

RCPT_STDOUT="$(find "${LOGS_ROOT}/happy" "${SCRATCH_ROOT}/happy" -name '*.stdout' -exec grep -lF 'receipt=blake3:' {} + 2>/dev/null | head -n 1 || true)"
RCPT_NONEMPTY=0
if [ -n "${RCPT_STDOUT}" ] && [ -s "${RCPT_STDOUT}" ]; then
  RCPT_NONEMPTY=1
fi
check "receipt_sync_check_stdout_nonempty_and_verified" "${RCPT_NONEMPTY}"

# 3b. Anti-false-pass tamper controls: mutated protocol hash and mutated receipt hash must fail non-zero
PILOTS_SRC="${REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
TAMPER_PROTO="${WORK}/pilots_tamper_proto.toml"
python3 -I -B -c '
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
old = "blake3:354da01801996cf0455c44a2567f64c8a28d3a377893ccb0f304d97600833bbf"
new = "blake3:0000000000000000000000000000000000000000000000000000000000000000"
assert old in src
Path(sys.argv[2]).write_text(src.replace(old, new, 1), encoding="utf-8")
' "${PILOTS_SRC}" "${TAMPER_PROTO}"
TP_RC=0
FROB_PILOT_C12_PILOTS_TOML="${TAMPER_PROTO}" \
  E2E_LOGS_ROOT="${LOGS_ROOT}/tamper_proto" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/tamper_proto" \
  /bin/bash "${TARGET}" >"${WORK}/tamper_proto.out" 2>"${WORK}/tamper_proto.err" || TP_RC=$?
check "tamper_protocol_hash_fails_nonzero (${TP_RC})" "$([ "${TP_RC}" != "0" ] && echo 1 || echo 0)"
TP_CAUGHT=0
if find "${LOGS_ROOT}/tamper_proto" "${SCRATCH_ROOT}/tamper_proto" -name '*.stderr' -exec grep -qF 'protocol hash mismatch' {} + 2>/dev/null; then
  TP_CAUGHT=1
fi
check "tamper_protocol_hash_diagnostic" "${TP_CAUGHT}"

TAMPER_RCPT="${WORK}/pilots_tamper_receipt.toml"
python3 -I -B -c '
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
old = "blake3:836150e239309da6f7f66e0f7be1c3d0b20f5e44e3e84cdefad600e1fabb571e"
new = "blake3:ffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff"
assert old in src
Path(sys.argv[2]).write_text(src.replace(old, new, 1), encoding="utf-8")
' "${PILOTS_SRC}" "${TAMPER_RCPT}"
TR_RC=0
FROB_PILOT_C12_PILOTS_TOML="${TAMPER_RCPT}" \
  E2E_LOGS_ROOT="${LOGS_ROOT}/tamper_rcpt" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/tamper_rcpt" \
  /bin/bash "${TARGET}" >"${WORK}/tamper_rcpt.out" 2>"${WORK}/tamper_rcpt.err" || TR_RC=$?
check "tamper_receipt_hash_fails_nonzero (${TR_RC})" "$([ "${TR_RC}" != "0" ] && echo 1 || echo 0)"
TR_CAUGHT=0
if find "${LOGS_ROOT}/tamper_rcpt" "${SCRATCH_ROOT}/tamper_rcpt" -name '*.stderr' -exec grep -qF 'receipt mismatch' {} + 2>/dev/null; then
  TR_CAUGHT=1
fi
check "tamper_receipt_hash_diagnostic" "${TR_CAUGHT}"

BAD_RCPTS_DIR="${WORK}/tamper_receipts_dir"
mkdir -p "${BAD_RCPTS_DIR}"
printf '{"corrupted":true}\n' > "${BAD_RCPTS_DIR}/836150e239309da6f7f66e0f7be1c3d0b20f5e44e3e84cdefad600e1fabb571e.json"
TB_RC=0
FROB_PILOT_C12_RECEIPTS_DIR="${BAD_RCPTS_DIR}" \
  E2E_LOGS_ROOT="${LOGS_ROOT}/tamper_body" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/tamper_body" \
  /bin/bash "${TARGET}" >"${WORK}/tamper_body.out" 2>"${WORK}/tamper_body.err" || TB_RC=$?
check "tamper_receipt_body_fails_nonzero (${TB_RC})" "$([ "${TB_RC}" != "0" ] && echo 1 || echo 0)"
TB_CAUGHT=0
if find "${LOGS_ROOT}/tamper_body" "${SCRATCH_ROOT}/tamper_body" -name '*.stderr' -exec grep -qF 'receipt body mismatch' {} + 2>/dev/null; then
  TB_CAUGHT=1
fi
check "tamper_receipt_body_diagnostic" "${TB_CAUGHT}"

# Preserve the frozen receipt and change only the register's no-read mean.
TAMPER_MEAN="${WORK}/pilots_tamper_mean.toml"
python3 -I -B -c '
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
key = "name = \"no_read_mean_recomputed\", observed = \"0\""
assert src.count(key) == 1
Path(sys.argv[2]).write_text(src.replace(key, key.replace("\"0\"", "\"1\"")), encoding="utf-8")
' "${PILOTS_SRC}" "${TAMPER_MEAN}"
TM_RC=0
FROB_PILOT_C12_PILOTS_TOML="${TAMPER_MEAN}" \
  E2E_LOGS_ROOT="${LOGS_ROOT}/tamper_mean" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/tamper_mean" \
  /bin/bash "${TARGET}" >"${WORK}/tamper_mean.out" 2>"${WORK}/tamper_mean.err" || TM_RC=$?
TM_CAUGHT=0
if [ "${TM_RC}" -eq 1 ] && find "${LOGS_ROOT}/tamper_mean" "${SCRATCH_ROOT}/tamper_mean" \
    -name '*.stderr' -exec grep -qF 'class metric mismatch: no_read_mean_recomputed' {} +; then
  TM_CAUGHT=1
fi
check "tamper_no_read_mean_diagnostic (${TM_RC})" "${TM_CAUGHT}"

# 4. All four potency plants via --plant exit non-zero and are caught
LINT_LOGS=("${HAPPY_LOG}")
for plant in omit-bus-influence hash-only-reuse no-memo-aa additive-peak-bus; do
  PRC=0
  E2E_LOGS_ROOT="${LOGS_ROOT}/plant_${plant}" E2E_SCRATCH_ROOT="${SCRATCH_ROOT}/plant_${plant}" \
    /bin/bash "${TARGET}" --plant "${plant}" >"${WORK}/${plant}.out" 2>"${WORK}/${plant}.err" || PRC=$?
  PLOG="$(latest_log "plant_${plant}")"
  LINT_LOGS=("${LINT_LOGS[@]}" "${PLOG}")
  check "plant_${plant}_exits_nonzero (${PRC})" "$([ "${PRC}" != "0" ] && echo 1 || echo 0)"
  caught=0
  if jq -es --arg name "${plant}:verdict_rejected_falsifier" \
      'any(.[]; .event == "assert" and .name == $name and .status == "fail")' "${PLOG}" >/dev/null; then
    caught=1
  fi
  check "plant_${plant}_caught_in_log" "${caught}"
  witness=0
  if jq -es --arg name "potency_${plant}_witness" \
      'any(.[]; .event == "assert" and .name == $name and .status == "pass")' "${HAPPY_LOG}" >/dev/null; then
    witness=1
  fi
  check "plant_${plant}_specific_witness" "${witness}"
done

# 5. Lint every emitted NDJSON log with frob-e2e lint
if [ -x "${E2E_TOOL}" ]; then
  for f in "${LINT_LOGS[@]}"; do
    base="$(basename "${f}")"
    LRC=0
    "${E2E_TOOL}" lint "${f}" >"${WORK}/${base}.lint.out" 2>"${WORK}/${base}.lint.err" || LRC=$?
    check "frob_e2e_lint_${base} (${LRC})" "$([ "${LRC}" = "0" ] && echo 1 || echo 0)"
  done
fi

printf 'pilot_c12_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
