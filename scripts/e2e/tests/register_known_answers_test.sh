#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/register_known_answers.sh and the N40-KA registry rows
# (KA-850..KA-881, allocations.toml, known_answers.toml, coverage_plan_time.toml,
# docs/derivations/gate-register.md).
#
# Runs locally without invoking cargo. Bash 3.2 compatible; never deletes files.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/register_known_answers.sh"
E2E_SCRIPT="${TARGET_SCRIPT}"

PASS=0
FAIL=0

ok() {
  PASS=$((PASS + 1))
  printf '  PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf '  FAIL: %s\n' "$1" >&2
}

check() {
  local label="$1"
  shift
  if "$@"; then
    ok "${label}"
  else
    fail "${label}"
  fi
}

check "script exists and is executable" test -x "${E2E_SCRIPT}"
check "bash -n syntax check" bash -n "${E2E_SCRIPT}"
if command -v shellcheck >/dev/null 2>&1; then
  check "shellcheck -x clean" shellcheck -x "${E2E_SCRIPT}"
else
  ok "shellcheck not installed (skipped)"
fi

_hdr="$(sed -n '2p' "${E2E_SCRIPT}")"
check "header names bead=N40-KA" grep -Fq "bead=N40-KA" <<< "${_hdr}"
check "header names GATE-GAUNT-02 and GATE-GAUNT-10" grep -Fq "gates=GATE-GAUNT-02,GATE-GAUNT-10" <<< "${_hdr}"
check "header declares three plants" grep -Fq "plants=off-by-one-278,unbound-m0-row,provisional-tag-leak" <<< "${_hdr}"

for _p in off-by-one-278 unbound-m0-row provisional-tag-leak; do
  check "literal e2e_plant arm for ${_p}" grep -Fq "if e2e_plant \"${_p}\"; then" "${E2E_SCRIPT}"
  check "targeted --name plant_${_p} in script" grep -Fq -- "--name \"plant_${_p}\"" "${E2E_SCRIPT}"
done

check "Step 3 uses e2e_cmd --expect-exit 0,101 (never generic e2e_expect_caught)" bash -c "
  grep -Fq -- '--name \"step3_off-by-one-278\" --expect-exit \"0,101\"' '${E2E_SCRIPT}' &&
  grep -Fq '_assert_step_plant_catch \"off-by-one-278\" \"sum_279\"' '${E2E_SCRIPT}' &&
  ! grep -Fq 'e2e_expect_caught' '${E2E_SCRIPT}'
"
check "no absolute /cargo path in script" bash -c "! grep -Eq '/cargo([[:space:]]|$)' '${E2E_SCRIPT}'"

# Verify --dry-run exits 77 and prints all 4 steps
_dry_rc=0
_dry_out="$(bash "${E2E_SCRIPT}" --milestone M1 --dry-run 2>&1)" || _dry_rc=$?
check "--dry-run exits 77" test "${_dry_rc}" -eq 77
case "${_dry_out}" in
  *"milestone=M1"*) ok "--dry-run honors --milestone M1" ;;
  *) fail "--dry-run missing milestone=M1" ;;
esac
for _tok in "step 1: unit_tests" "step 2: g0_binding_check" "step 3: off_by_one_plant" "step 4: evidence_block"; do
  case "${_dry_out}" in
    *"${_tok}"*) ok "--dry-run lists ${_tok}" ;;
    *) fail "--dry-run missing ${_tok}" ;;
  esac
done

# Verify live N40-KA registry files (allocations, known_answers, coverage_plan_time, derivation)
if python3 -B - "${REPO_ROOT}" <<'PY'
import pathlib, re, sys, tomllib
from collections import Counter

root = pathlib.Path(sys.argv[1])
alloc = tomllib.loads((root / "crates/frob-conformance/registry/allocations.toml").read_text())
ka = tomllib.loads((root / "crates/frob-conformance/registry/known_answers.toml").read_text())["ka"]
cov = tomllib.loads((root / "crates/frob-conformance/registry/coverage_plan_time.toml").read_text())
ctrls = {c["id"] for c in tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text())["control"]}
deriv = (root / "docs/derivations/gate-register.md").read_text()

n40_blks = [b for b in alloc["block"] if b["registry"] == "ka" and b["owner"] == "N40-KA"]
assert len(n40_blks) == 1
blk = n40_blks[0]
assert (blk["first"], blk["last"], blk["count"], blk["status"]) == (850, 881, 32, "filled")
exp_tags = [f"R-{i:02d}" for i in range(1, 33)]
assert blk["tags"] == exp_tags

rows = [r for r in ka if r["id"] in {f"KA-{n}" for n in range(850, 882)}]
assert len(rows) == 32
assert [r["id"] for r in rows] == [f"KA-{n}" for n in range(850, 882)]
assert [r["slug"] for r in rows] == exp_tags
assert Counter(r["due"] for r in rows) == {"M0": 23, "M1": 6, "M2": 2, "M4": 1}
assert Counter("DESIGN" if r["label"] == "DESIGN" else "FACT" for r in rows) == {"DESIGN": 9, "FACT": 23}
for r in rows:
    assert r["owner"] == "GATE-GAUNT-10"
    assert r["fixture"] == "gate-register"
    assert r["tier"] == "G0"
    assert r["sites"] == ["host"]
    assert r["tolerance"] == {"kind": "exact"}
    assert r["derivation"] == "docs/derivations/gate-register.md"
    assert r["control"]["nc"] and all(nc in ctrls for nc in r["control"]["nc"])

# All 32 N40-KA rows must bind to their own dedicated controls (NC-0622 + NC-0623..NC-0653),
# with zero unrelated NC-0561/NC-0562 reuse (only KA-853 cites NC-0561/NC-0562 alongside NC-0626).
ctrl_map = {c["id"]: c for c in tomllib.loads((root / "crates/frob-conformance/registry/controls.toml").read_text())["control"]}
gates_doc = tomllib.loads((root / "registries/gates.toml").read_text())
gaunt10 = next(g for g in gates_doc["gate"] if g["id"] == "GATE-GAUNT-10")
controls_md = (root / "docs/registers/CONTROLS.md").read_text()
ka_md = (root / "docs/gauntlet/known_answers.md").read_text()
for r in rows:
    kid = r["id"]
    ncs = r["control"]["nc"]
    if kid != "KA-853":
        assert "NC-0561" not in ncs and "NC-0562" not in ncs, f"{kid} must not reuse NC-0561/NC-0562: {ncs}"
    own = [nc for nc in ncs if ctrl_map[nc]["seed"] == kid]
    assert len(own) == 1, f"{kid} expected exactly 1 dedicated control seeded by {kid}, got {own} (all={ncs})"
    for nc in ncs:
        assert nc in gaunt10["controls"], f"GATE-GAUNT-10 controls missing {nc}"
    # A control may serve further gates too, as NC-0645 does for GATE-PROG-SCHEDULE.
    listed = [ln.split("|")[3].split(",") for ln in controls_md.splitlines() if ln.startswith(f"| {own[0]} | {kid} |")]
    assert [[g.strip() for g in gates].count("GATE-GAUNT-10") for gates in listed] == [1], f"CONTROLS.md missing {own[0]} for {kid}"
    ncs_bracket = "[" + ", ".join(ncs) + "]"
    ka_line = next(ln for ln in ka_md.splitlines() if ln.startswith(f"| {kid} |"))
    assert ncs_bracket in ka_line, f"known_answers.md row {kid} missing {ncs_bracket}: {ka_line}"

assert len(gaunt10["controls"]) == 35, f"expected 35 GATE-GAUNT-10 controls, got {len(gaunt10['controls'])}"
readme_md = (root / "README.md").read_text()
assert "| GATE-GAUNT-10" in readme_md and "0 of 35 caught" in next(
    ln for ln in readme_md.splitlines() if ln.startswith("| GATE-GAUNT-10 ")
), "README.md GATE-GAUNT-10 row out of sync with 35 controls"
status_md = (root / "docs/release/STATUS.md").read_text()
assert "| GATE-GAUNT-10 | known-answer | open |  | 0 of 35 caught | — |" in status_md, (
    "docs/release/STATUS.md GATE-GAUNT-10 row out of sync with 35 controls"
)

# Dated [[change]] in coverage_plan_time.toml covers KA-850..KA-881
added = set()
for ch in cov.get("change", []):
    if ch["bead"] == "N40-KA" and ch["kind"] == "row-appended" and ch["column"] == "ka_rows":
        added.update(ch["rows"])
assert added == {f"KA-{n}" for n in range(850, 882)}

# Rule 5: zero provisional tags outside slug/allocations.toml
tag_re = re.compile(r"(?<![A-Za-z0-9_-])R-(?:0[1-9]|[12][0-9]|3[0-2])(?![A-Za-z0-9_-])")
assert not tag_re.search(deriv), "provisional tag leak in docs/derivations/gate-register.md"
for r in rows:
    for k in ("id", "section", "owner", "fixture", "case", "derivation", "label", "due"):
        assert not tag_re.search(str(r[k])), f"leak in {r['id']}.{k}"
    assert not tag_re.search(str(r["truth"]["value"])), f"leak in {r['id']}.truth"
    assert not tag_re.search(str(r["control"]["text"])), f"leak in {r['id']}.control.text"
PY
then
  ok "live N40-KA registries, derivation, controls, and Rule 5 tags verified"
else
  fail "live N40-KA registry verification failed"
fi

# Verify _plant_output_proves_catch and Step 3 _assert_step_plant_catch behaviorally:
# an unrelated exit 101 (e.g. compile failure), exit 127, bare 278 without KA-854 diagnostic,
# wrong panic, and exit 0 MUST fail with normal polarity (observed=0 expected=1), while an
# authentic sum_279 libtest failure with KA-854 convergence sum diagnostic MUST pass (1 == 1).
# shellcheck source=scripts/e2e/register_known_answers.sh
source "${E2E_SCRIPT}"
_SCRATCH="$(mktemp -d "${TMPDIR:-/tmp}/frob_n40_ka_selftest.XXXXXX")"
: > "${_SCRATCH}/empty.out"
printf 'error[E0432]: unresolved import at line 278\n' > "${_SCRATCH}/compile.out"
printf 'test sum_279 ... FAILED\nthread panicked at unexpected IO error (line 278)\n' > "${_SCRATCH}/unrelated.out"
printf 'test sum_279 ... FAILED\nProvisionalTagPastDue\n' > "${_SCRATCH}/wrong.out"
printf 'test sum_279 ... FAILED\nKA-854 stated convergence sum 278 disagrees with 279\n' > "${_SCRATCH}/auth.out"

_proof_ok=1
if _plant_output_proves_catch 127 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/empty.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/compile.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/unrelated.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 101 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/wrong.out"; then _proof_ok=0; fi
if _plant_output_proves_catch 0 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/auth.out"; then _proof_ok=0; fi
if ! _plant_output_proves_catch 101 "sum_279" "${SUM_279_EXPECTED_DIAG}" "${_SCRATCH}/auth.out"; then _proof_ok=0; fi
if [ "${_proof_ok}" -eq 1 ]; then
  ok "_plant_output_proves_catch refuses exit 127, compile errors, unrelated/wrong panics, and exit 0"
else
  fail "_plant_output_proves_catch accepted a bogus failure or rejected an authentic catch"
fi

# Behavioral replay of Step 3 `_assert_step_plant_catch` against a real failing shell command
# returning exit 101 with an unrelated compile failure on stderr (and against an authentic catch).
_step3_behavioral_ok=1
if ! (
  set -euo pipefail
  E2E_WORK_DIR="${_SCRATCH}/step3_work"
  mkdir -p "${E2E_WORK_DIR}"
  _spy_log="${E2E_WORK_DIR}/asserts.log"
  e2e_assert_eq() {
    printf '%s|%s|%s\n' "$1" "$2" "$3" >> "${_spy_log}"
  }

  # Case A: unrelated exit 101 compile failure on stderr MUST fail Step 3 (observed=0 expected=1)
  E2E_LAST_STDOUT="${E2E_WORK_DIR}/case_a.stdout"
  E2E_LAST_STDERR="${E2E_WORK_DIR}/case_a.stderr"
  E2E_LAST_EXIT=0
  /bin/sh -c 'echo "negative control only: unrelated compile failure" >&2; exit 101' \
    > "${E2E_LAST_STDOUT}" 2> "${E2E_LAST_STDERR}" || E2E_LAST_EXIT=$?
  if _assert_step_plant_catch "off-by-one-278" "sum_279" "${SUM_279_EXPECTED_DIAG}" "GATE-GAUNT-02" "step3_off_by_one_278_proved"; then
    exit 1
  fi
  if ! grep -Fqx 'step3_off_by_one_278_proved|0|1' "${_spy_log}"; then exit 1; fi

  # Case B: exit 127 (cargo missing) MUST fail Step 3 (observed=0 expected=1)
  : > "${_spy_log}"
  : > "${E2E_LAST_STDOUT}"
  printf 'cargo: command not found\n' > "${E2E_LAST_STDERR}"
  E2E_LAST_EXIT=127
  if _assert_step_plant_catch "off-by-one-278" "sum_279" "${SUM_279_EXPECTED_DIAG}" "GATE-GAUNT-02" "step3_off_by_one_278_proved"; then
    exit 1
  fi
  if ! grep -Fqx 'step3_off_by_one_278_proved|0|1' "${_spy_log}"; then exit 1; fi

  # Case C: authentic sum_279 libtest failure on stdout + KA-854 panic on stderr MUST pass (1 == 1)
  : > "${_spy_log}"
  E2E_LAST_EXIT=0
  /bin/sh -c 'printf "test sum_279 ... FAILED\n"; printf "KA-854 stated convergence sum 278 disagrees with 279\n" >&2; exit 101' \
    > "${E2E_LAST_STDOUT}" 2> "${E2E_LAST_STDERR}" || E2E_LAST_EXIT=$?
  if ! _assert_step_plant_catch "off-by-one-278" "sum_279" "${SUM_279_EXPECTED_DIAG}" "GATE-GAUNT-02" "step3_off_by_one_278_proved"; then
    exit 1
  fi
  if ! grep -Fqx 'step3_off_by_one_278_proved|1|1' "${_spy_log}"; then exit 1; fi
); then
  _step3_behavioral_ok=0
fi
if [ "${_step3_behavioral_ok}" -eq 1 ]; then
  ok "Step 3 _assert_step_plant_catch behaviorally rejects unrelated 101 and exit 127, accepts authentic sum_279 catch"
else
  fail "Step 3 _assert_step_plant_catch behavioral check failed"
fi

# Verify Step 2 routes g0_laws through e2e_tier with isolated FROB_GAUNTLET_RECEIPTS_DIR
# and asserts the captured receipt file (preventing frob-e2e lint `tier-without-receipt`).
# shellcheck disable=SC2016
check "Step 2 exports isolated FROB_GAUNTLET_RECEIPTS_DIR" \
  grep -Fq 'export FROB_GAUNTLET_RECEIPTS_DIR="${E2E_WORK_DIR}/gauntlet-receipts"' "${TARGET_SCRIPT}"
check "Step 2 routes g0_laws through e2e_tier --mutations" \
  grep -Fq '_in_workspace e2e_tier g0_laws register_known_answers --mutations' "${TARGET_SCRIPT}"
# shellcheck disable=SC2016
check "Step 2 asserts captured g0_laws receipt file" \
  grep -Fq 'e2e_assert_file "g0_register_known_answers_receipt" "${E2E_LAST_RECEIPT}" --gate "GATE-GAUNT-02"' "${TARGET_SCRIPT}"

# Behavioral end-to-end replay of register_known_answers.sh against a stub `cargo` in an
# isolated PATH, verified by the real `frob-e2e lint` binary when available locally.
_FROB_E2E_BIN=""
for _cand in \
  "${FROB_E2E_TOOL:-}" \
  "${REPO_ROOT}/target/debug/frob-e2e" \
  "${REPO_ROOT}/target/release/frob-e2e" \
  "${RCH_TARGET_BASE:-/tmp}/frob-e2e/debug/frob-e2e" \
  "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e"; do
  if [ -n "${_cand}" ] && [ -x "${_cand}" ]; then
    _FROB_E2E_BIN="${_cand}"
    break
  fi
done

if [ -n "${_FROB_E2E_BIN}" ]; then
  _lint_ok=1
  if ! (
    set -euo pipefail
    _bin_dir="${_SCRATCH}/fake_bin"
    _logs_dir="${_SCRATCH}/e2e_logs"
    _scratch_dir="${_SCRATCH}/e2e_scratch"
    mkdir -p "${_bin_dir}" "${_logs_dir}" "${_scratch_dir}"
    cat > "${_bin_dir}/cargo" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
case "${args}" in
  *"--test g0_laws"*)
    [ -n "${FROB_GAUNTLET_RECEIPTS_DIR:-}" ] || exit 91
    mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"
    printf '{"schema":"frob.gauntlet.receipt/1","tier":"G0","entries":[]}\n' \
      > "${FROB_GAUNTLET_RECEIPTS_DIR}/stub_g0_receipt.json"
    i=1
    while [ "${i}" -le 20 ]; do
      printf 'n40_ka_row: id=KA-%d status=pass\n' "$((849 + i))"
      i=$((i + 1))
    done
    printf 'n40_ka_row: id=KA-863 status=unbound\n'
    printf 'n40_ka_row: id=KA-866 status=unbound\n'
    printf 'n40_ka_row: id=KA-878 status=unbound\n'
    i=1
    while [ "${i}" -le 9 ]; do
      printf 'n40_ka_row: id=KA-%d status=not-yet-due\n' "$((872 + i))"
      i=$((i + 1))
    done
    exit 0
    ;;
  *"-- sum_279 --exact"*)
    printf 'test sum_279 ... FAILED\n'
    printf 'test result: FAILED. 0 passed; 1 failed; 0 ignored; 0 measured; 14 filtered out\n'
    printf 'KA-854 stated convergence sum 278 disagrees with 279\n' >&2
    exit 101
    ;;
  *"--test register_known_answers"*)
    printf 'test result: ok. 15 passed; 0 failed; 0 ignored\n'
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
SH
    chmod +x "${_bin_dir}/cargo"
    _run_rc=0
    PATH="${_bin_dir}:${PATH}" \
      FROB_E2E_TOOL="${_FROB_E2E_BIN}" \
      E2E_LOGS_ROOT="${_logs_dir}" \
      E2E_SCRATCH_ROOT="${_scratch_dir}" \
      bash "${TARGET_SCRIPT}" --milestone M0 > "${_SCRATCH}/replay.out" 2>&1 || _run_rc=$?
    if [ "${_run_rc}" -ne 77 ]; then
      printf '  [replay] expected exit 77, got %d:\n' "${_run_rc}" >&2
      cat "${_SCRATCH}/replay.out" >&2
      exit 1
    fi
    _stamp="$(cat "${_logs_dir}/register_known_answers/LATEST")"
    _ndjson="${_logs_dir}/register_known_answers/${_stamp}.ndjson"
    [ -f "${_ndjson}" ] || { printf '  [replay] missing ndjson %s\n' "${_ndjson}" >&2; exit 1; }
    if ! grep -Fq '"receipt":"stub_g0_receipt"' "${_ndjson}"; then
      printf '  [replay] missing receipt field in %s\n' "${_ndjson}" >&2
      cat "${_ndjson}" >&2
      exit 1
    fi
    if ! "${_FROB_E2E_BIN}" lint "${_ndjson}" > "${_SCRATCH}/lint.out" 2>&1; then
      printf '  [replay] frob-e2e lint failed:\n' >&2
      cat "${_SCRATCH}/lint.out" >&2
      exit 1
    fi
  ); then
    _lint_ok=0
  fi
  if [ "${_lint_ok}" -eq 1 ]; then
    ok "behavioral replay with e2e_tier captures receipt and passes frob-e2e lint cleanly (0 findings)"
  else
    fail "behavioral replay with e2e_tier failed receipt capture or frob-e2e lint"
  fi
else
  ok "frob-e2e binary absent locally (behavioral lint replay skipped)"
fi

printf 'register_known_answers_test.sh: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
