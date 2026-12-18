#!/usr/bin/env bash
# Build-free unit test for scripts/e2e/numerics_ka_registry.sh (N35-KA).
# Verifies syntax, dry-run exit 77, header metadata (including empty gates=),
# literal e2e_plant arms, all 3 scratch plants, parser handling of libtest inline
# prefix, behavioral catch verifier (_plant_output_proves_catch), and live 21 rows.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/numerics_ka_registry.sh"

pass() { printf 'PASS: %s\n' "$1"; }
fail() { printf 'FAIL: %s\n' "$1" >&2; exit 1; }

bash -n "${TARGET}" || fail "syntax check failed"
pass "syntax check passes"

dry_rc=0
E2E_DRY_RUN=1 bash "${TARGET}" --dry-run >/dev/null 2>&1 || dry_rc=$?
[ "${dry_rc}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_rc}"
pass "E2E_DRY_RUN=1 exits 77"

header="$(sed -n '2p' "${TARGET}")"
case "${header}" in
  *"bead=N35-KA"*"milestone=M1"*"labels=spark,registry"*"gates= "*"plants=ka786-pad-zero,ka791-drop-control,ka789-n-300"*)
    pass "header metadata matches N35-KA contract (including empty gates=)"
    ;;
  *)
    fail "header metadata mismatch: ${header}"
    ;;
esac

for p in ka786-pad-zero ka791-drop-control ka789-n-300; do
  grep -F "e2e_plant \"${p}\"" "${TARGET}" >/dev/null || fail "missing literal e2e_plant \"${p}\""
done
pass "all 3 declared plants match literal e2e_plant contract"

# Verify scratch tree staging, all 3 scratch plants, parser helper, and catch verifier.
# shellcheck source=scripts/e2e/numerics_ka_registry.sh
source "${TARGET}"

WORK="$(mktemp -d "${TMPDIR:-/tmp}/numerics-ka-test.XXXXXX")"

for p in ka786-pad-zero ka791-drop-control ka789-n-300; do
  tree="${WORK}/tree_${p}"
  _make_numerics_scratch_tree "${REPO_ROOT}" "${tree}"
  [ -f "${tree}/docs/derivations/fixture-cart-sill-dock/ka-602.md" ] \
    || fail "_make_numerics_scratch_tree dropped nested derivations for ${p}"
  _apply_numerics_plant_python "${tree}" "${p}"
done
pass "all 3 scratch plants stage (incl. nested derivations) and mutate isolated copies cleanly"

if grep -E '^[[:space:]]*[^#]*\be2e_expect_caught\b' "${TARGET}" >/dev/null 2>&1; then
  fail "numerics_ka_registry.sh must not use generic e2e_expect_caught"
fi
if grep -Fq 'e2e_metric "numerics_ka_controls_caught" "3"' "${TARGET}"; then
  fail "numerics_ka_registry.sh must tally controls_caught dynamically, not hardcode 3"
fi
pass "no generic e2e_expect_caught and no hardcoded controls_caught metric"

[ "$(_validate_numerics_row "KA-785" "GATE-SPARK-15" "M2" "G5" "obligation: control" "1" "not due")" = "ok" ] \
  || fail "_validate_numerics_row rejected valid stated KA-785 row"
[ "$(_validate_numerics_row "KA-800" "-" "M2" "G5" "obligation: control" "1" "bound")" = "ok" ] \
  || fail "_validate_numerics_row rejected valid empty-owner KA-800 row"
[ "$(_validate_numerics_row "KA-792" "GATE-SPARK-05" "M2" "G1" "obligation: control" "0" "not due")" = "ok" ] \
  || fail "_validate_numerics_row rejected valid none-stated KA-792 row"
[ "$(_validate_numerics_row "KA-785" "GATE-SPARK-15" "M2" "G5" "obligation: control" "0" "not due")" != "ok" ] \
  || fail "_validate_numerics_row accepted nc=0 on stated-control KA-785"
[ "$(_validate_numerics_row "KA-792" "GATE-SPARK-05" "M2" "G1" "obligation: control" "1" "not due")" != "ok" ] \
  || fail "_validate_numerics_row accepted nc=1 on none-stated KA-792"
[ "$(_validate_numerics_row "KA-800" "GATE-BOGUS" "M2" "G5" "obligation: control" "1" "bound")" != "ok" ] \
  || fail "_validate_numerics_row accepted non-empty owner on KA-800"
pass "_validate_numerics_row enforces per-row id/owner/due/tier/nc/binding contract"

cat > "${WORK}/sample_out.txt" <<'TXT'
running 1 test
test numerics_ka_check ... NUMERICS_KA_ROW	KA-785	GATE-SPARK-15	M2	G5	obligation: control	1	not due
NUMERICS_KA_ROW	KA-800	-	M2	G5	obligation: control	1	bound
NUMERICS_KA_SUMMARY rows=21 stated=12 open_controls=9 bound=2 not_due=19 unbound=0
ok
TXT

parsed="$(_parse_numerics_ka_output "${WORK}/sample_out.txt")"
printf '%s\n' "${parsed}" | grep -F "SUMMARY 21 12 9 2 19 0" >/dev/null \
  || fail "summary parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-785\tGATE-SPARK-15\tM2\tG5\tobligation: control\t1\tnot due' >/dev/null \
  || fail "inline-prefix row parse failed: ${parsed}"
printf '%s\n' "${parsed}" | grep -F $'ROW\tKA-800\t-\tM2\tG5\tobligation: control\t1\tbound' >/dev/null \
  || fail "KA-800 row parse failed: ${parsed}"
pass "_parse_numerics_ka_output parses inline libtest prefix and summary cleanly"

cat > "${WORK}/good_catch.log" <<'TXT'
test numerics_ka_check ... FAILED
thread 'numerics_ka_check' panicked at 'numerics_ka_check literal mismatch: KA-786: truth.value.sum_bits mismatch: actual=Str("0x00000000") expected=Str("0x80000000")'
TXT
_plant_output_proves_catch "101" "${WORK}/good_catch.log" "numerics_ka_check" "KA-786" "0x80000000" \
  || fail "_plant_output_proves_catch rejected valid catch log"

cat > "${WORK}/compile_err.log" <<'TXT'
error[E0425]: cannot find value `KA-786` (`0x80000000`)
TXT
if _plant_output_proves_catch "101" "${WORK}/compile_err.log" "numerics_ka_check" "KA-786" "0x80000000"; then
  fail "_plant_output_proves_catch accepted compile error without libtest FAILED line"
fi
if _plant_output_proves_catch "0" "${WORK}/good_catch.log" "numerics_ka_check" "KA-786" "0x80000000"; then
  fail "_plant_output_proves_catch accepted exit 0"
fi
pass "_plant_output_proves_catch requires exit 101, libtest FAILED line, and diagnostic tokens"

python3 -B - "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" <<'PY'
import pathlib, sys, tomllib
ka = tomllib.loads(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"))["ka"]
nums = [r for r in ka if r.get("id", "").startswith("KA-") and 785 <= int(r["id"][3:]) <= 805]
assert len(nums) == 21, f"expected 21 numerics rows, got {len(nums)}"
assert all(r["tolerance"]["kind"] != "to-set" for r in nums), "no numerics row may be to-set"
r786 = next(r for r in nums if r["id"] == "KA-786")
assert r786["truth"]["value"]["sum_bits"] == "0x80000000"
r789 = next(r for r in nums if r["id"] == "KA-789")
assert r789["truth"]["value"]["min_admissible_n"] == 299
r791 = next(r for r in nums if r["id"] == "KA-791")
assert "GATE-SPARK-05" in r791["control"]["text"] and not r791["control"]["text"].lower().startswith("none stated")
for eid in ("KA-800", "KA-803", "KA-805"):
    r = next(x for x in nums if x["id"] == eid)
    assert r["owner"] == "", f"{eid} must have empty owner"
PY
pass "live known_answers.toml has 21 numerics rows, 0 to-set, and exact KA-786/789/791/empty-owner invariants"

# Behavioral replay through real frob-e2e emitter & linter exercising the actual
# `_eval_numerics_plant_result` function for normal runs, missed/errored controls,
# and all three --verify-plants arms (authentic catch vs survived/crashed plant).
E2E_BIN="${FROB_E2E_TOOL:-${REPO_ROOT}/target/debug/frob-e2e}"
if [ -x "${E2E_BIN}" ]; then
  cat > "${WORK}/good_ka786.log" <<'TXT'
test numerics_ka_check ... FAILED
KA-786: truth.value.sum_bits mismatch: actual=Str("0x00000000") expected=Str("0x80000000")
TXT
  cat > "${WORK}/good_ka791.log" <<'TXT'
test numerics_ka_check ... FAILED
KA-791 control text missing or altered (`obligation: control`)
TXT
  cat > "${WORK}/good_ka789.log" <<'TXT'
test numerics_ka_check ... FAILED
KA-789: truth.value.min_admissible_n mismatch: actual=300 expected=299
TXT
  cat > "${WORK}/missed.log" <<'TXT'
test numerics_ka_check ... ok
TXT

  REPLAY_DRV="${WORK}/replay_driver.sh"
  cat > "${REPLAY_DRV}" <<'DRV'
#!/usr/bin/env bash
set -euo pipefail
target_script="$1"
mode="$2"
work_dir="$3"
# shellcheck source=scripts/e2e/lib.sh
source "${target_script}"
e2e_init "numerics_ka_registry" "N35-KA"
_CONTROLS_CAUGHT=0

p1_rc=101; p1_log="${work_dir}/good_ka786.log"
p2_rc=101; p2_log="${work_dir}/good_ka791.log"
p3_rc=101; p3_log="${work_dir}/good_ka789.log"
case "${mode}" in
  normal-ok|active-ok) ;;
  miss-p1) p1_rc=0; p1_log="${work_dir}/missed.log" ;;
  crash-p1) p1_rc=127; p1_log="${work_dir}/compile_err.log" ;;
  compile-p1) p1_rc=101; p1_log="${work_dir}/compile_err.log" ;;
  miss-p3) p3_rc=0; p3_log="${work_dir}/missed.log" ;;
  *) exit 99 ;;
esac

e2e_step "plant_ka786-pad-zero" "Replay ka786-pad-zero"
_eval_numerics_plant_result "ka786-pad-zero" "${p1_rc}" "${p1_log}" "KA-786" "0x80000000"
e2e_step "plant_ka791-drop-control" "Replay ka791-drop-control"
_eval_numerics_plant_result "ka791-drop-control" "${p2_rc}" "${p2_log}" "KA-791" "control"
e2e_step "plant_ka789-n-300" "Replay ka789-n-300"
_eval_numerics_plant_result "ka789-n-300" "${p3_rc}" "${p3_log}" "KA-789" "299"
e2e_metric "numerics_ka_controls_caught" "${_CONTROLS_CAUGHT}" "controls" "==" "3"
DRV

  # 1. Normal run with 3/3 authentic catches -> exit 0, lint 0, controls_caught=3, missed=0
  norm_logs="${WORK}/logs_norm_ok"
  mkdir -p "${norm_logs}"
  norm_rc=0
  FROB_E2E_TOOL="${E2E_BIN}" E2E_LOGS_ROOT="${norm_logs}" E2E_PLANT_FAILURE="" \
    bash "${REPLAY_DRV}" "${TARGET}" "normal-ok" "${WORK}" >/dev/null 2>&1 || norm_rc=$?
  [ "${norm_rc}" -eq 0 ] || fail "normal-ok replay exited ${norm_rc} (expected 0)"
  norm_stem="$(cat "${norm_logs}/numerics_ka_registry/LATEST")"
  norm_log="${norm_logs}/numerics_ka_registry/${norm_stem}.ndjson"
  "${E2E_BIN}" lint "${norm_log}" >/dev/null || fail "normal-ok log failed frob-e2e lint"
  python3 -B - "${norm_log}" <<'PY'
import json, sys
s = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8") if json.loads(l).get("event") == "summary"][-1]
assert s["controls_caught"] == 3 and s["controls_missed"] == 0, s
assert s["asserts_failed"] == 0 and s["gates"] == [], s
PY
  pass "behavioral normal replay passes frob-e2e lint with controls_caught=3, gates=[]"

  # 2. Normal run fail-closed negatives: missed (exit 0), crash (exit 127), compile error (exit 101)
  for bad_mode in miss-p1 crash-p1 compile-p1; do
    bad_logs="${WORK}/logs_${bad_mode}"
    mkdir -p "${bad_logs}"
    bad_rc=0
    FROB_E2E_TOOL="${E2E_BIN}" E2E_LOGS_ROOT="${bad_logs}" E2E_PLANT_FAILURE="" \
      bash "${REPLAY_DRV}" "${TARGET}" "${bad_mode}" "${WORK}" >/dev/null 2>&1 || bad_rc=$?
    [ "${bad_rc}" -eq 1 ] || fail "normal negative ${bad_mode} exited ${bad_rc} (expected 1)"
    bad_stem="$(cat "${bad_logs}/numerics_ka_registry/LATEST")"
    bad_log="${bad_logs}/numerics_ka_registry/${bad_stem}.ndjson"
    "${E2E_BIN}" lint "${bad_log}" >/dev/null || fail "normal negative ${bad_mode} failed frob-e2e lint"
    python3 -B - "${bad_log}" "${bad_mode}" <<'PY'
import json, sys
s = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8") if json.loads(l).get("event") == "summary"][-1]
assert s["controls_caught"] == 2 and s["controls_missed"] == 1, (sys.argv[2], s)
assert s["asserts_failed"] >= 2, (sys.argv[2], s)
PY
  done
  pass "behavioral normal replay rejects missed (exit 0), exit 127, and compile error (controls_missed=1, metric 2!=3)"

  # 3. --verify-plants authentic catches for all 3 declared plants -> exit 1, lint 0, 1 plant-named fail
  for p in ka786-pad-zero ka791-drop-control ka789-n-300; do
    p_logs="${WORK}/logs_plant_${p}"
    mkdir -p "${p_logs}"
    p_rc=0
    FROB_E2E_TOOL="${E2E_BIN}" E2E_LOGS_ROOT="${p_logs}" E2E_PLANT_FAILURE="${p}" \
      bash "${REPLAY_DRV}" "${TARGET}" "active-ok" "${WORK}" >/dev/null 2>&1 || p_rc=$?
    [ "${p_rc}" -eq 1 ] || fail "--verify-plants ${p} exited ${p_rc} (expected 1)"
    p_stem="$(cat "${p_logs}/numerics_ka_registry/LATEST")"
    p_log="${p_logs}/numerics_ka_registry/${p_stem}.ndjson"
    "${E2E_BIN}" lint "${p_log}" >/dev/null || fail "--verify-plants ${p} failed frob-e2e lint"
    python3 -B - "${p_log}" "${p}" <<'PY'
import json, sys
failed = []
for line in open(sys.argv[1], encoding="utf-8"):
    ev = json.loads(line)
    if ev.get("event") == "assert" and ev.get("status") == "fail":
        failed.append(ev.get("name", ""))
assert len(failed) == 1 and sys.argv[2] in failed[0], (sys.argv[2], failed)
PY
  done
  pass "behavioral --verify-plants catches all 3 plants (exit 1, lint 0, exact plant-named assert)"

  # 4. --verify-plants negative controls: survived plant (exit 0) and crash (exit 127) must NOT count as caught!
  for pair in "ka786-pad-zero:miss-p1" "ka786-pad-zero:crash-p1" "ka789-n-300:miss-p3"; do
    p="${pair%%:*}"
    m="${pair#*:}"
    s_logs="${WORK}/logs_surv_${p}_${m}"
    mkdir -p "${s_logs}"
    s_rc=0
    FROB_E2E_TOOL="${E2E_BIN}" E2E_LOGS_ROOT="${s_logs}" E2E_PLANT_FAILURE="${p}" \
      bash "${REPLAY_DRV}" "${TARGET}" "${m}" "${WORK}" >/dev/null 2>&1 || s_rc=$?
    [ "${s_rc}" -eq 2 ] || fail "--verify-plants negative ${pair} exited ${s_rc} (expected 2)"
    s_stem="$(cat "${s_logs}/numerics_ka_registry/LATEST")"
    s_log="${s_logs}/numerics_ka_registry/${s_stem}.ndjson"
    "${E2E_BIN}" lint "${s_log}" >/dev/null || fail "--verify-plants negative ${pair} failed frob-e2e lint"
    python3 -B - "${s_log}" "${p}" "${pair}" <<'PY'
import json, sys
failed = []
for line in open(sys.argv[1], encoding="utf-8"):
    ev = json.loads(line)
    if ev.get("event") == "assert" and ev.get("status") == "fail":
        failed.append(ev.get("name", ""))
assert len(failed) == 1 and sys.argv[2] not in failed[0], (sys.argv[3], failed)
PY
  done
  pass "behavioral --verify-plants refuses survived (exit 0) and crashed (exit 127) plants (exit 2, unrelated assert)"
fi

printf 'ALL 14 CHECKS PASSED\n'
