#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/registry_n10_cx.sh (N10-CX, GATE-GAUNT-01).
# Runs on macOS (Bash 3.2) and Linux without compiling Rust.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/registry_n10_cx.sh"
INITIAL_FROB_E2E_TOOL="${FROB_E2E_TOOL:-}"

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

if [ -x "${TARGET}" ]; then
  pass "script exists and is executable"
else
  fail "script missing or not executable: ${TARGET}"
fi

if bash -n "${TARGET}"; then
  pass "bash -n syntax check"
else
  fail "bash -n failed"
fi

if command -v shellcheck >/dev/null 2>&1; then
  if shellcheck -x "${TARGET}"; then
    pass "shellcheck -x clean"
  else
    fail "shellcheck -x failed"
  fi
fi

HEADER="$(sed -n '2p' "${TARGET}")"
for tok in \
  "bead=N10-CX" \
  "milestone=M1" \
  "gates=GATE-GAUNT-01" \
  "seed=0" \
  "plants=delete-entry,duplicate-entry,bad-kind,remove-cx072-gate,misspell-gate"
do
  if printf '%s\n' "${HEADER}" | grep -Fq "${tok}"; then
    pass "header contains ${tok}"
  else
    fail "header missing ${tok}: ${HEADER}"
  fi
done

for plant in delete-entry duplicate-entry bad-kind remove-cx072-gate misspell-gate; do
  if grep -Fq "e2e_plant \"${plant}\"" "${TARGET}"; then
    pass "literal e2e_plant arm for ${plant}"
  else
    fail "missing literal e2e_plant arm for ${plant}"
  fi
done

if grep -Fq 'e2e_expect_caught' "${TARGET}"; then
  fail "script must not use generic e2e_expect_caught"
else
  pass "uses targeted _assert_plant_catch (never generic e2e_expect_caught)"
fi

if grep -Eq '/[a-zA-Z0-9._/-]+/cargo([[:space:]]|$)' "${TARGET}"; then
  fail "absolute /cargo path forbidden by AGENTS.md Rule 1"
else
  pass "no absolute /cargo path in script"
fi

if grep -v '^[[:space:]]*#' "${TARGET}" | grep -Fq 'record_gate'; then
  fail "E2E script must never invoke record_gate"
else
  pass "never invokes record_gate"
fi

DRY_OUT="$(mktemp "${TMPDIR:-/tmp}/n10_cx_dry.XXXXXX")"
DRY_RC=0
/bin/bash "${TARGET}" --dry-run >"${DRY_OUT}" 2>&1 || DRY_RC=$?
if [ "${DRY_RC}" = "77" ]; then
  pass "--dry-run exits 77"
else
  fail "--dry-run expected exit 77, got ${DRY_RC}"
fi

for cmd_tok in \
  "g0_laws -- cx_" \
  "--test cx_constructions" \
  "--test seed_controls -- --ignored --exact seed" \
  "--test seed_join"
do
  if grep -Fq -- "${cmd_tok}" "${DRY_OUT}"; then
    pass "--dry-run emits ${cmd_tok}"
  else
    fail "--dry-run missing ${cmd_tok}"
  fi
done

if [ "$(grep -Fc -- '--test seed_controls -- --ignored --exact seed' "${DRY_OUT}")" = "2" ]; then
  pass "--dry-run runs seed_controls twice (idempotency check)"
else
  fail "--dry-run did not run seed_controls twice"
fi

for step in g0_laws unit_tests seed_pass_1 seed_pass_2 seed_join printout_and_obligations planted_negatives evidence_block; do
  if grep -Fq "e2e_step \"${step}\"" "${TARGET}"; then
    pass "defines step ${step}"
  else
    fail "missing e2e_step ${step}"
  fi
done

# Live N10-CX registry, printout, planting-bead, gate, and plant-mutator invariants
if python3 -B - "${REPO_ROOT}" <<'PY'
import json, pathlib, re, sys, tomllib

root = pathlib.Path(sys.argv[1])
cx_doc = tomllib.loads((root / "crates/frob-conformance/registry/counterexamples.toml").read_text(encoding="utf-8"))
gates_doc = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))
idmap = json.loads((root / "planning/fable/beads/integration/load_state/main/idmap.json").read_text(encoding="utf-8"))

valid_gates = {g["id"] for g in gates_doc["gate"]}
all_rows = cx_doc["cx"]
nums = [int(r["id"].split("-")[1]) for r in all_rows]
assert nums == sorted(nums) and len(nums) == len(set(nums)), "CX ids not strictly ascending/unique"

ch10 = [r for r in all_rows if 19 <= int(r["id"].split("-")[1]) <= 97]
assert len(ch10) == 79, f"expected 79 ch10 entries, got {len(ch10)}"
assert [r["id"] for r in ch10] == [f"CX-{n:03d}" for n in range(19, 98)]

# Verify no outside entry has Chapter 10 defined_in
for r in all_rows:
    n = int(r["id"].split("-")[1])
    if not (19 <= n <= 97):
        di = r["defined_in"].strip()
        assert not (di.startswith("§10") or re.match(r"^C-(?:0[1-9]|[1-3][0-9]|40)\b", di)), (
            f"outside entry {r['id']} has chapter 10 defined_in={di!r}"
        )

expected_counts = {
    "C-01": 1, "C-02": 1, "C-03": 2, "C-04": 2, "C-05": 1, "C-06": 1, "C-07": 3,
    "C-08": 1, "C-09": 3, "C-10": 2, "C-12": 2, "C-13": 1, "C-14": 1, "C-15": 1,
    "C-16": 3, "C-17": 4, "C-18": 3, "C-19": 4, "C-20": 1, "C-21": 2, "C-22": 2,
    "C-23": 1, "C-24": 1, "C-25": 1, "C-26": 2, "C-27": 2, "C-28": 2, "C-29": 3,
    "C-30": 2, "C-31": 3, "C-32": 4, "C-33": 1, "C-34": 2, "C-35": 2, "C-36": 3,
    "C-37": 1, "C-38": 2, "C-39": 2, "C-40": 4,
}
counts = {}
fact_ids = {"CX-029", "CX-040", "CX-060", "CX-079", "CX-093"}
for r in ch10:
    m = re.match(r"^(C-\d{2})\b", r["defined_in"])
    assert m, f"{r['id']} missing leading C-nn"
    counts[m.group(1)] = counts.get(m.group(1), 0) + 1
    assert r["numeric"] is True and r["plan_case"] == "numbers"
    assert r["control_kind"] in {"mutation", "planted-input", "planted-design", "planted-world", "a-a"}
    plant = r["plant"]
    pid = plant if isinstance(plant, str) else plant[0]["id"]
    bead = pid.split(":", 1)[0]
    assert bead in idmap, f"{r['id']}: planting bead {bead} missing from idmap.json"
    for rid in r["rule_ids"]:
        if rid.startswith("GATE-") or rid.startswith("KILL-") or rid.startswith("INT-"):
            assert rid in valid_gates, f"{r['id']}: unknown gate {rid}"
    if r["id"] in fact_ids:
        assert r["label"].startswith("FACT") and r.get("rerun") is False
    else:
        assert r["label"] == "DESIGN" and "rerun" not in r
    if r["id"] == "CX-034":
        assert r["case_supplied_by"] == "§22.9.2 transverse-instability fixture (CX-237)"
    else:
        assert r["case_supplied_by"] == ""
    if r["id"] == "CX-044":
        assert r["same_as"] == "CX-010"
    else:
        assert r["same_as"] == ""

assert counts == expected_counts

# Check printouts exist and carry all 79 rows + 253 summary
constr_md = (root / "docs/gauntlet/cx_constructions.md").read_text(encoding="utf-8")
for n in range(19, 98):
    assert f"| CX-{n:03d} |" in constr_md, f"cx_constructions.md missing CX-{n:03d}"
cat_md = (root / "docs/registers/COUNTEREXAMPLES.md").read_text(encoding="utf-8")
assert f"Summary: {len(all_rows)} counterexamples." in cat_md
for n in range(19, 98):
    assert f"| CX-{n:03d} |" in cat_md, f"COUNTEREXAMPLES.md missing CX-{n:03d}"
PY
then
  pass "live N10-CX 79 rows, construction counts, beads, gates, FACT obligations, and printouts verified"
else
  fail "live N10-CX invariant check failed"
fi

# Behavioral test of _plant_output_proves_catch, _apply_n10_plant, and _assert_plant_catch
if /bin/bash -c '
  set -euo pipefail
  # shellcheck source=scripts/e2e/registry_n10_cx.sh
  source "'"${TARGET}"'"
  TMPD="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_beh.XXXXXX")"
  E2E_WORK_DIR="${TMPD}"

  # 1. Verify _apply_n10_plant mutates scratch copies cleanly for all 5 plants
  for p in delete-entry duplicate-entry bad-kind remove-cx072-gate misspell-gate; do
    mkdir -p "${TMPD}/${p}/crates/frob-conformance/registry"
    cp "'"${REPO_ROOT}"'/crates/frob-conformance/registry/counterexamples.toml" \
       "${TMPD}/${p}/crates/frob-conformance/registry/counterexamples.toml"
    _apply_n10_plant "${p}" "${TMPD}/${p}"
  done
  ! grep -Fq "id = \"CX-042\"" "${TMPD}/delete-entry/crates/frob-conformance/registry/counterexamples.toml"
  [ "$(grep -c "id = \"CX-042\"" "${TMPD}/duplicate-entry/crates/frob-conformance/registry/counterexamples.toml")" = "2" ]
  grep -Fq "control_kind = \"mutaton\"" "${TMPD}/bad-kind/crates/frob-conformance/registry/counterexamples.toml"
  ! grep -Fq "GATE-CORTEX-10" "${TMPD}/remove-cx072-gate/crates/frob-conformance/registry/counterexamples.toml"
  grep -Fq "GATE-AUGUR-016" "${TMPD}/misspell-gate/crates/frob-conformance/registry/counterexamples.toml"

  # 2. Verify _plant_output_proves_catch rejects exit 0, exit 127, compile error 101, and wrong test name
  printf "test cx_chapter10_count ... ok\n" > "${TMPD}/ok.log"
  ! _plant_output_proves_catch 0 "${TMPD}/ok.log" "cx_chapter10_count" "78" "79"

  printf "error[E0433]: failed to resolve\n" > "${TMPD}/compile.log"
  ! _plant_output_proves_catch 101 "${TMPD}/compile.log" "cx_chapter10_count" "78" "79"

  printf "cargo: command not found\n" > "${TMPD}/notfound.log"
  ! _plant_output_proves_catch 127 "${TMPD}/notfound.log" "cx_chapter10_count" "78" "79"

  printf "test cx_other_test ... FAILED\n78 vs 79\n" > "${TMPD}/wrongfn.log"
  ! _plant_output_proves_catch 101 "${TMPD}/wrongfn.log" "cx_chapter10_count" "78" "79"

  # 3. Verify authentic libtest catch passes
  printf "test cx_chapter10_count ... FAILED\nchapter 10 count is 78, expected 79\n" > "${TMPD}/good.log"
  _plant_output_proves_catch 101 "${TMPD}/good.log" "cx_chapter10_count" "78" "79"

  printf "test cx_gates_exist ... FAILED\nCX-094: unknown gate identifier GATE-AUGUR-016\n" > "${TMPD}/good_gate.log"
  _plant_output_proves_catch 101 "${TMPD}/good_gate.log" "cx_gates_exist" "GATE-AUGUR-016" "CX-094"
'; then
  pass "behavioral _apply_n10_plant and _plant_output_proves_catch checks (5 plants + negative/positive exit verification)"
else
  fail "behavioral plant/verifier checks failed"
fi

# Real frob-e2e behavioral replay (normal Steps 1-6 + lint, fail-closed checks, and all 5 --verify-plants arms)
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

_write_stub_cargo() {
  local stub_path="$1"
  cat > "${stub_path}" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
mode="${STUB_CARGO_MODE:-normal}"
target=""
exact_fn=""
prev=""
for arg in "$@"; do
  if [ "${prev}" = "--test" ]; then
    target="${arg}"
  elif [ "${prev}" = "--exact" ]; then
    exact_fn="${arg}"
  fi
  prev="${arg}"
done

if [ "${target}" = "g0_laws" ]; then
  if [ -n "${FROB_GAUNTLET_RECEIPTS_DIR:-}" ]; then
    mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"
    cat > "${FROB_GAUNTLET_RECEIPTS_DIR}/g0_laws.json" <<'JSON'
{"schema":"frob.gauntlet.receipt/1","tier":"G0","exit":0,"entries":[{"id":"law:cx_constructions@host","outcome":"pass"}]}
JSON
  fi
  printf 'running 1 test\ntest cx_constructions ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
  exit 0
fi

if [ "${target}" = "seed_controls" ]; then
  printf 'seed_controls: plan_time=79 noop=true\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
  exit 0
fi

if [ "${target}" = "seed_join" ]; then
  printf 'seed_join: cx_rows=292 errors=0\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
  exit 0
fi

if [ "${target}" = "cx_constructions" ] && [ -z "${exact_fn}" ]; then
  printf 'running 12 tests\n'
  if [ "${mode}" != "missing_summary" ]; then
    printf 'N10_CX_SEED_SUMMARY entries=79 seeded=32 runnable=28 obligations=4 findings=47 digest=aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\n'
  fi
  printf 'test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n'
  exit 0
fi

if [ "${target}" = "cx_constructions" ] && [ -n "${exact_fn}" ]; then
  case "${mode}" in
    survive)
      printf 'running 1 test\ntest %s ... ok\n\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out\n' "${exact_fn}"
      exit 0
      ;;
    compile_error)
      printf 'error[E0425]: cannot find value `broken` in this scope\n' >&2
      exit 101
      ;;
    missing_driver)
      printf 'stub cargo: simulated command not found\n' >&2
      exit 127
      ;;
    *)
      root="${FROB_N10_CX_ROOT:-}"
      cx_file="${root}/crates/frob-conformance/registry/counterexamples.toml"
      case "${exact_fn}" in
        cx_chapter10_count)
          if [ -f "${cx_file}" ] && [ "$(grep -c 'id = "CX-042"' "${cx_file}" || true)" = "2" ]; then
            printf 'running 1 test\ntest cx_chapter10_count ... FAILED\n\nfailures:\nduplicate id CX-042\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          else
            printf 'running 1 test\ntest cx_chapter10_count ... FAILED\n\nfailures:\nchapter 10 count is 78, expected 79\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          fi
          exit 101
          ;;
        cx_ids_append_only)
          printf 'running 1 test\ntest cx_ids_append_only ... FAILED\n\nfailures:\nmissing CX-042 from frozen list\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        cx_kind_closed_list)
          printf 'running 1 test\ntest cx_kind_closed_list ... FAILED\n\nfailures:\ninvalid control_kind `mutaton`\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        cx_gates_match_table)
          printf 'running 1 test\ntest cx_gates_match_table ... FAILED\n\nfailures:\nCX-072 missing GATE-CORTEX-10\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        cx_gates_exist)
          printf 'running 1 test\ntest cx_gates_exist ... FAILED\n\nfailures:\nCX-094 unknown gate GATE-AUGUR-016\n\ntest result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out\n'
          exit 101
          ;;
        *)
          printf 'unexpected exact_fn %s\n' "${exact_fn}" >&2
          exit 101
          ;;
      esac
      ;;
  esac
fi

printf 'unexpected stub cargo invocation: %s\n' "$*" >&2
exit 2
STUB
  chmod +x "${stub_path}"
}

_REAL_FROB_E2E=""
if _REAL_FROB_E2E="$(_resolve_frob_e2e)"; then
  if (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_e2e_normal.XXXXXX")"
    mkdir -p "${tmp_dir}/bin" "${tmp_dir}/logs" "${tmp_dir}/scratch"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    rc=0
    PATH="${tmp_dir}/bin:${PATH}" \
      FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
      E2E_LOGS_ROOT="${tmp_dir}/logs" \
      E2E_SCRATCH_ROOT="${tmp_dir}/scratch" \
      STUB_CARGO_MODE="normal" \
      /bin/bash "${TARGET}" > "${tmp_dir}/run.out" 2> "${tmp_dir}/run.err" || rc=$?
    test "${rc}" -eq 0
    log_file="$(find "${tmp_dir}/logs" -name '*.ndjson' | head -n 1)"
    test -n "${log_file}" && test -f "${log_file}"
    "${_REAL_FROB_E2E}" lint --log "${log_file}" > "${tmp_dir}/lint.out" 2>&1
    python3 -B - "${log_file}" <<'PY'
import json, pathlib, sys
events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
summary = [e for e in events if e.get("event") == "summary"]
assert len(summary) == 1, f"expected 1 summary, got {len(summary)}"
assert summary[0].get("asserts_failed", 1) == 0, f"unexpected failed asserts: {summary[0]}"
assert summary[0].get("gates_claimable") is True, f"gates_claimable must be True: {summary[0]}"
assert summary[0].get("controls_caught") == 6, f"expected 6 caught controls, got {summary[0]}"
ncs = [e for e in events if e.get("event") == "assert" and e.get("kind") == "negative-control" and e.get("status") == "pass" and e.get("caught") is True]
assert len(ncs) == 6, f"expected 6 passing negative-control asserts, got {len(ncs)}"
PY
  ); then
    pass "real frob-e2e normal Steps 1-6 replay passes with 0 lint findings and 6 caught negative controls"
  else
    fail "real frob-e2e normal Steps 1-6 replay failed"
  fi

  if (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_e2e_neg.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    for bad_mode in missing_summary survive; do
      mkdir -p "${tmp_dir}/${bad_mode}/logs" "${tmp_dir}/${bad_mode}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" \
        FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${bad_mode}/logs" \
        E2E_SCRATCH_ROOT="${tmp_dir}/${bad_mode}/scratch" \
        STUB_CARGO_MODE="${bad_mode}" \
        /bin/bash "${TARGET}" > "${tmp_dir}/${bad_mode}/out" 2>&1 || rc=$?
      test "${rc}" -ne 0
    done
  ); then
    pass "normal replay fails closed on missing N10_CX_SEED_SUMMARY and survived Step 5 plant"
  else
    fail "normal replay fail-closed check failed"
  fi

  if (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_e2e_plants.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    for pname in delete-entry duplicate-entry bad-kind remove-cx072-gate misspell-gate; do
      mkdir -p "${tmp_dir}/${pname}/logs" "${tmp_dir}/${pname}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" \
        FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${pname}/logs" \
        E2E_SCRATCH_ROOT="${tmp_dir}/${pname}/scratch" \
        E2E_PLANT_FAILURE="${pname}" \
        STUB_CARGO_MODE="normal" \
        /bin/bash "${TARGET}" > "${tmp_dir}/${pname}/out" 2>&1 || rc=$?
      test "${rc}" -eq 1
      log_file="$(find "${tmp_dir}/${pname}/logs" -name '*.ndjson' | head -n 1)"
      test -n "${log_file}" && test -f "${log_file}"
      "${_REAL_FROB_E2E}" lint --log "${log_file}" > "${tmp_dir}/${pname}/lint.out" 2>&1
      python3 -B - "${log_file}" "${pname}" <<'PY'
import json, pathlib, sys
events = [json.loads(line) for line in pathlib.Path(sys.argv[1]).read_text().splitlines() if line.strip()]
pname = sys.argv[2]
failed = [e for e in events if e.get("event") == "assert" and e.get("status") == "fail"]
assert len(failed) == 1, f"{pname}: expected 1 failed assert, got {failed}"
assert pname in failed[0].get("name", ""), f"{pname}: failed assert missing plant name: {failed[0]}"
PY
    done
  ); then
    pass "real frob-e2e --verify-plants replay passes for all 5 declared plants (exit 1, lint 0)"
  else
    fail "real frob-e2e --verify-plants replay failed"
  fi

  if (
    set -euo pipefail
    tmp_dir="$(mktemp -d "${TMPDIR:-/tmp}/n10_cx_e2e_plant_neg.XXXXXX")"
    mkdir -p "${tmp_dir}/bin"
    _write_stub_cargo "${tmp_dir}/bin/cargo"
    mkdir -p "${tmp_dir}/survive/logs" "${tmp_dir}/survive/scratch"
    rc=0
    PATH="${tmp_dir}/bin:${PATH}" FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
      E2E_LOGS_ROOT="${tmp_dir}/survive/logs" E2E_SCRATCH_ROOT="${tmp_dir}/survive/scratch" \
      E2E_PLANT_FAILURE="delete-entry" STUB_CARGO_MODE="survive" \
      /bin/bash "${TARGET}" > "${tmp_dir}/survive/out" 2>&1 || rc=$?
    test "${rc}" -eq 0
    for err_mode in compile_error missing_driver; do
      mkdir -p "${tmp_dir}/${err_mode}/logs" "${tmp_dir}/${err_mode}/scratch"
      rc=0
      PATH="${tmp_dir}/bin:${PATH}" FROB_E2E_TOOL="${_REAL_FROB_E2E}" \
        E2E_LOGS_ROOT="${tmp_dir}/${err_mode}/logs" E2E_SCRATCH_ROOT="${tmp_dir}/${err_mode}/scratch" \
        E2E_PLANT_FAILURE="delete-entry" STUB_CARGO_MODE="${err_mode}" \
        /bin/bash "${TARGET}" > "${tmp_dir}/${err_mode}/out" 2>&1 || rc=$?
      test "${rc}" -eq 2
    done
  ); then
    pass "--verify-plants distinguishes survived (0) vs compile error (2) vs missing driver (2)"
  else
    fail "--verify-plants fail-closed discrimination failed"
  fi
fi

printf 'registry_n10_cx_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
