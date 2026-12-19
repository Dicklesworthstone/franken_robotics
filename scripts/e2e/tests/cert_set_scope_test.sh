#!/usr/bin/env bash
# Build-free unit & behavioral replay test suite for scripts/e2e/cert_set_scope.sh
# (frob-cert-set-scope-24ghi / N12-03 / N12-04).
# Exercises the real script, pure-Python BLAKE3 + 6/3/2/1 oracle, all 3 --verify-plants
# arms, fail-closed missed-plant and missing-binary controls, and real frob-e2e lint
# without invoking real Cargo. Bash 3.2 (macOS) and BASH_COMPAT=5.0 compatible.
# Never deletes any file or directory (AGENTS.md Rule 6).

set -euo pipefail

HERE="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${HERE}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/cert_set_scope.sh"
FROB_E2E="${FROB_E2E_TOOL:-${FROB_E2E_BIN:-${REPO_ROOT}/target/debug/frob-e2e}}"

SCRATCH_BASE="${TMPDIR:-/tmp}"
WORK_ROOT="$(mktemp -d "${SCRATCH_BASE%/}/frob-cert-set-scope-test.XXXXXX")"
PASS_COUNT=0
FAIL_COUNT=0

pass() {
  PASS_COUNT=$((PASS_COUNT + 1))
  printf 'PASS  %s\n' "$1"
}

fail() {
  FAIL_COUNT=$((FAIL_COUNT + 1))
  printf 'FAIL  %s: %s\n' "$1" "$2" >&2
}

# 1. Dry-run exits 77 and prints all 5 steps with offline debug=0 flags.
dry_out="${WORK_ROOT}/dry.out"
dry_rc=0
E2E_LOGS_ROOT="${WORK_ROOT}/dry_logs" \
  E2E_SCRATCH_ROOT="${WORK_ROOT}/dry_scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${dry_out}" 2>&1 || dry_rc=$?
if [ "${dry_rc}" -eq 77 ] \
  && grep -Fq "profile.dev.debug=0" "${dry_out}" \
  && grep -Fq "profile.test.debug=0" "${dry_out}" \
  && grep -Fq "frob-cert-set-scope-24ghi" "${dry_out}"; then
  pass "dry_run_exits_77_with_offline_debug0_flags"
else
  fail "dry_run_exits_77_with_offline_debug0_flags" "rc=${dry_rc} out=$(cat "${dry_out}")"
fi

# 2. Pure-Python BLAKE3 self-check and 6/3/2/1 odd-level fixture generation.
helper_py="${WORK_ROOT}/extracted_helper.py"
python3 -B - "${TARGET_SCRIPT}" "${helper_py}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
marker = 'cat > "${dest}" <<\'PY\'\n'
py = src.split(marker, 1)[1].split("\nPY\n}", 1)[0]
pathlib.Path(sys.argv[2]).write_text(py, encoding="utf-8")
PY

if python3 -B "${helper_py}" self-check | grep -Fq "blake3_self_check=ok"; then
  pass "pure_python_blake3_self_check"
else
  fail "pure_python_blake3_self_check" "self-check failed"
fi

gen_dir="${WORK_ROOT}/gen_inputs"
gen_manifest="${WORK_ROOT}/gen_manifest.json"
gen_out="$(python3 -B "${helper_py}" generate "${gen_dir}" "${gen_manifest}")"
if printf '%s' "${gen_out}" | grep -Fq "six_root=47fd05684e3b429ad8b45aab975488695c7d39129a46da264ff0f471e928f0b3" \
  && printf '%s' "${gen_out}" | grep -Fq "widths=[6, 3, 2, 1]" \
  && python3 -B - "${gen_manifest}" <<'PY'
import json, pathlib, sys
m = json.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))
assert m["six_root"] == "47fd05684e3b429ad8b45aab975488695c7d39129a46da264ff0f471e928f0b3", m["six_root"]
assert m["pair_root"] == "6b71d5ceeb1a20479d09f14523a25eb6ae5e4f9a5b359ed87882c7546bdf56fc", m["pair_root"]
assert m["u_root"] == "c36a67905de05713973929c5f1f93e958aaa9ee32583636aee06e40de636cafd", m["u_root"]
PY
then
  pass "six_leaf_odd_carry_oracle_fixture_generation"
else
  fail "six_leaf_odd_carry_oracle_fixture_generation" "unexpected gen_out=${gen_out}"
fi

# 3. Create synthetic frob-verify stubs (authentic rejector + buggy acceptor) for behavioral plant replays.
GOOD_STUB="${WORK_ROOT}/good_frob_verify"
cat > "${GOOD_STUB}" <<'PY'
#!/usr/bin/env python3
import json, sys
args = sys.argv[1:]
if "--canonical-only" in args and "--query" in args:
    print("frob-verify: --canonical-only cannot be combined with --query", file=sys.stderr)
    sys.exit(3)
if "--json" in args and "empty.json" in args:
    print(json.dumps({
        "overall": "reject",
        "set": {
            "rule": "schema.missing-field",
            "path": "bundles[2].schema",
            "recomputed": False,
            "merkle_root": None,
            "level_widths": [],
        },
        "reports": [],
    }))
    sys.exit(3)
print("unexpected args", args, file=sys.stderr)
sys.exit(2)
PY
chmod +x "${GOOD_STUB}"

BUGGY_STUB="${WORK_ROOT}/buggy_frob_verify"
cat > "${BUGGY_STUB}" <<'PY'
#!/usr/bin/env python3
import json, sys
print(json.dumps({"overall": "accept", "reports": []}))
sys.exit(0)
PY
chmod +x "${BUGGY_STUB}"

# 4. All 3 --verify-plants arms catch authentically (exit 1, plant-named failed assert, real frob-e2e lint 0).
for plant in append-empty-to-dup append-empty-to-mismatch canonical-only-with-query; do
  plogs="${WORK_ROOT}/logs_${plant}"
  pscratch="${WORK_ROOT}/scratch_${plant}"
  prc=0
  E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${plogs}" \
    E2E_SCRATCH_ROOT="${pscratch}" \
    FROB_VERIFY_BIN="${GOOD_STUB}" \
    FROB_E2E_TOOL="${FROB_E2E}" \
    /bin/bash "${TARGET_SCRIPT}" > "${WORK_ROOT}/${plant}.out" 2> "${WORK_ROOT}/${plant}.err" || prc=$?
  ndjson="$(find "${plogs}" -maxdepth 3 -name '*.ndjson' | head -n 1)"
  if [ "${prc}" -eq 1 ] && [ -n "${ndjson}" ] && [ -f "${ndjson}" ] \
    && grep -Fq "\"name\":\"${plant}:auditor_rejected_plant\"" "${ndjson}" \
    && grep -Fq "\"status\":\"fail\"" "${ndjson}"; then
    pass "plant_${plant}_authentic_catch_exit_1"
  else
    fail "plant_${plant}_authentic_catch_exit_1" "rc=${prc} ndjson=${ndjson}"
  fi
  if [ -x "${FROB_E2E}" ]; then
    if "${FROB_E2E}" lint "${ndjson}" > "${WORK_ROOT}/lint_${plant}.out" 2>&1; then
      pass "plant_${plant}_real_frob_e2e_lint_zero_findings"
    else
      fail "plant_${plant}_real_frob_e2e_lint_zero_findings" "$(cat "${WORK_ROOT}/lint_${plant}.out")"
    fi
  fi
done

# 5. Fail-closed missed-plant negative control: buggy auditor returning accept exits 0 (caught by run-all --verify-plants).
miss_logs="${WORK_ROOT}/logs_missed"
miss_rc=0
E2E_PLANT_FAILURE="append-empty-to-dup" \
  E2E_LOGS_ROOT="${miss_logs}" \
  E2E_SCRATCH_ROOT="${WORK_ROOT}/scratch_missed" \
  FROB_VERIFY_BIN="${BUGGY_STUB}" \
  FROB_E2E_TOOL="${FROB_E2E}" \
  /bin/bash "${TARGET_SCRIPT}" > "${WORK_ROOT}/missed.out" 2> "${WORK_ROOT}/missed.err" || miss_rc=$?
miss_ndjson="$(find "${miss_logs}" -maxdepth 3 -name '*.ndjson' | head -n 1)"
if [ "${miss_rc}" -eq 0 ] && [ -n "${miss_ndjson}" ] && grep -Fq "auditor_missed_plant" "${miss_ndjson}"; then
  pass "missed_plant_exits_0_so_verify_plants_flags_uncaught"
else
  fail "missed_plant_exits_0_so_verify_plants_flags_uncaught" "rc=${miss_rc} ndjson=${miss_ndjson}"
fi

# 6. Fail-closed missing-binary control: stub cargo failing build must exit 2 (never count as caught).
FAKE_BIN="${WORK_ROOT}/fake_bin"
mkdir -p "${FAKE_BIN}"
cat > "${FAKE_BIN}/cargo" <<'SH'
#!/bin/sh
exit 101
SH
chmod +x "${FAKE_BIN}/cargo"

missbin_logs="${WORK_ROOT}/logs_missbin"
missbin_rc=0
PATH="${FAKE_BIN}:${PATH}" \
  E2E_PLANT_FAILURE="append-empty-to-dup" \
  E2E_LOGS_ROOT="${missbin_logs}" \
  E2E_SCRATCH_ROOT="${WORK_ROOT}/scratch_missbin" \
  FROB_E2E_CARGO_TARGET_DIR="${WORK_ROOT}/empty_target" \
  FROB_VERIFY_BIN="${WORK_ROOT}/does_not_exist" \
  FROB_E2E_TOOL="${FROB_E2E}" \
  /bin/bash "${TARGET_SCRIPT}" > "${WORK_ROOT}/missbin.out" 2> "${WORK_ROOT}/missbin.err" || missbin_rc=$?
if [ "${missbin_rc}" -eq 2 ]; then
  pass "missing_binary_fails_closed_exit_2"
else
  fail "missing_binary_fails_closed_exit_2" "expected rc=2 got rc=${missbin_rc}"
fi

printf '\ncert_set_scope_test: %d passed, %d failed\n' "${PASS_COUNT}" "${FAIL_COUNT}"
[ "${FAIL_COUNT}" -eq 0 ]
