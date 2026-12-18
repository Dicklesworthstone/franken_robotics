#!/usr/bin/env bash
# e2e: bead=N35-KA milestone=M1 labels=spark,registry gates= seed=0 timeout_s=1800 needs=cpu plants=ka786-pad-zero,ka791-drop-control,ka789-n-300
#
# End-to-end verification of the Numerics and Determinism known-answer registry
# (N35-KA, KA-785..KA-805, Appendix M.34):
#   1. Runs `cargo test -p frob-conformance --test registry_check` and `--test ka_numerics`.
#   2. Computes and asserts the SHA-256 of `crates/frob-conformance/registry/known_answers.toml`,
#      runs `numerics_ka_check` across all 21 rows (KA-785..KA-805), logs row count (21),
#      per-row eligibility, owner, due, post-seed `control.nc` count, and owner test binding
#      status (`bound`, `not due`, or `unbound`; unlanded owners logged, not failed per
#      KNOWN_DRIFTS rule 7).
#   3. Plants three negative-control defects on isolated scratch copies under `${E2E_WORK_DIR}`:
#        - ka786-pad-zero: rewrites KA-786 bit pattern `0x80000000` to `0x00000000`
#        - ka791-drop-control: deletes KA-791 control text
#        - ka789-n-300: rewrites KA-789 `min_admissible_n` from 299 to 300
#      and requires each plant to fail `numerics_ka_check` (exit 101 + expected diagnostics).
#
# Emits `gates: []` in summary (per N35-KA specification).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_file_sha256() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_make_numerics_scratch_tree() {
  local repo_root="$1"
  local dst="$2"
  mkdir -p "${dst}/crates/frob-conformance/registry" \
           "${dst}/registries" \
           "${dst}/docs/derivations" \
           "${dst}/docs/pilots" \
           "${dst}/receipts/pilots"
  cp "${repo_root}/franken-stack.lock" "${dst}/franken-stack.lock"
  cp "${repo_root}/Cargo.toml" "${dst}/Cargo.toml"
  cp "${repo_root}/registries/gates.toml" "${dst}/registries/gates.toml"
  local f
  for f in \
    known_answers.toml \
    counterexamples.toml \
    controls.toml \
    pilots.toml \
    allocations.toml \
    rule_gates.toml \
    seed_map.toml \
    seed_findings.toml \
    relations.toml \
    coverage_plan_time.toml; do
    if [ -f "${repo_root}/crates/frob-conformance/registry/${f}" ]; then
      cp "${repo_root}/crates/frob-conformance/registry/${f}" \
         "${dst}/crates/frob-conformance/registry/${f}"
    fi
  done
  if [ -d "${repo_root}/docs/derivations" ]; then
    cp -R "${repo_root}/docs/derivations/." "${dst}/docs/derivations/"
  fi
  if [ -d "${repo_root}/docs/pilots" ]; then
    cp -R "${repo_root}/docs/pilots/." "${dst}/docs/pilots/"
  fi
  if [ -d "${repo_root}/receipts/pilots" ]; then
    cp -R "${repo_root}/receipts/pilots/." "${dst}/receipts/pilots/"
  fi
}

_apply_numerics_plant_python() {
  local tree="$1"
  local plant="$2"
  python3 -B - "${tree}" "${plant}" <<'PY'
import pathlib, sys, tomllib

root = pathlib.Path(sys.argv[1])
plant = sys.argv[2]
ka_p = root / "crates/frob-conformance/registry/known_answers.toml"
txt = ka_p.read_text(encoding="utf-8")

if plant == "ka786-pad-zero":
    start = txt.index('[[ka]]\nid = "KA-786"')
    end = txt.index('[[ka]]\nid = "KA-787"')
    block = txt[start:end]
    needle = 'sum_bits = "0x80000000"'
    assert needle in block, f"expected {needle!r} in KA-786 block"
    mutated_block = block.replace(needle, 'sum_bits = "0x00000000"', 1)
    mutated = txt[:start] + mutated_block + txt[end:]
    parsed = tomllib.loads(mutated)
    r786 = next(r for r in parsed["ka"] if r.get("id") == "KA-786")
    assert r786["truth"]["value"]["sum_bits"] == "0x00000000", "ka786-pad-zero plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
elif plant == "ka791-drop-control":
    start = txt.index('[[ka]]\nid = "KA-791"')
    end = txt.index('[[ka]]\nid = "KA-792"')
    block = txt[start:end]
    idx_c = block.index("control = {")
    idx_nl = block.index("\n", idx_c)
    mutated_block = block[:idx_c] + 'control = { text = "", nc = [] }' + block[idx_nl:]
    mutated = txt[:start] + mutated_block + txt[end:]
    parsed = tomllib.loads(mutated)
    r791 = next(r for r in parsed["ka"] if r.get("id") == "KA-791")
    assert r791["control"]["text"] == "", "ka791-drop-control plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
elif plant == "ka789-n-300":
    start = txt.index('[[ka]]\nid = "KA-789"')
    end = txt.index('[[ka]]\nid = "KA-790"')
    block = txt[start:end]
    needle = "min_admissible_n = 299"
    assert needle in block, f"expected {needle!r} in KA-789 block"
    mutated_block = block.replace(needle, "min_admissible_n = 300", 1)
    mutated = txt[:start] + mutated_block + txt[end:]
    parsed = tomllib.loads(mutated)
    r789 = next(r for r in parsed["ka"] if r.get("id") == "KA-789")
    assert r789["truth"]["value"]["min_admissible_n"] == 300, "ka789-n-300 plant invalid"
    ka_p.write_text(mutated, encoding="utf-8")
else:
    raise SystemExit(f"unknown N35-KA plant: {plant}")
PY
}

_parse_numerics_ka_output() {
  local log_file="$1"
  python3 -B - "${log_file}" <<'PY'
import re, sys

txt = open(sys.argv[1], "r", encoding="utf-8", errors="replace").read()
rows = []
for m in re.finditer(r"(?:^|\.\.\. )NUMERICS_KA_ROW\t([^\n]+)", txt, re.MULTILINE):
    parts = m.group(1).strip().split("\t")
    if len(parts) == 7:
        rows.append(parts)

sum_m = re.search(r"(?:^|\.\.\. )NUMERICS_KA_SUMMARY\s+([^\n]+)", txt, re.MULTILINE)
kv = {}
if sum_m:
    for tok in sum_m.group(1).strip().split():
        if "=" in tok:
            k, v = tok.split("=", 1)
            kv[k] = v

print(
    f"SUMMARY {kv.get('rows', '0')} {kv.get('stated', '0')} {kv.get('open_controls', '0')} "
    f"{kv.get('bound', '0')} {kv.get('not_due', '0')} {kv.get('unbound', '0')}"
)
for r in rows:
    print("ROW\t" + "\t".join(r))
PY
}

# Behavioral verifier for libtest negative-control catches:
# Requires exact exit 101, libtest `test <fn> ... FAILED`, and expected diagnostic tokens.
_plant_output_proves_catch() {
  local exit_code="$1"
  local combined_file="$2"
  local test_fn="$3"
  local tok1="$4"
  local tok2="${5:-}"
  [ "${exit_code}" = "101" ] || return 1
  grep -Fq -- "test ${test_fn} ... FAILED" "${combined_file}" || return 1
  grep -Fq -- "${tok1}" "${combined_file}" || return 1
  if [ -n "${tok2}" ]; then
    grep -Fq -- "${tok2}" "${combined_file}" || return 1
  fi
  return 0
}

_numerics_ka_plant_active() {
  case "$1" in
    ka786-pad-zero) e2e_plant "ka786-pad-zero" ;;
    ka791-drop-control) e2e_plant "ka791-drop-control" ;;
    ka789-n-300) e2e_plant "ka789-n-300" ;;
    *) return 1 ;;
  esac
}

# Validate one parsed NUMERICS_KA_ROW against the N35-KA contract (never a tautology).
_validate_numerics_row() {
  local kid="$1" owner="$2" due="$3" tier="$4" elig="$5" nc_cnt="$6" binding="$7"
  local errs=""
  case "${kid}" in
    KA-78[5-9]|KA-79[0-9]|KA-80[0-5]) ;;
    *) errs="${errs}id=${kid};" ;;
  esac
  case "${due}" in
    M1|M2|M3) ;;
    *) errs="${errs}due=${due};" ;;
  esac
  case "${tier}" in
    G0|G1|G3|G5) ;;
    *) errs="${errs}tier=${tier};" ;;
  esac
  case "${elig}" in
    eligible|obligation:*|flagged:*|conditional) ;;
    *) errs="${errs}elig=${elig};" ;;
  esac
  case "${binding}" in
    bound|"not due"|unbound) ;;
    *) errs="${errs}binding=${binding};" ;;
  esac
  case "${kid}" in
    KA-800|KA-803|KA-805)
      [ "${owner}" = "-" ] || errs="${errs}owner=${owner}(expected -);"
      ;;
    *)
      [ -n "${owner}" ] && [ "${owner}" != "-" ] || errs="${errs}owner=${owner}(expected non-empty);"
      ;;
  esac
  case "${kid}" in
    KA-785|KA-786|KA-787|KA-788|KA-789|KA-790|KA-791|KA-793|KA-796|KA-798|KA-800|KA-801)
      case "${nc_cnt}" in
        ''|*[!0-9]*) errs="${errs}nc=${nc_cnt}(not int);" ;;
        *) [ "${nc_cnt}" -ge 1 ] || errs="${errs}nc=${nc_cnt}(expected >=1);" ;;
      esac
      ;;
    *)
      [ "${nc_cnt}" = "0" ] || errs="${errs}nc=${nc_cnt}(expected 0);"
      ;;
  esac
  if [ -z "${errs}" ]; then
    printf 'ok\n'
  else
    printf '%s\n' "${errs}"
  fi
}

# Fail-closed evaluator for one planted defect run.
# Requires authentic libtest catch (exit 101 + FAILED line + diagnostic tokens).
# Under --verify-plants, exits 1 with a plant-named failed assert ONLY on authentic catch;
# survived plants (exit 0) and driver/compile errors emit an unrelated failure and exit 2.
_eval_numerics_plant_result() {
  local plant="$1" exit_code="$2" combined="$3" tok1="$4" tok2="$5"
  local caught_ok=0
  if _plant_output_proves_catch "${exit_code}" "${combined}" "numerics_ka_check" "${tok1}" "${tok2}"; then
    caught_ok=1
  fi
  if _numerics_ka_plant_active "${plant}"; then
    if [ "${caught_ok}" -eq 1 ]; then
      e2e_assert_eq "${plant}:caught" "rejected:${tok1}:${tok2}" "accepted"
      exit 1
    elif [ "${exit_code}" = "0" ]; then
      e2e_assert_eq "harness_plant_survived" "exit=0" "libtest_failure_with_${tok1}"
      exit 2
    else
      e2e_assert_eq "harness_driver_execution_error" "exit=${exit_code}" "libtest_failure_with_${tok1}"
      exit 2
    fi
  else
    if [ "${caught_ok}" -eq 1 ]; then
      _CONTROLS_CAUGHT=$((_CONTROLS_CAUGHT + 1))
      _e2e_emit_assert "${plant}" negative-control pass \
        --caught true \
        --observed "exit=101:${tok1}:${tok2}" \
        --expected "exit=101:${tok1}:${tok2}"
    else
      _e2e_emit_assert "${plant}" negative-control fail \
        --caught false \
        --observed "exit=${exit_code}" \
        --expected "exit=101:${tok1}:${tok2}"
    fi
  fi
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

if [ "${1:-}" = "--dry-run" ]; then
  export E2E_DRY_RUN=1
  shift
fi

e2e_init "numerics_ka_registry" "N35-KA" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] numerics_ka_registry.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
LIVE_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/known_answers.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-numerics-ka-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"
export CARGO_PROFILE_DEV_DEBUG=0
export CARGO_PROFILE_TEST_DEBUG=0

SCRATCH="${E2E_WORK_DIR}/scratch_numerics_ka"
mkdir -p "${SCRATCH}"

TOML_SHA256_BEFORE="$(_file_sha256 "${LIVE_TOML}")"
e2e_assert_eq "known_answers_toml_sha256_len" "${#TOML_SHA256_BEFORE}" "64"

# ---------------------------------------------------------------------------
# Step 1: Run registry_check and ka_numerics unit tests
# ---------------------------------------------------------------------------
e2e_step "registry_and_unit_tests" "Run registry_check and ka_numerics unit tests"

e2e_cmd --name "cargo_test_registry_check" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test registry_check
e2e_assert_eq "registry_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_ka_numerics" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_numerics
e2e_assert_eq "ka_numerics_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Inspect all 21 Numerics rows, seeding counts, and owner bindings
# ---------------------------------------------------------------------------
e2e_step "numerics_metrics_and_seeding" "Report per-row eligibility, owner, due, post-seed control.nc counts, and owner test binding status"

e2e_cmd --name "numerics_ka_check_live" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      "FROB_TEST_SEED=${E2E_SEED}" \
      "FROB_N35_KA_ROOT=${E2E_REPO_ROOT}" \
      "FROB_N35_WORKSPACE_ROOT=${E2E_REPO_ROOT}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_numerics -- \
    --ignored --exact --nocapture numerics_ka_check
e2e_assert_eq "numerics_ka_check_live_exit" "${E2E_LAST_EXIT}" "0"

PARSED_TXT="${SCRATCH}/numerics_ka_parsed.txt"
_parse_numerics_ka_output "${E2E_LAST_STDOUT}" > "${PARSED_TXT}"

_rows_count=0
_stated_count=0
_open_controls=0
_bound_count=0
_not_due_count=0
_unbound_count=0

while IFS= read -r line; do
  case "${line}" in
    SUMMARY\ *)
      read -r _ _rows_count _stated_count _open_controls _bound_count _not_due_count _unbound_count <<EOF
${line}
EOF
      ;;
    ROW[[:space:]]*)
      IFS=$'\t' read -r _ _kid _owner _due _tier _elig _nc_cnt _binding <<EOF
${line}
EOF
      _row_verdict="$(_validate_numerics_row "${_kid}" "${_owner}" "${_due}" "${_tier}" "${_elig}" "${_nc_cnt}" "${_binding}")"
      e2e_assert_eq "row_${_kid}_contract" "${_row_verdict}" "ok" --ka "${_kid}"
      e2e_metric "numerics_${_kid}_control_nc_count" "${_nc_cnt}" "controls" --observe
      ;;
  esac
done < "${PARSED_TXT}"

e2e_assert_eq "numerics_ka_row_count" "${_rows_count}" "21"
e2e_metric "numerics_ka_rows_total" "${_rows_count}" "rows" "==" "21"
e2e_metric "numerics_ka_stated_controls" "${_stated_count}" "rows" "==" "12"
e2e_metric "numerics_ka_open_controls" "${_open_controls}" "rows" "==" "9"
e2e_metric "numerics_ka_owner_tests_bound" "${_bound_count}" "rows" --observe
e2e_metric "numerics_ka_owner_tests_not_due" "${_not_due_count}" "rows" --observe
e2e_metric "numerics_ka_owner_tests_unbound" "${_unbound_count}" "rows" --observe

# ---------------------------------------------------------------------------
# Step 3: Three negative-control plants on isolated scratch copies
# ---------------------------------------------------------------------------
_CONTROLS_CAUGHT=0

_run_numerics_plant() {
  local plant="$1"
  local tok1="$2"
  local tok2="$3"

  local tree="${SCRATCH}/tree_${plant}"
  _make_numerics_scratch_tree "${E2E_REPO_ROOT}" "${tree}"
  _apply_numerics_plant_python "${tree}" "${plant}"

  e2e_step "plant_${plant}" "Verify planted defect rejected: ${plant}"
  e2e_cmd --name "plant_${plant}_cmd" --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
        "FROB_TEST_SEED=${E2E_SEED}" \
        "FROB_N35_KA_ROOT=${tree}" \
        "FROB_N35_WORKSPACE_ROOT=${E2E_REPO_ROOT}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test ka_numerics -- \
      --ignored --exact --nocapture numerics_ka_check

  local combined="${SCRATCH}/plant_${plant}.combined.log"
  cat "${E2E_LAST_STDOUT}" "${E2E_LAST_STDERR}" > "${combined}" 2>/dev/null || true
  _eval_numerics_plant_result "${plant}" "${E2E_LAST_EXIT}" "${combined}" "${tok1}" "${tok2}"
}

_run_numerics_plant "ka786-pad-zero" "KA-786" "0x80000000"
_run_numerics_plant "ka791-drop-control" "KA-791" "control"
_run_numerics_plant "ka789-n-300" "KA-789" "299"

e2e_metric "numerics_ka_controls_caught" "${_CONTROLS_CAUGHT}" "controls" "==" "3"

# Verify committed known_answers.toml digest stayed unchanged.
e2e_step "digest_integrity" "Verify committed known_answers.toml was not mutated"
TOML_SHA256_AFTER="$(_file_sha256 "${LIVE_TOML}")"
e2e_assert_digest_eq "known_answers_toml_untouched" "${TOML_SHA256_BEFORE}" "${TOML_SHA256_AFTER}"
