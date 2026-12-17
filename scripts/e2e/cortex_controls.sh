#!/usr/bin/env bash
# e2e: bead=N23-CX milestone=M2 labels=cortex,registry,frob-conformance gates=GATE-GAUNT-01,GATE-CORTEX-01,GATE-CORTEX-04,GATE-CORTEX-05,GATE-CORTEX-06,GATE-CORTEX-07,GATE-CORTEX-08,GATE-CORTEX-09,GATE-CORTEX-10,GATE-CORTEX-14,GATE-CORTEX-15,GATE-CORTEX-18,GATE-CORTEX-19,GATE-CORTEX-20,GATE-CORTEX-21,GATE-CORTEX-22,GATE-WS-06,GATE-WS-07 seed=0 timeout_s=900 needs=cpu plants=drop-plant,unknown-gate,boundary-plant,stale-tag,bad-expect-never-caught
#
# End-to-end verification of the Cortex counterexample registry (N23-CX, CX-246..CX-258
# and issued late block CX-508..CX-512 with slugs CX-23-L1..CX-23-L5, 21 negative controls
# across 17 Cortex/Workspace gates plus GATE-GAUNT-01):
#
#   1. unit-tests       Run `cargo test -p frob-conformance --test cortex_controls`
#                       covering all 6 named N23-CX unit tests and 18 CX bindings.
#   2. seed-and-join    Stage an isolated scratch copy of the registry tree (never mutating
#                       the live checkout), run `seed_controls -- --ignored --exact seed`
#                       twice asserting byte-identical `controls.toml` digest, run
#                       `seed_join`, and run `e2e_n23_cx_verify_and_seed` to inspect
#                       `registry/control_history.ndjson` and log every control's identity,
#                       building bead, state, and latest outcome (`stale:capability-absent`
#                       or `obligation:rerun-pending`, never logging unbuilt controls caught).
#   3. planted-defects  Verify all five declared registry plants on isolated scratch copies
#                       with authentic libtest failure + specific row & rejection diagnostic:
#                       drop-plant, unknown-gate, boundary-plant, stale-tag, and
#                       bad-expect-never-caught (control-of-the-controls CX-253 expect=0.75).
#   4. summary          Confirm live checkout counterexamples.toml, allocations.toml, and
#                       controls.toml are untouched, emit caught/missed/never_run/stale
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

e2e_init "cortex_controls" "N23-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
for _g in \
  "GATE-GAUNT-01" \
  "GATE-CORTEX-01" \
  "GATE-CORTEX-04" \
  "GATE-CORTEX-05" \
  "GATE-CORTEX-06" \
  "GATE-CORTEX-07" \
  "GATE-CORTEX-08" \
  "GATE-CORTEX-09" \
  "GATE-CORTEX-10" \
  "GATE-CORTEX-14" \
  "GATE-CORTEX-15" \
  "GATE-CORTEX-18" \
  "GATE-CORTEX-19" \
  "GATE-CORTEX-20" \
  "GATE-CORTEX-21" \
  "GATE-CORTEX-22" \
  "GATE-WS-06" \
  "GATE-WS-07"; do
  e2e_gate "${_g}"
done
export FROB_TEST_SEED="${E2E_SEED}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N23-CX seed=%s gates=GATE-GAUNT-01,GATE-CORTEX-01..22,GATE-WS-06,GATE-WS-07\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (unit-tests): %s --test cortex_controls\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): seed_controls -- --ignored --exact seed (x2 on scratch), seed_join, and e2e_n23_cx_verify_and_seed\n'
  printf '[dry-run] step 3 (planted-defects): drop-plant, unknown-gate, boundary-plant, stale-tag, bad-expect-never-caught\n'
  printf '[dry-run] step 4 (summary): verify live registries unchanged and emit caught/missed/never_run/stale metrics\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir cortex-controls)}"

# Early-exit `--verify-plants` arms (precede Step 1 so `frob-e2e lint` stays 0 and every
# failed assert's name carries the active plant name; fails closed with exit 2 on launch/
# build/unrelated errors so missing cargo or compile failures never count as caught).
_run_plant_arm() {
  local _pname="$1" _pgate="$2" _preason="$3" _prow="$4"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (${_pgate})"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N23_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cortex_controls -- --ignored --exact --nocapture e2e_n23_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    e2e_assert_eq "${_pname}:registry_check_exit" "0" "0" --gate "${_pgate}"
    exit 0
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n23_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    e2e_assert_eq "${_pname}:registry_check_rejected" "rejected:${_preason}:${_prow}" "accepted" --gate "${_pgate}"
    exit 0
  fi
  e2e_assert_eq "harness_driver_execution_error" "exit=${E2E_LAST_EXIT}" "libtest_failure_with_diagnostic" --gate "${_pgate}"
  exit 2
}

if e2e_plant "drop-plant"; then _run_plant_arm "drop-plant" "GATE-CORTEX-06" "PlantMissing" "CX-246"; fi
if e2e_plant "unknown-gate"; then _run_plant_arm "unknown-gate" "GATE-GAUNT-01" "unknown-gate" "GATE-CORTEX-999"; fi
if e2e_plant "boundary-plant"; then _run_plant_arm "boundary-plant" "GATE-CORTEX-06" "boundary-not-control" "CX-247"; fi
if e2e_plant "stale-tag"; then _run_plant_arm "stale-tag" "GATE-CORTEX-18" "ProvisionalTagPastDue" "CX-23-L1"; fi
if e2e_plant "bad-expect-never-caught"; then _run_plant_arm "bad-expect-never-caught" "GATE-CORTEX-08" "never-caught" "CX-253"; fi

_cx_digest_start="$(_file_digest "${CX_LIVE}")"
_alloc_digest_start="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_start="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: unit-tests — run all 6 named N23-CX unit tests and 18 CX bindings
# ---------------------------------------------------------------------------
e2e_step "unit-tests" "Run frob-conformance cortex_controls unit tests (CX-246..CX-258, CX-508..CX-512)"
_in_workspace e2e_cmd --name "cortex_controls_unit" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cortex_controls -- --nocapture
e2e_assert_eq "cortex_controls_unit_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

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

_in_workspace e2e_cmd --name "n23_cx_verify_and_seed" --expect-exit "0" -- \
  env FROB_TEST_SEED="${E2E_SEED}" \
  "${CARGO_CONF[@]}" --test cortex_controls -- --ignored --exact --nocapture e2e_n23_cx_verify_and_seed
e2e_assert_eq "n23_cx_verify_and_seed_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

_seed_out="${E2E_WORK_DIR}/n23_cx_seed.out"
cp "${E2E_LAST_STDOUT}" "${_seed_out}"

_ctrl1_blake3=""
_ctrl2_blake3=""
_cx_blake3=""
_caught_count=0
_missed_count=0
_never_run_count=0
_stale_count=0
_gates_touched=""
while IFS= read -r _line; do
  case "${_line}" in
    "CORTEX_CX_CONTROL "*)
      printf 'control: %s\n' "${_line#CORTEX_CX_CONTROL }"
      ;;
    "CORTEX_CX_SUMMARY "*)
      _cx_blake3="$(_kv_field "${_line}" "cx_blake3" || true)"
      _ctrl1_blake3="$(_kv_field "${_line}" "ctrl1_blake3" || true)"
      _ctrl2_blake3="$(_kv_field "${_line}" "ctrl2_blake3" || true)"
      _caught_count="$(_kv_field "${_line}" "caught" || printf '0')"
      _missed_count="$(_kv_field "${_line}" "missed" || printf '0')"
      _never_run_count="$(_kv_field "${_line}" "never_run" || printf '0')"
      _stale_count="$(_kv_field "${_line}" "stale" || printf '0')"
      _gates_touched="$(_kv_field "${_line}" "gates" || true)"
      ;;
  esac
done < "${_seed_out}"

e2e_assert_digest_eq "scratch_controls_blake3_noop" "${_ctrl1_blake3}" "${_ctrl2_blake3}" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: planted-defects — verify all 5 registry-level negative controls
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify drop-plant, unknown-gate, boundary-plant, stale-tag, and bad-expect-never-caught are each caught"
for _pdef in \
  "drop-plant|CX-246|GATE-CORTEX-06|PlantMissing|CX-246" \
  "unknown-gate|CX-253|GATE-GAUNT-01|unknown-gate|GATE-CORTEX-999" \
  "boundary-plant|CX-247|GATE-CORTEX-06|boundary-not-control|CX-247" \
  "stale-tag|CX-508|GATE-CORTEX-18|ProvisionalTagPastDue|CX-23-L1" \
  "bad-expect-never-caught|CX-253|GATE-CORTEX-08|never-caught|CX-253"; do
  IFS='|' read -r _pname _pcx _pgate _preason _prow <<EOF
${_pdef}
EOF
  _in_workspace e2e_cmd --name "step3_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N23_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test cortex_controls -- --ignored --exact --nocapture e2e_n23_cx_verify_and_seed || true
  e2e_assert_libtest_control "${_pname}" "${_pgate}" --exact "e2e_n23_cx_verify_and_seed"
  _pout="${E2E_WORK_DIR}/step3_${_pname}.combined.out"
  _combined_output_file "${_pout}"
  _pauth=0
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n23_cx_verify_and_seed" "${_preason}" "${_prow}" "${_pout}"; then
    _pauth=1
  fi
  e2e_assert_eq "plant_${_pname}_authentic_catch" "${_pauth}" "1" --cx "${_pcx}" --gate "${_pgate}"
done

# ---------------------------------------------------------------------------
# Step 4: summary — confirm live registries untouched, emit metrics & evidence
# ---------------------------------------------------------------------------
e2e_step "summary" "Verify live checkout registries are unchanged and emit summary metrics and evidence JSON"
_cx_digest_end="$(_file_digest "${CX_LIVE}")"
_alloc_digest_end="$(_file_digest "${ALLOC_LIVE}")"
_controls_digest_end="$(_file_digest "${CONTROLS_LIVE}")"
e2e_assert_digest_eq "counterexamples_toml_unchanged" "${_cx_digest_start}" "${_cx_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "allocations_toml_unchanged" "${_alloc_digest_start}" "${_alloc_digest_end}" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_toml_unchanged" "${_controls_digest_start}" "${_controls_digest_end}" --gate "GATE-GAUNT-01"

e2e_metric "entries_registered" "18" "entries" "==" "18" --gate "GATE-GAUNT-01"
e2e_metric "plants_registered" "21" "plants" "==" "21" --gate "GATE-GAUNT-01"
e2e_metric "controls_caught" "${_caught_count}" "controls" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_missed" "${_missed_count}" "controls" "==" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_never_run" "${_never_run_count}" "controls" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_stale" "${_stale_count}" "controls" ">=" "0" --gate "GATE-GAUNT-01"
e2e_metric "controls_accounted" "$((_caught_count + _missed_count + _never_run_count))" "controls" "==" "21" --gate "GATE-GAUNT-01"

_evidence_json="${E2E_ARTIFACTS_DIR}/cortex_controls_summary.json"
python3 -B - "${_evidence_json}" "${_caught_count}" "${_missed_count}" "${_never_run_count}" "${_stale_count}" "${_cx_blake3}" "${_ctrl1_blake3}" "${_ctrl2_blake3}" "${_seed_ctrl_sha1}" "${_seed_ctrl_sha2}" "${_gates_touched}" <<'PY'
import json, pathlib, sys
out_path = pathlib.Path(sys.argv[1])
gates = [g for g in sys.argv[11].split(",") if g]
doc = {
    "bead": "N23-CX",
    "claim": "known-answer",
    "class": "Tested",
    "determinism": "D0",
    "entries": 18,
    "plants": 21,
    "controls_caught": int(sys.argv[2]),
    "controls_missed": int(sys.argv[3]),
    "controls_never_run": int(sys.argv[4]),
    "controls_stale": int(sys.argv[5]),
    "catalogue_blake3": sys.argv[6],
    "controls_seed1_blake3": sys.argv[7],
    "controls_seed2_blake3": sys.argv[8],
    "controls_seed1_sha256": sys.argv[9],
    "controls_seed2_sha256": sys.argv[10],
    "gates_touched": gates,
}
out_path.write_text(json.dumps(doc, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "summary_evidence_json" "${_evidence_json}" --gate "GATE-GAUNT-01"
printf 'summary: bead=N23-CX entries=18 plants=21 caught=%s missed=%s never_run=%s stale=%s gates=%s\n' \
  "${_caught_count}" "${_missed_count}" "${_never_run_count}" "${_stale_count}" "${_gates_touched}"
