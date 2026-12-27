#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_obligations.sh (N38b-49).
# Verifies STD-E2E header/contract, Rule 2/3/6 compliance, dry-run exit 77,
# run-all.sh --label registry selection, chapter-count helper, burn-down
# monotonicity comparator, and both scratch plant mutators without running cargo.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_obligations.sh"
RUN_ALL="${REPO_ROOT}/scripts/e2e/run-all.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

printf 'ka_obligations_test.sh: auditing %s\n' "${TARGET}"

# 1. File exists and is executable
if [ -x "${TARGET}" ]; then
  pass "ka_obligations.sh is executable"
else
  fail "ka_obligations.sh is missing or not executable"
fi

# 2. Required STD-E2E header fields
HEADER_LINE="$(sed -n '2p' "${TARGET}")"
for token in \
  "bead=N38b-49" \
  "milestone=M0" \
  "labels=gauntlet,registry" \
  "gates=GATE-GAUNT-02,GATE-GAUNT-01" \
  "seed=0" \
  "needs=cpu" \
  "plants=undated-count-change,obligation-counted-as-pass,dropped-chapter,boundary-only-control,safe-side-control,control-row-counted"; do
  case "${HEADER_LINE}" in
    *"${token}"*) pass "header contains ${token}" ;;
    *) fail "header missing ${token} (got: ${HEADER_LINE})" ;;
  esac
done

# Ensure every declared plant (3 N38b-49 + 3 N38b-28) has an early-exit --verify-plants arm with plant-named cmd & assert
for plant in \
  "undated-count-change" \
  "obligation-counted-as-pass" \
  "dropped-chapter" \
  "boundary-only-control" \
  "safe-side-control" \
  "control-row-counted"; do
  if grep -Fq -- "e2e_plant \"${plant}\"" "${TARGET}" \
    && grep -Fq -- "--name \"plant_${plant}\"" "${TARGET}" \
    && grep -Fq -- "\"${plant}:" "${TARGET}"; then
    pass "--verify-plants arm for ${plant} uses plant-named cmd and assert"
  else
    fail "--verify-plants arm for ${plant} missing plant-named cmd or assert"
  fi
done

# Verify all four N38b-28 controls-* steps are implemented
for step_name in "controls-rule" "controls-boundary" "controls-ka033" "controls-burn-down"; do
  if grep -Fq -- "e2e_step \"${step_name}\"" "${TARGET}"; then
    pass "defines N38b-28 step ${step_name}"
  else
    fail "missing N38b-28 step ${step_name}"
  fi
done

# 3. Rule 2 (isolated target dir), Rule 3 (disk preflight), Rule 6 (no deletions), no self-recording
if grep -Fq 'frob_target_dir ka-obligations' "${TARGET}"; then
  pass "exports isolated CARGO_TARGET_DIR via frob_target_dir (Rule 2)"
else
  fail "missing frob_target_dir isolation (Rule 2)"
fi

if grep -Fq 'frob_disk_preflight' "${TARGET}"; then
  pass "runs frob_disk_preflight before cargo work (Rule 3)"
else
  fail "missing frob_disk_preflight (Rule 3)"
fi

if grep -E '^[[:space:]]*[^#]*\b(rm|rmdir|unlink)\b' "${TARGET}" >/dev/null 2>&1; then
  fail "ka_obligations.sh contains a deleting command (violates Rule 6)"
else
  pass "no deleting commands in ka_obligations.sh (Rule 6)"
fi

if grep -E '^[[:space:]]*[^#]*record_gate' "${TARGET}" >/dev/null 2>&1; then
  fail "ka_obligations.sh must never invoke record_gate (STD-E2E self-recording rule)"
else
  pass "never invokes record_gate"
fi

# 4. STD-E2E lint invariants: all six plants use e2e_assert_libtest_control (no generic e2e_expect_caught);
#    no unthresholded --gate e2e_metric; no unregistered reason= tokens.
if grep -E '^[[:space:]]*[^#]*\be2e_expect_caught\b' "${TARGET}" >/dev/null 2>&1; then
  fail "ka_obligations.sh must use e2e_assert_libtest_control instead of generic e2e_expect_caught"
else
  pass "no generic e2e_expect_caught calls (hardened with e2e_assert_libtest_control)"
fi

if grep -Fq 'e2e_assert_libtest_control "undated-count-change" "GATE-GAUNT-02"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "obligation-counted-as-pass" "GATE-GAUNT-02"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "dropped-chapter" "GATE-GAUNT-01"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "boundary-only-control" "GATE-GAUNT-01"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "safe-side-control" "GATE-GAUNT-01"' "${TARGET}" \
  && grep -Fq 'e2e_assert_libtest_control "control-row-counted" "GATE-GAUNT-01"' "${TARGET}"; then
  pass "all six plants call e2e_assert_libtest_control covering GATE-GAUNT-02 and GATE-GAUNT-01"
else
  fail "missing e2e_assert_libtest_control coverage for one or more plants"
fi

_bad_metrics="$(python3 -B - "${TARGET}" <<'PY'
import pathlib, re, sys
bad = []
for lineno, line in enumerate(pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines(), 1):
    s = line.strip()
    if s.startswith("#") or "e2e_metric " not in s or "--gate" not in s:
        continue
    if not re.search(r'"(==|<=|>=|<|>)"', s):
        bad.append(f"{lineno}: {s}")
print("\n".join(bad))
PY
)"
if [ -z "${_bad_metrics}" ]; then
  pass "every --gate e2e_metric carries an explicit threshold operator"
else
  fail "unthresholded --gate e2e_metric found: ${_bad_metrics}"
fi

# Pure-bash substring check avoiding `pipefail` + `| grep -Fq` SIGPIPE races.
has_substr() {
  case "$1" in
    *"$2"*) return 0 ;;
    *) return 1 ;;
  esac
}

# 5. Milestone selection & propagation through run-all.sh (M0 exact, M3 exact rejected, --through M3 propagated)
_list_out="$("/bin/bash" "${RUN_ALL}" --label registry --milestone M0 --list 2>&1)" || true
if has_substr "${_list_out}" "ka_obligations.sh"; then
  pass "selected by run-all.sh --label registry --milestone M0 --list"
else
  fail "run-all.sh --label registry --milestone M0 --list did not list ka_obligations.sh"
fi

_m3_exact_rc=0
_m3_exact_out="$("/bin/bash" "${RUN_ALL}" --script ka_obligations --label registry --milestone M3 --list 2>&1)" || _m3_exact_rc=$?
if [ "${_m3_exact_rc}" -eq 2 ]; then
  pass "run-all.sh --milestone M3 preserves exact STD-E2E selection (exit 2)"
else
  fail "run-all.sh --script ka_obligations --milestone M3 --list expected exit 2, got ${_m3_exact_rc} (${_m3_exact_out})"
fi

_through_list_rc=0
_through_list_out="$("/bin/bash" "${RUN_ALL}" --script ka_obligations --label registry --through M3 --list 2>&1)" || _through_list_rc=$?
if [ "${_through_list_rc}" -eq 0 ] && has_substr "${_through_list_out}" "ka_obligations.sh"; then
  pass "selected by run-all.sh --script ka_obligations --label registry --through M3 --list"
else
  fail "run-all.sh --through M3 --list failed (rc=${_through_list_rc}, out=${_through_list_out})"
fi

# 6. --dry-run exits 77, reports all four steps, and routes M0 / --through M3 target milestone
_dry_rc=0
_dry_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE "/bin/bash" "${TARGET}" --dry-run 2>&1)" || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run exited ${_dry_rc}, expected 77"
fi
for step_tok in "milestone=M0" "FROB_OBLIGATIONS_MILESTONE=M0" "step 1 (coverage)" "step 2 (burn-down)" "step 3 (controls)" "step 4 (plants)"; do
  if has_substr "${_dry_out}" "${step_tok}"; then
    pass "--dry-run reports ${step_tok}"
  else
    fail "--dry-run missing ${step_tok}"
  fi
done

SCRATCH_RUNALL="$(mktemp -d "${TMPDIR:-/tmp}/frob_ka_oblig_runall.XXXXXX")"

_runall_m3_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE E2E_DRY_RUN=1 \
  "/bin/bash" "${RUN_ALL}" --script ka_obligations --label registry --through M3 --logs-dir "${SCRATCH_RUNALL}/logs_m3" 2>&1)" || true
if has_substr "${_runall_m3_out}" "[dry-run] milestone=M3" \
  && has_substr "${_runall_m3_out}" "FROB_OBLIGATIONS_MILESTONE=M3" \
  && has_substr "${_runall_m3_out}" "SKIP  ka_obligations" \
  && has_substr "${_runall_m3_out}" "exit=77 lint=0"; then
  pass "run-all.sh --through M3 propagates milestone=M3 and FROB_OBLIGATIONS_MILESTONE=M3 with lint=0"
else
  fail "run-all.sh --through M3 did not propagate M3 cleanly (out: ${_runall_m3_out})"
fi

_runall_m0_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE E2E_DRY_RUN=1 \
  "/bin/bash" "${RUN_ALL}" --script ka_obligations --label registry --milestone M0 --logs-dir "${SCRATCH_RUNALL}/logs_m0" 2>&1)" || true
if has_substr "${_runall_m0_out}" "[dry-run] milestone=M0" \
  && has_substr "${_runall_m0_out}" "FROB_OBLIGATIONS_MILESTONE=M0" \
  && has_substr "${_runall_m0_out}" "exit=77 lint=0"; then
  pass "run-all.sh --milestone M0 preserves milestone=M0 and FROB_OBLIGATIONS_MILESTONE=M0 with lint=0"
else
  fail "run-all.sh --milestone M0 dry-run mismatch (out: ${_runall_m0_out})"
fi

_pos_m3_rc=0
_pos_m3_out="$(env -u FROB_MILESTONE -u E2E_THROUGH_MILESTONE -u E2E_MILESTONE "/bin/bash" "${TARGET}" --dry-run M3 2>&1)" || _pos_m3_rc=$?
if [ "${_pos_m3_rc}" -eq 77 ] \
  && has_substr "${_pos_m3_out}" "[dry-run] milestone=M3" \
  && has_substr "${_pos_m3_out}" "FROB_OBLIGATIONS_MILESTONE=M3"; then
  pass "positional M3 arg selects milestone=M3 and FROB_OBLIGATIONS_MILESTONE=M3"
else
  fail "positional M3 arg failed (rc=${_pos_m3_rc}, out=${_pos_m3_out})"
fi

# 7. Source library helpers and test them on isolated scratch copies under TMPDIR
# shellcheck source=scripts/e2e/ka_obligations.sh
source "${TARGET}"

SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob_ka_oblig_selftest.XXXXXX")"

_tsv="${SCRATCH}/chapters.tsv"
_dump_chapter_counts_tsv \
  "${REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml" \
  "${REPO_ROOT}/crates/frob-conformance/tests/fixtures/ka_seed/plan_time_835.toml" \
  > "${_tsv}"
_ch_count="$(wc -l < "${_tsv}" | tr -d ' ')"
if [ "${_ch_count}" -eq 35 ]; then
  pass "_dump_chapter_counts_tsv emits 35 chapters"
else
  fail "_dump_chapter_counts_tsv emitted ${_ch_count} chapters, expected 35"
fi
_ch_bad="$(awk -F "$(printf '\t')" '$2 != $3 { print $1 ":" $2 "!=" $3 }' "${_tsv}")"
if [ -z "${_ch_bad}" ]; then
  pass "all 35 plan-time chapters match expected (KA, no-ctrl, to-set, CX) quads"
else
  fail "chapter quad mismatch: ${_ch_bad}"
fi

# Test _make_scratch_root: a plant may change the registries, so they are copies; the suites also read the receipts
_tree="${SCRATCH}/tree"
mkdir "${_tree}"
_make_scratch_root "${_tree}"
_tree_bad=""
for _dir in registries crates/frob-conformance/registry; do
  if [ -L "${_tree}/${_dir}" ]; then _tree_bad="${_tree_bad} link:${_dir}"; fi
done
for _file in registries/gates.toml \
  crates/frob-conformance/registry/known_answers.toml \
  crates/frob-conformance/registry/coverage_plan_time.toml \
  crates/frob-conformance/registry/control_obligations_plan_time.toml; do
  if [ -L "${_tree}/${_file}" ] || ! cmp -s "${REPO_ROOT}/${_file}" "${_tree}/${_file}"; then _tree_bad="${_tree_bad} ${_file}"; fi
done
if [ ! -d "${_tree}/receipts/pilots" ]; then _tree_bad="${_tree_bad} receipts/pilots"; fi
if [ -z "${_tree_bad}" ]; then
  pass "_make_scratch_root copies the registries and shows receipts/pilots"
else
  fail "_make_scratch_root lacks or links:${_tree_bad}"
fi

# Test _plant_undated_change on scratch KA file
cp "${REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml" "${SCRATCH}/ka.toml"
_plant_undated_change "${SCRATCH}/ka.toml"
_ka019_block="$(grep -A 15 'id = "KA-019"' "${SCRATCH}/ka.toml" || true)"
if has_substr "${_ka019_block}" "Planted undated concrete control for KA-019"; then
  pass "_plant_undated_change mutates KA-019 in scratch copy"
else
  fail "_plant_undated_change did not mutate KA-019"
fi

# Test _plant_drop_spark on scratch coverage file
cp "${REPO_ROOT}/crates/frob-conformance/registry/coverage_plan_time.toml" "${SCRATCH}/cov.toml"
_plant_drop_spark "${SCRATCH}/cov.toml"
if grep -Fq 'name = "Spark"' "${SCRATCH}/cov.toml"; then
  fail "_plant_drop_spark left Spark in scratch copy"
else
  pass "_plant_drop_spark removes Spark chapter in scratch copy"
fi

# Test _compare_against_prev_exit monotonicity (310 -> 312 fails with 0 appended, passes with 2)
printf '{"totals":{"tolerance":100,"control":310,"derivation":100,"unreconciled":0},"appended_rows":0}\n' > "${SCRATCH}/prev.json"
printf '{"totals":{"tolerance":100,"control":312,"derivation":100,"unreconciled":0},"appended_rows":0}\n' > "${SCRATCH}/cur_bad.json"
printf '{"totals":{"tolerance":100,"control":312,"derivation":100,"unreconciled":0},"appended_rows":2}\n' > "${SCRATCH}/cur_ok.json"

_mono_bad="$(_compare_against_prev_exit "${SCRATCH}/prev.json" "${SCRATCH}/cur_bad.json")"
case "${_mono_bad}" in
  FAIL:*control*) pass "_compare_against_prev_exit rejects +2 control rise with 0 appended rows" ;;
  *) fail "_compare_against_prev_exit should reject rise (got: ${_mono_bad})" ;;
esac

_mono_ok="$(_compare_against_prev_exit "${SCRATCH}/prev.json" "${SCRATCH}/cur_ok.json")"
if [ "${_mono_ok}" = "OK" ]; then
  pass "_compare_against_prev_exit accepts +2 control rise with 2 appended rows"
else
  fail "_compare_against_prev_exit should accept rise with 2 appended rows (got: ${_mono_ok})"
fi

# 8. M3 zero-obligation vs M4-due control in _dump_obligations_summary_tsv
cat > "${SCRATCH}/oblig_m4_only.json" <<'JSON'
{
  "totals": {"tolerance": 0, "control": 2, "derivation": 0, "unreconciled": 0},
  "due_by_milestone": {"tolerance": 0, "control": 0, "derivation": 0, "unreconciled": 0},
  "due_by_m3": {"tolerance": 0, "control": 0, "derivation": 0, "unreconciled": 0},
  "total_rows": 835,
  "live_rows": 265,
  "appended_rows": 54,
  "entries": [{"row": "KA-900", "due": "M4", "columns": ["control"]}],
  "by_chapter": [
    {
      "chapter": "Spark",
      "rows_total": 28,
      "columns": {"tolerance": 0, "control": 2, "derivation": 0, "unreconciled": 0},
      "due_by_m3": {"tolerance": 0, "control": 0, "derivation": 0, "unreconciled": 0}
    }
  ]
}
JSON

cat > "${SCRATCH}/oblig_m3_open.json" <<'JSON'
{
  "totals": {"tolerance": 0, "control": 1, "derivation": 0, "unreconciled": 0},
  "due_by_milestone": {"tolerance": 0, "control": 1, "derivation": 0, "unreconciled": 0},
  "due_by_m3": {"tolerance": 0, "control": 1, "derivation": 0, "unreconciled": 0},
  "total_rows": 835,
  "live_rows": 265,
  "appended_rows": 54,
  "entries": [{"row": "KA-009", "due": "M2", "columns": ["control"]}],
  "by_chapter": [
    {
      "chapter": "Spark",
      "rows_total": 28,
      "columns": {"tolerance": 0, "control": 1, "derivation": 0, "unreconciled": 0},
      "due_by_m3": {"tolerance": 0, "control": 1, "derivation": 0, "unreconciled": 0}
    }
  ]
}
JSON

_tsv_m4_at_m3="$(_dump_obligations_summary_tsv "${SCRATCH}/oblig_m4_only.json" "M3")"
if has_substr "${_tsv_m4_at_m3}" "$(printf 'CH\tspark\t0\t0\t0\t0\t28')" \
  && has_substr "${_tsv_m4_at_m3}" "$(printf 'TOTALS\t0\t2\t0\t0\t0\t0\t0\t0\t0\t0\t0\t0\t')"; then
  pass "M4-due control: open M4 rows emit due_by_m3=0/0/0/0 and pass M3 chapter == 0 checks"
else
  fail "M4-due control at M3 mismatch (got: ${_tsv_m4_at_m3})"
fi

_tsv_m4_at_m0="$(_dump_obligations_summary_tsv "${SCRATCH}/oblig_m4_only.json" "M0")"
if has_substr "${_tsv_m4_at_m0}" "$(printf 'CH\tspark\t0\t2\t0\t0\t28')"; then
  pass "M0 summary reports full chapter columns (2 open M4 rows visible before M3)"
else
  fail "M0 summary mismatch (got: ${_tsv_m4_at_m0})"
fi

_tsv_m3_open="$(_dump_obligations_summary_tsv "${SCRATCH}/oblig_m3_open.json" "M3")"
if has_substr "${_tsv_m3_open}" "$(printf 'CH\tspark\t0\t1\t0\t0\t28')" \
  && has_substr "${_tsv_m3_open}" "$(printf 'TOTALS\t0\t1\t0\t0\t0\t1\t0\t0\t0\t1\t0\t0\t')"; then
  pass "M3 open <= M3 row emits due_by_m3 control=1 (caught by M3 == 0 threshold)"
else
  fail "M3 open <= M3 row mismatch (got: ${_tsv_m3_open})"
fi

# 9. _plant_output_proves_catch refuses launch/compile/unrelated failures and accepts authentic catches
_f_empty="${SCRATCH}/plant_empty.out"
_f_compile="${SCRATCH}/plant_compile.out"
_f_unrelated="${SCRATCH}/plant_unrelated.out"
_f_wrong="${SCRATCH}/plant_wrong.out"
_f_auth="${SCRATCH}/plant_auth.out"
: > "${_f_empty}"
printf 'error[E0432]: unresolved import\n' > "${_f_compile}"
printf 'test changes_are_dated ... FAILED\nthread panicked at unexpected IO error\n' > "${_f_unrelated}"
printf 'test changes_are_dated ... FAILED\nunrelated row KA-001\n' > "${_f_wrong}"
printf 'test changes_are_dated ... FAILED\nundated control change on KA-009\n' > "${_f_auth}"

_proof_ok=1
if _plant_output_proves_catch 127 "changes_are_dated" "KA-009" "${_f_empty}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "changes_are_dated" "KA-009" "${_f_compile}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "changes_are_dated" "KA-009" "${_f_unrelated}"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "changes_are_dated" "KA-009" "${_f_wrong}"; then _proof_ok=0; fi
if _plant_output_proves_catch 0 "changes_are_dated" "KA-009" "${_f_auth}"; then _proof_ok=0; fi
if ! _plant_output_proves_catch 101 "changes_are_dated" "KA-009" "${_f_auth}"; then _proof_ok=0; fi
if [ "${_proof_ok}" -eq 1 ]; then
  pass "_plant_output_proves_catch refuses exit 127, compile errors, unrelated/wrong panics, and exit 0"
else
  fail "_plant_output_proves_catch accepted a bogus failure or rejected an authentic catch"
fi

printf 'ka_obligations_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
