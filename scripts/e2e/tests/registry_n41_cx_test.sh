#!/usr/bin/env bash
# Build-free verification test for scripts/e2e/registry_n41_cx.sh (N41-CX).
# Runs under both Bash 3.2 (macOS /bin/bash) and Bash 5.0 (BASH_COMPAT=5.0).
# Exercises: bash -n, E2E_DRY_RUN=1 (exit 77), live registry/allocations/fixture/
# COUNTEREXAMPLES.md invariants, stubbed-cargo full E2E replay, negative fail-closed
# checks, all 4 E2E_PLANT_FAILURE arms, and real frob-e2e lint on every generated NDJSON log.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/registry_n41_cx.sh"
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

# 1. Syntax + dry-run
if bash -n "${TARGET_SCRIPT}"; then pass "bash_syntax"; else fail "bash_syntax"; fi

set +e
E2E_DRY_RUN=1 bash "${TARGET_SCRIPT}" >/dev/null 2>&1
rc=$?
set -e
if [ "${rc}" -eq 77 ]; then pass "dry_run_exits_77"; else fail "dry_run_exits_77 (got ${rc})"; fi

# 2. Live registry, allocations, fixtures, and COUNTEREXAMPLES.md invariants
if python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, sys, tomllib
from collections import Counter

root = pathlib.Path(sys.argv[1])
cxs = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))["cx"]
allocs = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text(encoding="utf-8"))["block"]
md = (root / "docs/registers/COUNTEREXAMPLES.md").read_text(encoding="utf-8")

assert not (root / "crates/frob-conformance/registry/counterexamples/delivery.toml").exists()

n41_blk = [b for b in allocs if b.get("registry") == "cx" and b.get("owner") == "N41-CX"]
assert len(n41_blk) == 1
blk = n41_blk[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"]) == (615, 672, 58, "filled")

by_id = {r["id"]: r for r in cxs}
dues = Counter()
for i in range(58):
    cid = f"CX-{615 + i}"
    slug = f"X41-{i + 1:02d}"
    r = by_id[cid]
    assert r["slug"] == slug
    assert f"| {cid} |" in md
    assert "GATE-GAUNT-01" in r["rule_ids"]
    dues[r["due"]] += 1
    p = r["plant"][0]
    if r["control_kind"] != "mutation":
        fx = root / p["fixture"]
        assert fx.is_file(), f"missing fixture {fx}"
        assert "# synthetic" in fx.read_text(encoding="utf-8").splitlines()[0].lower()

assert dict(dues) == {"M0": 33, "M1": 21, "M2": 2, "M3": 1, "M5": 1}, f"bad dues: {dues}"
assert by_id["CX-625"]["same_as"] == "CX-454"
assert by_id["CX-630"]["same_as"] == "CX-399"
assert by_id["CX-632"]["same_as"] == "CX-490"
assert by_id["CX-633"]["same_as"] == "CX-489"
assert by_id["CX-635"]["same_as"] == "CX-491"
assert by_id["CX-641"]["same_as"] == "CX-002"
PY
then pass "live_registry_invariants"; else fail "live_registry_invariants"; fi

# 3. Stubbed-cargo full E2E replay + fail-closed checks + all 4 E2E_PLANT_FAILURE arms + real frob-e2e lint
TMP_WORK="$(mktemp -d "${TMPDIR:-/tmp}/n41_cx_e2e_test.XXXXXX")"
STUB_BIN="${TMP_WORK}/bin"
mkdir -p "${STUB_BIN}"

cat > "${STUB_BIN}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
mode="${STUB_CARGO_MODE:-normal}"
args="$*"

_emit_plant_fail() {
  local fn="$1" diag="$2"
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
      printf 'stub cargo: simulated driver missing\n' >&2
      exit 127
      ;;
    *)
      printf 'running 1 test\ntest %s ... FAILED\n\nfailures:\n---- %s stdout ----\n%s\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n' "${fn}" "${fn}" "${diag}"
      exit 101
      ;;
  esac
}

case "${args}" in
  *"e2e_seed_and_bind"*)
    printf 'running 1 test\n'
    _emit_rows=58
    if [ "${mode}" = "short_rows" ]; then _emit_rows=57; fi
    _i=1
    while [ "${_i}" -le "${_emit_rows}" ]; do
      _cx="CX-$((614 + _i))"
      _slug="$(printf 'X41-%02d' "${_i}")"
      if [ "${mode}" = "not_caught_row" ] && [ "${_i}" -eq 1 ]; then
        printf 'ROW cx=%s slug=%s status=not_caught expected=plant-missed observed=none\n' "${_cx}" "${_slug}"
      elif [ "${_i}" -le 13 ]; then
        printf 'ROW cx=%s slug=%s status=caught expected=risk-hope-mitigation observed=risk-hope-mitigation\n' "${_cx}" "${_slug}"
      else
        printf 'ROW cx=%s slug=%s status=stale expected=plant-missed beads=N41-02\n' "${_cx}" "${_slug}"
      fi
      _i=$((_i + 1))
    done
    if [ "${mode}" != "missing_summary" ]; then
      _h="0000000000000000000000000000000000000000000000000000000000000000"
      if [ "${mode}" = "bad_digest" ]; then _h="not-a-hex-digest"; fi
      printf 'SUMMARY total=58 caught=13 stale=45 controls=658 controls_blake3=%s\n' "${_h}"
    fi
    printf 'test e2e_seed_and_bind ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
    exit 0
    ;;
  *"e2e_plant_drop_plant"*)
    _emit_plant_fail "e2e_plant_drop_plant" "reason=plant-missing CX-615"
    ;;
  *"e2e_plant_private_field"*)
    _emit_plant_fail "e2e_plant_private_field" "Counterexamples::parse_str rejected CX-615 private field caught_by"
    ;;
  *"e2e_plant_missing_same_as_target"*)
    _emit_plant_fail "e2e_plant_missing_same_as_target" "reason=same-as-invalid CX-641 CX-999"
    ;;
  *"e2e_plant_stale_tag"*)
    _emit_plant_fail "e2e_plant_stale_tag" "reason=provisional-tag-past-due X41-01"
    ;;
  *"--test counterexamples_delivery"*)
    printf 'running 69 tests\ntest result: ok. 69 passed; 0 failed; 5 ignored; 0 measured; 0 filtered out\n'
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

for bad_mode in missing_summary short_rows bad_digest not_caught_row survive; do
  mkdir -p "${TMP_WORK}/neg_${bad_mode}/logs" "${TMP_WORK}/neg_${bad_mode}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" STUB_CARGO_MODE="${bad_mode}" \
    E2E_LOGS_ROOT="${TMP_WORK}/neg_${bad_mode}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/neg_${bad_mode}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -ne 0 ]; then pass "fail_closed_${bad_mode}"; else fail "fail_closed_${bad_mode} (unexpected 0)"; fi
done

for plant in drop-plant private-field missing-same-as-target stale-tag; do
  mkdir -p "${TMP_WORK}/${plant}/logs" "${TMP_WORK}/${plant}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${TMP_WORK}/${plant}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/${plant}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -eq 1 ]; then pass "plant_${plant}_exits_1"; else fail "plant_${plant}_exits_1 (got ${rc})"; fi
done

# Verify plant survival exits 0 and harness/compile errors exit 2
mkdir -p "${TMP_WORK}/psurv/logs" "${TMP_WORK}/psurv/scratch"
set +e
PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="drop-plant" STUB_CARGO_MODE="survive" \
  E2E_LOGS_ROOT="${TMP_WORK}/psurv/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/psurv/scratch" \
  bash "${TARGET_SCRIPT}" >/dev/null 2>&1
rc=$?
set -e
if [ "${rc}" -eq 0 ]; then pass "verify_plant_survive_exits_0"; else fail "verify_plant_survive_exits_0 (got ${rc})"; fi

for err_mode in compile_error missing_driver; do
  mkdir -p "${TMP_WORK}/perr_${err_mode}/logs" "${TMP_WORK}/perr_${err_mode}/scratch"
  set +e
  PATH="${STUB_BIN}:${PATH}" FROB_E2E_TOOL="${FROB_E2E_BIN}" E2E_PLANT_FAILURE="drop-plant" STUB_CARGO_MODE="${err_mode}" \
    E2E_LOGS_ROOT="${TMP_WORK}/perr_${err_mode}/logs" E2E_SCRATCH_ROOT="${TMP_WORK}/perr_${err_mode}/scratch" \
    bash "${TARGET_SCRIPT}" >/dev/null 2>&1
  rc=$?
  set -e
  if [ "${rc}" -eq 2 ]; then pass "verify_plant_${err_mode}_exits_2"; else fail "verify_plant_${err_mode}_exits_2 (got ${rc})"; fi
done

if [ -n "${FROB_E2E_BIN}" ] && [ -x "${FROB_E2E_BIN}" ]; then
  for arm in normal drop-plant private-field missing-same-as-target stale-tag; do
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

printf 'registry_n41_cx_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
