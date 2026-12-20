#!/usr/bin/env bash
# e2e: bead=N22-CX milestone=M1 labels=reflex,registry,frob-conformance gates=GATE-GAUNT-01,GATE-REFLEX-03,GATE-REFLEX-05,GATE-REFLEX-06,GATE-REFLEX-07,GATE-REFLEX-08,GATE-REFLEX-10,GATE-REFLEX-11,GATE-GAIT-01,GATE-GAIT-02,GATE-GAIT-04,GATE-GAIT-05,GATE-SHIELD-01,GATE-SHIELD-02,GATE-SHIELD-03,GATE-SHIELD-04,GATE-SHIELD-06,GATE-SHIELD-07 seed=0 timeout_s=900 needs=cpu plants=drop-plant,missing-bead,later-same-as,unknown-gate,unallocated-number,missed-history
#
# End-to-end verification of the Reflex counterexample registry (N22-CX, CX-234..CX-245
# and issued late block CX-513..CX-521 with slugs reflex-lift-resid..reflex-delay-kappa,
# 21 negative controls across 17 Reflex/Gait/Shield gates plus GATE-GAUNT-01):
#
#   1. unit-tests       Run `cargo test -p frob-conformance --test cx_reflex`
#                       covering every named N22-CX host arithmetic test, all 21 CX
#                       bindings, allocation validation, CX-243 fixture 16, CX-012
#                       linkage, and scratch negative controls.
#   2. seed-and-join    Stage an isolated scratch copy of the registry tree (never mutating
#                       the live checkout), run `seed_controls -- --ignored --exact seed`
#                       twice asserting byte-identical `controls.toml` digest, run
#                       `seed_join`, and run `e2e_n22_cx_verify_and_seed` to inspect
#                       `registry/control_history.ndjson` and report caught/missed/
#                       never_run/pending controls (failing if any control is `missed`).
#   3. planted-defects  Verify all six declared registry/history plants on isolated scratch
#                       copies with authentic libtest failure + specific row & rejection
#                       diagnostic: drop-plant, missing-bead, later-same-as, unknown-gate,
#                       unallocated-number, and missed-history.
#   4. summary          Confirm live checkout counterexamples.toml, allocations.toml, and
#                       controls.toml are untouched, emit caught/missed/never_run/pending
#                       metrics and touched gates, and write summary evidence JSON.
#
# Calls only cargo targets of its dependencies (no `frob` command).
# Never mutates the live checkout or records gate verdicts (STD-E2E).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

_in_workspace() {
  local work_dir="$PWD" status=0
  cd "${E2E_REPO_ROOT}" || return
  "$@" || status=$?
  cd "${work_dir}" || return
  return "${status}"
}

_file_digest() {
  python3 -B - "$1" <<'PY'
import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())
PY
}

_kv_field() {
  local line="$1" key="$2"
  local tok
  for tok in ${line}; do
    case "${tok}" in
      "${key}="*)
        printf '%s' "${tok#*=}"
        return 0
        ;;
    esac
  done
  return 1
}

_combined_output_file() {
  local dest="$1"
  : > "${dest}"
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}" >> "${dest}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}" >> "${dest}"
  fi
}

_plant_output_proves_catch() {
  local exit_code="$1" driver_fn="$2" expected_reason="$3" expected_row="$4" out_file="$5"
  [ "${exit_code}" = "101" ] || return 1
  [ -f "${out_file}" ] || return 1
  grep -Fq "test ${driver_fn} ... FAILED" "${out_file}" || return 1
  grep -Fq "${expected_reason}" "${out_file}" || return 1
  grep -Fq "${expected_row}" "${out_file}" || return 1
  return 0
}

_stage_seed_scratch() {
  local src="$1" dst="$2"
  python3 -B - "${src}" "${dst}" <<'PY'
import pathlib, shutil, sys

src = pathlib.Path(sys.argv[1])
dst = pathlib.Path(sys.argv[2])
dst.mkdir(parents=True, exist_ok=True)

files = [
    "franken-stack.lock",
    "Cargo.toml",
    "registries/gates.toml",
    "registries/risks.toml",
    "registries/decisions.toml",
    "registries/refusals.toml",
    "registries/invariants.toml",
    "crates/frob-conformance/registry/allocations.toml",
    "crates/frob-conformance/registry/counterexamples.toml",
    "crates/frob-conformance/registry/known_answers.toml",
    "crates/frob-conformance/registry/controls.toml",
    "crates/frob-conformance/registry/rule_gates.toml",
    "crates/frob-conformance/registry/seed_map.toml",
    "crates/frob-conformance/registry/seed_findings.toml",
    "crates/frob-conformance/registry/relations.toml",
    "crates/frob-conformance/registry/pilots.toml",
    "crates/frob-conformance/registry/certifiers.toml",
    "crates/frob-conformance/registry/safety.toml",
    "crates/frob-conformance/registry/constructions.toml",
    "crates/frob-conformance/registry/bets.toml",
    "crates/frob-conformance/registry/obligations.toml",
    "crates/frob-conformance/registry/carried_v02.toml",
    "crates/frob-conformance/registry/control_history.ndjson",
    "crates/frob-conformance/registry/control_reviews.toml",
]
for rel in files:
    s = src / rel
    if s.is_file():
        d = dst / rel
        d.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(s, d)

for rel_dir in ("docs", "receipts", "fixtures"):
    s = src / rel_dir
    d = dst / rel_dir
    if s.is_dir() and not d.exists():
        d.symlink_to(s)
PY
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then
  return 0
fi

INIT_ARGS=()
while [ "$#" -gt 0 ]; do
  case "$1" in
    --dry-run)
      export E2E_DRY_RUN=1
      shift
      ;;
    *)
      INIT_ARGS=("${INIT_ARGS[@]}" "$1")
      shift
      ;;
  esac
done

e2e_init "reflex_negative_controls" "N22-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
for _g in \
  "GATE-GAUNT-01" \
  "GATE-REFLEX-03" \
  "GATE-REFLEX-05" \
  "GATE-REFLEX-06" \
  "GATE-REFLEX-07" \
  "GATE-REFLEX-08" \
  "GATE-REFLEX-10" \
  "GATE-REFLEX-11" \
  "GATE-GAIT-01" \
  "GATE-GAIT-02" \
  "GATE-GAIT-04" \
  "GATE-GAIT-05" \
  "GATE-SHIELD-01" \
  "GATE-SHIELD-02" \
  "GATE-SHIELD-03" \
  "GATE-SHIELD-04" \
  "GATE-SHIELD-06" \
  "GATE-SHIELD-07"; do
  e2e_gate "${_g}"
done
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N22-CX seed=%s gates=GATE-GAUNT-01,GATE-REFLEX-03..11,GATE-GAIT-01..05,GATE-SHIELD-01..07\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test cx_reflex\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): seed_controls -- --ignored --exact seed (x2 on scratch), seed_join, and e2e_n22_cx_verify_and_seed\n'
  printf '[dry-run] step 3 (planted-defects): drop-plant, missing-bead, later-same-as, unknown-gate, unallocated-number, missed-history\n'
  printf '[dry-run] step 4 (summary): verify live registries unchanged and emit caught/missed/never_run/pending metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir reflex-negative-controls)}"

# Early-exit `--verify-plants` arms (precede Step 1 so `frob-e2e lint` stays 0 and every
# failed assert's name carries the active plant name; fails closed with exit 2 on launch/
# build/unrelated errors so missing cargo or compile failures never count as caught).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify Reflex registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N22_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture e2e_n22_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n22_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-REFLEX-03" "PlantMissing" "CX-234"; fi
if e2e_plant "missing-bead"; then _run_plant_arm "missing-bead" "GATE-REFLEX-05" "plant-missing-bead" "CX-235"; fi
if e2e_plant "later-same-as"; then _run_plant_arm "later-same-as" "GATE-GAUNT-01" "SameAsInvalid" "CX-234"; fi
if e2e_plant "unknown-gate"; then _run_plant_arm "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-SHIELD-999"; fi
if e2e_plant "unallocated-number"; then _run_plant_arm "unallocated-number" "GATE-GAUNT-01" "UnallocatedNumber" "CX-999"; fi
if e2e_plant "missed-history"; then _run_plant_arm "missed-history" "GATE-REFLEX-03" "control-missed" "CX-234"; fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: unit-tests — run all named N22-CX host arithmetic & registry tests
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance cx_reflex unit tests (CX-234..CX-245, CX-513..CX-521)"
_in_workspace e2e_cmd --name "cx_reflex_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_reflex -- --nocapture
e2e_assert_eq "cx_reflex_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: seed-and-join — run seed_controls twice on scratch, verify digest & join
# ---------------------------------------------------------------------------
e2e_step "seed-and-join" "Run N38b-05 seeding twice on isolated scratch, verify digest idempotency, run seed_join, and inspect control_history.ndjson"
_seed_scratch="${E2E_WORK_DIR}/seed_scratch"
_stage_seed_scratch "${E2E_REPO_ROOT}" "${_seed_scratch}"
_scratch_controls="${_seed_scratch}/crates/frob-conformance/registry/controls.toml"

_in_workspace e2e_cmd --name "seed_controls_pass1" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_controls_pass1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
_seed_ctrl_sha1="$(_file_digest "${_scratch_controls}")"

_in_workspace e2e_cmd --name "seed_controls_pass2" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_controls -- --ignored --exact --nocapture seed
e2e_assert_eq "seed_controls_pass2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"
_seed_ctrl_sha2="$(_file_digest "${_scratch_controls}")"

e2e_assert_digest_eq "seed_controls_second_pass_noop" "${_seed_ctrl_sha1}" "${_seed_ctrl_sha2}" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "seed_join_scratch" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" FROB_SEED_ROOT="${_seed_scratch}" \
  "${CARGO_CONF[@]}" --test seed_join -- --nocapture
e2e_assert_eq "seed_join_scratch_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_in_workspace e2e_cmd --name "n22_cx_verify_and_seed" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture e2e_n22_cx_verify_and_seed
e2e_assert_eq "n22_cx_verify_and_seed_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_seed_out="${E2E_WORK_DIR}/n22_cx_seed.out"
cp "${E2E_LAST_STDOUT}" "${_seed_out}"

_ctrl1_blake3=""
_ctrl2_blake3=""
_cx_blake3=""
_caught_count=0
_missed_count=0
_never_run_count=0
_pending_count=0
_gates_touched=""
while IFS= read -r _line; do
  case "${_line}" in
    *"REFLEX_CX_CONTROL "*)
      _line="REFLEX_CX_CONTROL ${_line#*REFLEX_CX_CONTROL }"
      printf 'control: %s\n' "${_line#REFLEX_CX_CONTROL }"
      ;;
    *"REFLEX_CX_SUMMARY "*)
      _line="REFLEX_CX_SUMMARY ${_line#*REFLEX_CX_SUMMARY }"
      _cx_blake3="$(_kv_field "${_line}" "cx_blake3" || true)"
      _ctrl1_blake3="$(_kv_field "${_line}" "ctrl1_blake3" || true)"
      _ctrl2_blake3="$(_kv_field "${_line}" "ctrl2_blake3" || true)"
      _caught_count="$(_kv_field "${_line}" "caught" || printf '0')"
      _missed_count="$(_kv_field "${_line}" "missed" || printf '0')"
      _never_run_count="$(_kv_field "${_line}" "never_run" || printf '0')"
      _pending_count="$(_kv_field "${_line}" "pending" || printf '0')"
      _gates_touched="$(_kv_field "${_line}" "gates" || true)"
      ;;
  esac
done < "${_seed_out}"

e2e_assert_digest_eq "scratch_controls_blake3_noop" "${_ctrl1_blake3}" "${_ctrl2_blake3}" --gate "GATE-GAUNT-01"
e2e_assert_eq "no_missed_reflex_controls" "${_missed_count}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: planted-defects — confirm all six negative controls are rejected
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify all six N22-CX scratch plants fail with expected diagnostics"
_verify_inline_plant() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  _in_workspace e2e_cmd --name "inline_plant_${_pname}" --expect-exit "101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N22_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cx_reflex -- --ignored --exact --nocapture e2e_n22_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/inline_plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n22_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "inline_plant_${_pname}_caught" "caught" "caught" --gate "${_pgate}"
  else
    e2e_assert_eq "inline_plant_${_pname}_caught" "missed_or_error(exit=${E2E_LAST_EXIT})" "caught" --gate "${_pgate}"
  fi
}

_verify_inline_plant "drop-plant" "GATE-REFLEX-03" "PlantMissing" "CX-234"
_verify_inline_plant "missing-bead" "GATE-REFLEX-05" "plant-missing-bead" "CX-235"
_verify_inline_plant "later-same-as" "GATE-GAUNT-01" "SameAsInvalid" "CX-234"
_verify_inline_plant "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-SHIELD-999"
_verify_inline_plant "unallocated-number" "GATE-GAUNT-01" "UnallocatedNumber" "CX-999"
_verify_inline_plant "missed-history" "GATE-REFLEX-03" "control-missed" "CX-234"

# ---------------------------------------------------------------------------
# Step 4: summary — assert live registries untouched and emit summary artifact
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout untouched and write N22-CX summary artifact"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"

e2e_assert_digest_eq "live_counterexamples_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "live_allocations_unchanged" "${_alloc_digest_start}" "${_alloc_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "live_controls_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

_summary_json="${E2E_WORK_DIR}/n22_cx_summary.json"
python3 -B - "${_summary_json}" "${_cx_blake3}" "${_ctrl1_blake3}" "${_ctrl2_blake3}" "${_caught_count}" "${_missed_count}" "${_never_run_count}" "${_pending_count}" "${_gates_touched}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
payload = {
    "bead": "N22-CX",
    "entries": 21,
    "plants": 21,
    "cx_blake3": sys.argv[2],
    "controls_pass1_blake3": sys.argv[3],
    "controls_pass2_blake3": sys.argv[4],
    "caught": int(sys.argv[5]),
    "missed": int(sys.argv[6]),
    "never_run": int(sys.argv[7]),
    "pending": int(sys.argv[8]),
    "gates": [g for g in sys.argv[9].split(",") if g],
}
out_path.write_text(json.dumps(payload, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY

e2e_metric "entries" "21" "count"
e2e_metric "plants" "21" "count"
e2e_metric "caught" "${_caught_count}" "count"
e2e_metric "missed" "${_missed_count}" "count"
e2e_metric "never_run" "${_never_run_count}" "count"
e2e_metric "pending" "${_pending_count}" "count"
e2e_assert_file "n22_cx_summary" "${_summary_json}" --gate "GATE-GAUNT-01"
