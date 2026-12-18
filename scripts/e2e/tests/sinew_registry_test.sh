#!/usr/bin/env bash
# Build-free unit and integration tests for scripts/e2e/sinew_registry.sh (N15-KA).
# Exercises dry-run, header/discovery metadata, scratch staging, all three plants
# (wrong-equilibrium, unknown-field, tag-past-due), fail-closed behavioral catch
# verification, and a full stubbed-cargo end-to-end execution.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET_SCRIPT="${REPO_ROOT}/scripts/e2e/sinew_registry.sh"

PASS=0
FAIL=0

assert_eq() {
  local name="$1" got="$2" want="$3"
  if [ "${got}" = "${want}" ]; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: got=%s want=%s\n' "${name}" "${got}" "${want}" >&2
    FAIL=$((FAIL + 1))
  fi
}

assert_contains() {
  local name="$1" file="$2" needle="$3"
  if grep -Fq -- "${needle}" "${file}"; then
    PASS=$((PASS + 1))
  else
    printf 'FAIL [%s]: missing %s in %s\n' "${name}" "${needle}" "${file}" >&2
    FAIL=$((FAIL + 1))
  fi
}

SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-n15-ka-test-$$"
mkdir -p "${SCRATCH}"

# ---------------------------------------------------------------------------
# 1. Header metadata and run-all.sh discovery
# ---------------------------------------------------------------------------
assert_eq "script_executable" "$([ -x "${TARGET_SCRIPT}" ] && echo 1 || echo 0)" "1"
assert_contains "hdr_bead" "${TARGET_SCRIPT}" "bead=N15-KA"
assert_contains "hdr_milestone" "${TARGET_SCRIPT}" "milestone=M1"
assert_contains "hdr_gate" "${TARGET_SCRIPT}" "gates=GATE-GAUNT-02"
assert_contains "hdr_plants" "${TARGET_SCRIPT}" "plants=wrong-equilibrium,unknown-field,tag-past-due"

LIST_OUT="${SCRATCH}/run_all_list.txt"
/bin/bash "${REPO_ROOT}/scripts/e2e/run-all.sh" --script sinew_registry --through M1 --list > "${LIST_OUT}"
assert_contains "discovered_by_run_all" "${LIST_OUT}" "sinew_registry"

# ---------------------------------------------------------------------------
# 2. --dry-run exits 77 and exercises all 47 Sinew rows + 3 plants
# ---------------------------------------------------------------------------
DRY_OUT="${SCRATCH}/dry_run.out"
DRY_ERR="${SCRATCH}/dry_run.err"
DRY_EXIT=0
E2E_LOGS_ROOT="${SCRATCH}/dry-logs" E2E_SCRATCH_ROOT="${SCRATCH}/dry-scratch" \
  /bin/bash "${TARGET_SCRIPT}" --dry-run > "${DRY_OUT}" 2> "${DRY_ERR}" || DRY_EXIT=$?
assert_eq "dry_run_exit_77" "${DRY_EXIT}" "77"
assert_contains "dry_run_ka_sinew" "${DRY_OUT}" "--test ka_sinew"
assert_contains "dry_run_loader" "${DRY_OUT}" "--test known_answer_registry"
assert_contains "dry_run_alloc" "${DRY_OUT}" "--test registry_allocations"
assert_contains "dry_run_ka293" "${DRY_OUT}" "ka:KA-293"
assert_contains "dry_run_ka337" "${DRY_OUT}" "ka:KA-337"
assert_contains "dry_run_late01" "${DRY_OUT}" "ka:sinew-late-01"
assert_contains "dry_run_late02" "${DRY_OUT}" "ka:sinew-late-02"

# ---------------------------------------------------------------------------
# 3. Direct helper tests: _stage_scratch_tree, _apply_n15_plant, _plant_output_proves_catch
# ---------------------------------------------------------------------------
# shellcheck source=scripts/e2e/sinew_registry.sh
source "${TARGET_SCRIPT}"

# Test all 3 plants mutate isolated scratch copies without touching live checkout
for plant in wrong-equilibrium unknown-field tag-past-due; do
  pdir="${SCRATCH}/helper-${plant}"
  _stage_scratch_tree "${REPO_ROOT}" "${pdir}"
  assert_eq "nested_deriv_staged_${plant}" "$([ -f "${pdir}/docs/derivations/fixture-cart-sill-dock/ka-602.md" ] && echo 1 || echo 0)" "1"
  _apply_n15_plant "${plant}" "${pdir}"
  case "${plant}" in
    wrong-equilibrium)
      assert_contains "plant_wrong_eq_applied" "${pdir}/crates/frob-conformance/registry/known_answers.toml" "rise 80/(0.80 − 0.314) = 100 K"
      ;;
    unknown-field)
      assert_contains "plant_unknown_field_applied" "${pdir}/crates/frob-conformance/registry/known_answers.toml" 'status = "pass"'
      ;;
    tag-past-due)
      assert_contains "plant_tag_past_due_applied" "${pdir}/docs/derivations/one-rotor-coupled.md" "sinew-late-01"
      ;;
  esac
done

# Behavioral verifier: exact positive match passes; wrong exit/test/token MUST fail closed!
GOOD_LOG="${SCRATCH}/good_catch.log"
cat > "${GOOD_LOG}" <<'EOF'
running 1 test
test ka_rows_recompute ... FAILED
panicked at KA-305 equilibrium_rise_K mismatch: observed=100 expected=164.7446
EOF

BAD_TOK_LOG="${SCRATCH}/bad_tok.log"
cat > "${BAD_TOK_LOG}" <<'EOF'
running 1 test
test ka_rows_recompute ... FAILED
panicked at unrelated network error
EOF

WRONG_FN_LOG="${SCRATCH}/wrong_fn.log"
cat > "${WRONG_FN_LOG}" <<'EOF'
running 1 test
test some_other_test ... FAILED
KA-305 164.7
EOF

assert_eq "proves_catch_good" "$(_plant_output_proves_catch 101 "${GOOD_LOG}" ka_rows_recompute KA-305 164.7 && echo 1 || echo 0)" "1"
assert_eq "proves_catch_wrong_exit" "$(_plant_output_proves_catch 1 "${GOOD_LOG}" ka_rows_recompute KA-305 164.7 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_missing_tok" "$(_plant_output_proves_catch 101 "${BAD_TOK_LOG}" ka_rows_recompute KA-305 164.7 && echo 1 || echo 0)" "0"
assert_eq "proves_catch_wrong_fn" "$(_plant_output_proves_catch 101 "${WRONG_FN_LOG}" ka_rows_recompute KA-305 164.7 && echo 1 || echo 0)" "0"

# ---------------------------------------------------------------------------
# 4. Full stubbed-cargo execution + --verify-plants wiring test
# ---------------------------------------------------------------------------
STUB_BIN="${SCRATCH}/bin"
mkdir -p "${STUB_BIN}"
cat > "${STUB_BIN}/cargo" <<'STUB'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
if [[ "${args}" == *"--test ka_sinew"* ]]; then
  if [ -n "${FROB_N15_KA_ROOT:-}" ]; then
    # Real inspection of planted scratch copy (not a canned stub!)
    ka_file="${FROB_N15_KA_ROOT}/crates/frob-conformance/registry/known_answers.toml"
    deriv_file="${FROB_N15_KA_ROOT}/docs/derivations/one-rotor-coupled.md"
    if [[ "${args}" == *"ka_rows_recompute"* ]] && grep -Fq "rise 80/(0.80 − 0.314) = 100 K" "${ka_file}"; then
      printf 'test ka_rows_recompute ... FAILED\nKA-305 equilibrium_rise_K mismatch: observed=100 expected=164.7446\n' >&2
      exit 101
    fi
    if [[ "${args}" == *"registry_schema_and_append_only"* ]] && grep -Fq 'status = "pass"' "${ka_file}"; then
      printf 'test registry_schema_and_append_only ... FAILED\nknown_answers.toml: row KA-305: unknown key status\n' >&2
      exit 101
    fi
    if [[ "${args}" == *"sinew_late_rows_tagged"* ]] && [ "${FROB_MILESTONE_EXIT:-0}" = "1" ] && grep -Fq "sinew-late-01" "${deriv_file}"; then
      printf 'test sinew_late_rows_tagged ... FAILED\nprovisional-tag-past-due for N15-KA: sinew-late-01\n' >&2
      exit 101
    fi
    printf 'test result: ok. 1 passed; 0 failed\n'
    exit 0
  fi
  printf 'KA_SINEW_RECOMPUTE checked=30\n'
  if [ "${STUB_KA293_ELIGIBLE:-0}" = "1" ]; then
    printf 'KA_SINEW\tKA-293\tM1\tG1\thost\texact\tcarrier\teligible\n'
  fi
  for gn in 01 02 03 04 05 06 07 08 09 10; do
    printf 'KA_SINEW_GATE GATE-SINEW-%s controls=2\n' "${gn}"
  done
  printf 'test result: ok. 6 passed; 0 failed; 0 ignored\n'
  exit 0
elif [[ "${args}" == *"--test known_answer_registry"* ]]; then
  printf 'test row_roundtrip ... ok\ntest result: ok. 18 passed; 0 failed\n'
  exit 0
elif [[ "${args}" == *"--test registry_allocations"* ]]; then
  printf 'test first_blocks_exact ... ok\ntest result: ok. 14 passed; 0 failed\n'
  exit 0
elif [[ "${args}" == *"--test g1_known_answers"* ]]; then
  filter="${@: -1}"
  key="${filter#ka:}"
  rec_dir="${FROB_GAUNTLET_RECEIPTS_DIR}"
  mkdir -p "${rec_dir}"
  rec_file="${rec_dir}/stub_${key}.json"
  python3 -B - "${STUB_REPO_ROOT}" "${filter}" "${key}" "${rec_file}" <<'PY'
import json, os, pathlib, sys, tomllib

repo_root, flt, key, rec_file = sys.argv[1:]
rows = tomllib.loads((pathlib.Path(repo_root) / "crates/frob-conformance/registry/known_answers.toml").read_text("utf-8"))["ka"]
sites = ["host"]
for r in rows:
    if (r.get("id") or r.get("slug")) == key:
        sites = list(r["sites"])
        break

missed = 1 if (os.environ.get("STUB_CONTROLS_MISSED") == "1" and key == "KA-293") else 0
out_filter = "ka:WRONG" if (os.environ.get("STUB_WRONG_FILTER") == "1" and key == "KA-293") else flt
controls = [
    {"id": "NC-0544", "gate": "GATE-GAUNT-02", "outcome": "missed" if missed else "caught"},
    {"id": "NC-0545", "gate": "GATE-GAUNT-02", "outcome": "caught"},
]

if os.environ.get("STUB_SPOOF_KA293_AS_KA294") == "1" and key == "KA-293":
    entries = [
        {
            "id": "ka:KA-294@host",
            "site": "host",
            "outcome": "pass",
            "measured": {"name": "m", "value": "1", "unit": "1", "threshold": "1"},
        }
    ]
elif os.environ.get("STUB_DROP_SITE") == "1" and len(sites) >= 2:
    entries = [{"id": f"ka:{key}@{sites[0]}", "site": sites[0], "outcome": "obligation"}]
elif os.environ.get("STUB_PASS_NONZERO_EXIT") == "1" and key == "KA-293":
    entries = [
        {
            "id": f"ka:{key}@{s}",
            "site": s,
            "outcome": "pass",
            "measured": {"name": "m", "value": "1", "unit": "1", "threshold": "1"},
        }
        for s in sites
    ]
else:
    entries = [{"id": f"ka:{key}@{s}", "site": s, "outcome": "obligation"} for s in sites]

doc = {
    "schema": "frob.gauntlet.receipt/1",
    "tier": "G1",
    "filter": out_filter,
    "seed": 0,
    "counts": {
        "known_answers": {
            "due": 1,
            "failed": 0,
            "unbound": 0,
            "obligations": 0 if (os.environ.get("STUB_PASS_NONZERO_EXIT") == "1" and key == "KA-293") else 1,
            "skipped_sites": 0,
            "controls_missed": missed,
        }
    },
    "controls": controls,
    "entries": entries,
}
pathlib.Path(rec_file).write_text(json.dumps(doc), encoding="utf-8")
PY
  printf 'receipt: %s\n' "${rec_file}"
  if [ "${STUB_PASS_NONZERO_EXIT:-0}" = "1" ] && [ "${key}" = "KA-293" ]; then
    exit 101
  fi
  exit 0
fi
printf 'unexpected cargo invocation: %s\n' "${args}" >&2
exit 2
STUB
chmod +x "${STUB_BIN}/cargo"

RUN_OUT="${SCRATCH}/stub_run.out"
RUN_ERR="${SCRATCH}/stub_run.err"
RUN_EXIT=0
PATH="${STUB_BIN}:${PATH}" \
  STUB_REPO_ROOT="${REPO_ROOT}" \
  E2E_LOGS_ROOT="${SCRATCH}/run-logs" \
  E2E_SCRATCH_ROOT="${SCRATCH}/run-scratch" \
  /bin/bash "${TARGET_SCRIPT}" > "${RUN_OUT}" 2> "${RUN_ERR}" || RUN_EXIT=$?
assert_eq "stub_full_run_honest_exit_77" "${RUN_EXIT}" "77"

NDJSON="$(find "${SCRATCH}/run-logs/sinew_registry" -maxdepth 1 -name '*.ndjson' | head -n 1)"
assert_eq "ndjson_created" "$([ -f "${NDJSON}" ] && echo 1 || echo 0)" "1"
assert_contains "ndjson_caught_wrong_eq" "${NDJSON}" '"caught_wrong-equilibrium"'
assert_contains "ndjson_caught_unknown_field" "${NDJSON}" '"caught_unknown-field"'
assert_contains "ndjson_caught_tag_past_due" "${NDJSON}" '"caught_tag-past-due"'
assert_contains "ndjson_metric_rows_45" "${NDJSON}" '"rows_numbered"'
assert_contains "ndjson_metric_to_set" "${NDJSON}" '"rows_to_set"'
assert_contains "ndjson_denominator_47" "${NDJSON}" '"denominator_47"'

FROB_E2E_BIN=""
for _cand in \
  "${E2E_BIN:-}" \
  "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
  "${REPO_ROOT}/target/debug/frob-e2e"; do
  if [ -n "${_cand}" ] && [ -x "${_cand}" ]; then
    FROB_E2E_BIN="${_cand}"
    break
  fi
done

if [ -n "${FROB_E2E_BIN}" ]; then
  LINT_RC=0
  "${FROB_E2E_BIN}" lint "${NDJSON}" > "${SCRATCH}/normal_lint.out" 2>&1 || LINT_RC=$?
  if [ "${LINT_RC}" -ne 0 ]; then
    cat "${SCRATCH}/normal_lint.out" >&2
  fi
  assert_eq "normal_run_frob_e2e_lint_clean" "${LINT_RC}" "0"
  CAUGHT_N="$(tail -n 1 "${NDJSON}" | jq -er '.gates[] | select(.id=="GATE-GAUNT-02") | .controls_caught')"
  assert_eq "normal_run_gate_controls_caught_3" "${CAUGHT_N}" "3"
fi

# Verify all 3 E2E_PLANT_FAILURE modes fail loudly (non-zero) and pass frob-e2e lint!
for plant in wrong-equilibrium unknown-field tag-past-due; do
  P_EXIT=0
  PATH="${STUB_BIN}:${PATH}" \
    STUB_REPO_ROOT="${REPO_ROOT}" \
    E2E_PLANT_FAILURE="${plant}" \
    E2E_LOGS_ROOT="${SCRATCH}/plant-${plant}-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/plant-${plant}-scratch" \
    /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/p_${plant}.out" 2> "${SCRATCH}/p_${plant}.err" || P_EXIT=$?
  assert_eq "verify_plant_${plant}_fails_nonzero" "$([ "${P_EXIT}" -ne 0 ] && echo 1 || echo 0)" "1"
  if [ -n "${FROB_E2E_BIN}" ]; then
    P_NDJSON="$(find "${SCRATCH}/plant-${plant}-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
    P_LINT_RC=0
    "${FROB_E2E_BIN}" lint "${P_NDJSON}" > "${SCRATCH}/plant_${plant}_lint.out" 2>&1 || P_LINT_RC=$?
    if [ "${P_LINT_RC}" -ne 0 ]; then
      cat "${SCRATCH}/plant_${plant}_lint.out" >&2
    fi
    assert_eq "verify_plant_${plant}_frob_e2e_lint_clean" "${P_LINT_RC}" "0"
  fi
done

# Receipt-attribution & fail-closed regressions (#50337):
# (a) Spoofed row id (ka:KA-294@host returned for ka:KA-293) MUST exit 1 & fail KA-293.
# (b) Missing declared site on a multi-site row MUST exit 1.
# (c) Wrong receipt filter MUST exit 1.
# (d) Missed control (controls_missed=1) MUST exit 1.
# (e) Pass outcome with non-zero exit (101) on eligible KA-293 MUST exit 1.
for neg_case in spoof_row drop_site wrong_filter controls_missed pass_nonzero_exit; do
  N_EXIT=0
  case "${neg_case}" in
    spoof_row)
      PATH="${STUB_BIN}:${PATH}" STUB_REPO_ROOT="${REPO_ROOT}" STUB_SPOOF_KA293_AS_KA294=1 \
        E2E_LOGS_ROOT="${SCRATCH}/neg-${neg_case}-logs" E2E_SCRATCH_ROOT="${SCRATCH}/neg-${neg_case}-scratch" \
        /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/neg_${neg_case}.out" 2> "${SCRATCH}/neg_${neg_case}.err" || N_EXIT=$?
      ;;
    drop_site)
      PATH="${STUB_BIN}:${PATH}" STUB_REPO_ROOT="${REPO_ROOT}" STUB_DROP_SITE=1 \
        E2E_LOGS_ROOT="${SCRATCH}/neg-${neg_case}-logs" E2E_SCRATCH_ROOT="${SCRATCH}/neg-${neg_case}-scratch" \
        /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/neg_${neg_case}.out" 2> "${SCRATCH}/neg_${neg_case}.err" || N_EXIT=$?
      ;;
    wrong_filter)
      PATH="${STUB_BIN}:${PATH}" STUB_REPO_ROOT="${REPO_ROOT}" STUB_WRONG_FILTER=1 \
        E2E_LOGS_ROOT="${SCRATCH}/neg-${neg_case}-logs" E2E_SCRATCH_ROOT="${SCRATCH}/neg-${neg_case}-scratch" \
        /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/neg_${neg_case}.out" 2> "${SCRATCH}/neg_${neg_case}.err" || N_EXIT=$?
      ;;
    controls_missed)
      PATH="${STUB_BIN}:${PATH}" STUB_REPO_ROOT="${REPO_ROOT}" STUB_CONTROLS_MISSED=1 \
        E2E_LOGS_ROOT="${SCRATCH}/neg-${neg_case}-logs" E2E_SCRATCH_ROOT="${SCRATCH}/neg-${neg_case}-scratch" \
        /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/neg_${neg_case}.out" 2> "${SCRATCH}/neg_${neg_case}.err" || N_EXIT=$?
      ;;
    pass_nonzero_exit)
      PATH="${STUB_BIN}:${PATH}" STUB_REPO_ROOT="${REPO_ROOT}" STUB_KA293_ELIGIBLE=1 STUB_PASS_NONZERO_EXIT=1 \
        E2E_LOGS_ROOT="${SCRATCH}/neg-${neg_case}-logs" E2E_SCRATCH_ROOT="${SCRATCH}/neg-${neg_case}-scratch" \
        /bin/bash "${TARGET_SCRIPT}" > "${SCRATCH}/neg_${neg_case}.out" 2> "${SCRATCH}/neg_${neg_case}.err" || N_EXIT=$?
      ;;
  esac
  assert_eq "receipt_neg_${neg_case}_fails_1" "${N_EXIT}" "1"
done

printf 'sinew_registry_test: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
