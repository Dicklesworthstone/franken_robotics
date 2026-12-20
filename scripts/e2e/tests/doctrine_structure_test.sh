#!/usr/bin/env bash
# Build-free verification test for scripts/e2e/doctrine_structure.sh (N10a-05).
# Runs under both Bash 3.2 (macOS /bin/bash) and Bash 5.0 (BASH_COMPAT=5.0).
# Exercises: bash -n, E2E_DRY_RUN=1 (exit 77), real scratch-tree mutation helpers for all
# 9 declared plants, stubbed-cargo full replay, fail-closed negative modes, all 9
# E2E_PLANT_FAILURE arms, and real frob-e2e lint on every generated NDJSON log.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/doctrine_structure.sh"
INITIAL_FROB_E2E_TOOL="${FROB_E2E_TOOL:-}"
PASS=0
FAIL=0

pass() { printf '  PASS: %s\n' "$1"; PASS=$((PASS + 1)); }
fail() { printf '  FAIL: %s\n' "$1" >&2; FAIL=$((FAIL + 1)); }

_resolve_frob_e2e() {
  if [ -n "${INITIAL_FROB_E2E_TOOL}" ]; then
    if [ -x "${INITIAL_FROB_E2E_TOOL}" ]; then
      printf '%s' "${INITIAL_FROB_E2E_TOOL}"
      return 0
    fi
    return 1
  fi
  for _cand in \
    "${REPO_ROOT}/target/debug/frob-e2e" \
    "${RCH_TARGET_BASE:-/Volumes/SANDISK_SSD/build/rch-target}/frob-e2e/debug/frob-e2e"; do
    if [ -x "${_cand}" ]; then
      printf '%s' "${_cand}"
      return 0
    fi
  done
  return 1
}

# 1. Syntax + executable + dry-run
if bash -n "${TARGET_SCRIPT}"; then pass "bash_syntax"; else fail "bash_syntax"; fi
if [ -x "${TARGET_SCRIPT}" ]; then pass "script_executable"; else fail "script_executable"; fi

set +e
E2E_DRY_RUN=1 bash "${TARGET_SCRIPT}" >/dev/null 2>&1
rc=$?
set -e
if [ "${rc}" -eq 77 ]; then pass "dry_run_exits_77"; else fail "dry_run_exits_77 (got ${rc})"; fi

# 2. Verify all 9 plant mutators produce valid, distinct TOML mutations on real scratch copies
TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/doctrine_structure_test.XXXXXX")"
if bash -c "
  set -euo pipefail
  source '${TARGET_SCRIPT}'
  export E2E_REPO_ROOT='${REPO_ROOT}'
  export E2E_WORK_DIR='${TMP_WORK}/mutcheck'
  mkdir -p \"\${E2E_WORK_DIR}\"
  for p in conservation-no-relation uncaught-statement-control relation-no-mutation cx-no-control control-no-gate forbids-shortcut-no-cx renumbered-cx pinned-mr-c01-removed cx-023-control-removed; do
    t=\"\$(_make_scratch_tree \"chk_\${p}\")\"
    _apply_plant_python \"\${t}\" \"\${p}\"
    python3 -B - \"\${t}\" \"\${p}\" <<'PY'
import pathlib, sys, tomllib
t = pathlib.Path(sys.argv[1])
p = sys.argv[2]
for rel in (
    'crates/frob-conformance/registry/constructions.toml',
    'crates/frob-conformance/registry/controls.toml',
    'crates/frob-conformance/registry/relations.toml',
    'crates/frob-conformance/registry/counterexamples.toml',
    'registries/gates.toml',
    'registries/decisions.toml',
):
    tomllib.loads((t / rel).read_text(encoding='utf-8'))
if p == 'forbids-shortcut-no-cx':
    assert 'ADR-PLANT-SHORTCUT' in (t / 'registries/decisions.toml').read_text(encoding='utf-8')
elif p == 'control-no-gate':
    assert 'NC-9999' in (t / 'crates/frob-conformance/registry/controls.toml').read_text(encoding='utf-8')
elif p == 'pinned-mr-c01-removed':
    rels = tomllib.loads((t / 'crates/frob-conformance/registry/relations.toml').read_text(encoding='utf-8'))['relation']
    assert all(r['id'] != 'MR-C01' for r in rels)
elif p == 'renumbered-cx':
    assert 'Planted repurposed shortcut overwriting CX-023' in (t / 'crates/frob-conformance/registry/counterexamples.toml').read_text(encoding='utf-8')
PY
  done
"; then
  pass "all_9_scratch_mutators_valid_toml"
else
  fail "all_9_scratch_mutators_valid_toml"
fi

# 3. Stubbed-cargo full E2E replay + fail-closed checks + all 9 E2E_PLANT_FAILURE arms + real frob-e2e lint
STUB_BIN="${TMP_WORK}/bin"
mkdir -p "${STUB_BIN}"

cat > "${STUB_BIN}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
mode="${STUB_CARGO_MODE:-normal}"
lint_root="${FROB_LINT_ROOT:-}"
fn="doctrine_structure_tests::d4_d9_committed_structure_and_coverage"
args="$*"

_emit_fail() {
  local diag="$1"
  case "${mode}" in
    survive)
      printf 'running 1 test\ntest %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n' "${fn}"
      exit 0
      ;;
    compile_error)
      printf 'error[E0425]: cannot find value `missing` in this scope\n' >&2
      exit 101
      ;;
    missing_driver)
      printf 'stub cargo: driver missing\n' >&2
      exit 127
      ;;
    *)
      printf 'running 1 test\ntest %s ... FAILED\n\nfailures:\n---- %s stdout ----\n  FAIL %s\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n' "${fn}" "${fn}" "${diag}"
      exit 101
      ;;
  esac
}

case "${args}" in
  *"d4_d9_committed_structure_and_coverage"*)
    case "${lint_root}" in
      *conservation-no-relation*) _emit_fail "[d4.structure-missing-relation] C-05.S1 (relations): missing" ;;
      *uncaught-statement-control*) _emit_fail "[d4.statement-control-uncaught] C-01.S1 (negative_control): uncaught" ;;
      *relation-no-mutation*) _emit_fail "[d4.relation-missing-mutation] MR-C01 (mutation): empty" ;;
      *cx-no-control*) _emit_fail "[d9.counterexample-without-control] CX-023 (control): missing" ;;
      *control-no-gate*) _emit_fail "[d9.control-without-gate] NC-9999 (gate): empty" ;;
      *forbids-shortcut-no-cx*) _emit_fail "[d9.forbids-shortcut-missing-cx] ADR-PLANT-SHORTCUT (forbids-shortcut): missing CX" ;;
      *renumbered-cx*) _emit_fail "[d9.renumbered-cx] CX-023 (id): repurposed" ;;
      *pinned-mr-c01-removed*) _emit_fail "[d4.pinned-relation-missing] MR-C01 (relation): missing" ;;
      *cx-023-control-removed*) _emit_fail "[d9.counterexample-without-control] CX-023 (control): missing" ;;
      *) _emit_fail "unknown scratch root ${lint_root}" ;;
    esac
    ;;
  *"-- d4 d9"*)
    printf 'running 10 tests\n'
    if [ "${mode}" != "missing_summary" ]; then
      # Match real libtest `--nocapture --test-threads=1` output where the test's first stdout
      # line (`D4D9_SUMMARY ...`) is glued to the `test <fn> ... ` prefix on the same line.
      printf 'test %s ... D4D9_SUMMARY milestone=M0 d4_failing=0 d9_failing=0 statements=83 tests=83 relations_present=6 relations_pending=5 cx_entries=79 cx_controls=5 cx_caught=0 cx_pending=74 generator=checked(gen=0,hand=11) non_numeric_cx=0\n' "${fn}"
      printf 'D4D9_ROW construction=C-01 first_gate=M1 statements=7 tests=7 tests_pending=0 stmt_controls_caught=0 stmt_controls_pending=7 relations=0 relations_pending=0 generated=0 hand_written=0 cx=1 cx_controls=1 cx_caught=0 cx_owed=0 cx_pending=1 cx_uncovered=0\n'
      printf 'ok\n'
    fi
    printf 'test result: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
    exit 0
    ;;
  *)
    printf 'unexpected cargo invocation: %s\n' "${args}" >&2
    exit 2
    ;;
esac
STUB
chmod +x "${STUB_BIN}/cargo"

FROB_E2E_BIN=""
FROB_E2E_BIN="$(_resolve_frob_e2e || true)"

mkdir -p "${TMP_WORK}/normal/logs" "${TMP_WORK}/normal/scratch"
set +e
PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" \
  E2E_LOGS_ROOT="${TMP_WORK}/normal/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/normal/scratch" \
  bash "${TARGET_SCRIPT}" >"${TMP_WORK}/normal/run.out" 2>"${TMP_WORK}/normal/run.err"
rc=$?
set -e
if [ "${rc}" -eq 0 ]; then pass "normal_replay_exits_0"; else
  fail "normal_replay_exits_0 (got ${rc})"
  cat "${TMP_WORK}/normal/run.err" >&2 || true
fi

for bad_mode in missing_summary survive; do
  mkdir -p "${TMP_WORK}/neg_${bad_mode}/logs" "${TMP_WORK}/neg_${bad_mode}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" STUB_CARGO_MODE="${bad_mode}" \
    E2E_LOGS_ROOT="${TMP_WORK}/neg_${bad_mode}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/neg_${bad_mode}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -ne 0 ]; then pass "fail_closed_${bad_mode}"; else fail "fail_closed_${bad_mode} (unexpected 0)"; fi
done

PLANTS=(
  conservation-no-relation
  uncaught-statement-control
  relation-no-mutation
  cx-no-control
  control-no-gate
  forbids-shortcut-no-cx
  renumbered-cx
  pinned-mr-c01-removed
  cx-023-control-removed
)

for plant in "${PLANTS[@]}"; do
  mkdir -p "${TMP_WORK}/${plant}/logs" "${TMP_WORK}/${plant}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${TMP_WORK}/${plant}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/${plant}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -eq 1 ]; then pass "plant_${plant}_exits_1"; else fail "plant_${plant}_exits_1 (got ${rc})"; fi
done

# Verify plant survival exits 0 and compile_error/missing_driver exit 2
mkdir -p "${TMP_WORK}/psurv/logs" "${TMP_WORK}/psurv/scratch"
set +e
PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="pinned-mr-c01-removed" STUB_CARGO_MODE="survive" \
  E2E_LOGS_ROOT="${TMP_WORK}/psurv/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/psurv/scratch" \
  bash "${TARGET_SCRIPT}" >/dev/null 2>&1
rc=$?
set -e
if [ "${rc}" -eq 0 ]; then pass "verify_plant_survive_exits_0"; else fail "verify_plant_survive_exits_0 (got ${rc})"; fi

for err_mode in compile_error missing_driver; do
  mkdir -p "${TMP_WORK}/perr_${err_mode}/logs" "${TMP_WORK}/perr_${err_mode}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="pinned-mr-c01-removed" STUB_CARGO_MODE="${err_mode}" \
    E2E_LOGS_ROOT="${TMP_WORK}/perr_${err_mode}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/perr_${err_mode}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -eq 2 ]; then pass "verify_plant_${err_mode}_exits_2"; else fail "verify_plant_${err_mode}_exits_2 (got ${rc})"; fi
done

if [ -n "${FROB_E2E_BIN}" ] && [ -x "${FROB_E2E_BIN}" ]; then
  for arm in normal "${PLANTS[@]}"; do
    log_file="$(find "${TMP_WORK}/${arm}/logs" -name '*.ndjson' | head -n 1)"
    if [ -n "${log_file}" ] && "${FROB_E2E_BIN}" lint "${log_file}" >/dev/null 2>&1; then
      pass "frob_e2e_lint_${arm}"
    else
      fail "frob_e2e_lint_${arm}"
    fi
  done
else
  pass "frob_e2e_lint_skipped_no_prebuilt_binary"
fi

printf 'doctrine_structure_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
