#!/usr/bin/env bash
# e2e: bead=N35-CX milestone=M1 labels=spark,registry gates=GATE-GAUNT-01 seed=0 timeout_s=900 needs=cpu plants=drop-plant,unknown-gate,digit-changed,extra-same-as
#
# End-to-end verification of the Numerics counterexample registry (N35-CX,
# CX-364..CX-373, Appendix N.32, §35.3..§35.10, Round-4 Note #1 GATE-GAUNT-03 /
# GATE-KIN-05):
#
#   1. registry-tests    Run `cargo test -p frob-conformance --test counterexamples_numerics`
#                        covering all 5 named N35-CX unit tests and 10 CX bindings.
#   2. seed-and-join     Seed an isolated scratch copy twice (verifying D0 idempotency by
#                        digest), run PO-GAUNT-03 join and BD-025 validation, verify 10
#                        seeded controls (1 per CX-364..CX-373) and record bound/unbound/stale.
#   3. planted-defects   Verify all 4 declared registry plants on isolated scratch copies
#                        through `e2e_cmd --expect-exit 0,101` + `_plant_output_proves_catch`:
#                        drop-plant, unknown-gate, digit-changed, extra-same-as.
#   4. summary           Confirm live counterexamples.toml, allocations.toml, and
#                        controls.toml are untouched, emit counts/digests, and record
#                        evidence (Known answer / Tested / D0).
#
# Calls no `frob` verb. Never mutates the live checkout. Bash 3.2 (macOS) and Linux
# compatible. Never deletes files or directories (AGENTS.md Rule 6).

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

e2e_init "registry_n35_cx" "N35-CX" ${INIT_ARGS[@]+"${INIT_ARGS[@]}"}
e2e_gate "GATE-GAUNT-01"
export FROB_TEST_SEED="${E2E_SEED}"
export CARGO_PROFILE_DEV_DEBUG="${CARGO_PROFILE_DEV_DEBUG:-0}"
export CARGO_PROFILE_TEST_DEBUG="${CARGO_PROFILE_TEST_DEBUG:-0}"
export CARGO_BUILD_BUILD_DIR="${CARGO_BUILD_BUILD_DIR:-$(frob_target_dir registry-n35-cx-build)}"

CARGO_CONF=(cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)

CX_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/counterexamples.toml"
ALLOC_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/allocations.toml"
CONTROLS_LIVE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/controls.toml"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bead=N35-CX seed=%s gates=GATE-GAUNT-01 plants=drop-plant,unknown-gate,digit-changed,extra-same-as\n' "${E2E_SEED}"
  printf '[dry-run] step 1 (registry-tests): %s --test counterexamples_numerics\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 2 (seed-and-join): %s --test counterexamples_numerics -- --ignored --exact --nocapture e2e_n35_cx_verify_and_seed\n' "${CARGO_CONF[*]}"
  printf '[dry-run] step 3 (planted-defects): drop-plant, unknown-gate, digit-changed, extra-same-as\n'
  printf '[dry-run] step 4 (summary): verify live registries untouched and emit counts/digests\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$(frob_target_dir registry-n35-cx)}"

# Early-exit `--verify-plants` arms (run before Step 1 emits passing asserts so
# `frob-e2e lint` stays 0 and every failing assert carries the active plant name).
_run_plant_arm() {
  local _pname="$1" _preason="$2" _prow="$3"
  e2e_step "plant-${_pname}" "Verify registry plant ${_pname} is rejected on isolated scratch copy (GATE-GAUNT-01)"
  _in_workspace e2e_cmd --name "${_pname}:registry_check" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N35_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test counterexamples_numerics -- --ignored --exact --nocapture e2e_n35_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/plant_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if [ "${E2E_LAST_EXIT}" = "0" ]; then
    # Plant survived: emit an unrelated non-plant assert failure and exit 2 so
    # run-all.sh --verify-plants never mistakes a survived plant for a catch.
    _e2e_emit_assert "harness_plant_survived" check fail \
      --gate "GATE-GAUNT-01" --observed "exit=0" --expected "exit=101"
    exit 2
  fi
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n35_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    _e2e_emit_assert "${_pname}_caught_expected_defect" negative-control pass \
      --caught true --gate "GATE-GAUNT-01" \
      --observed "exit=101:${_preason}:${_prow}" --expected "exit=101:${_preason}:${_prow}"
    _e2e_emit_assert "${_pname} at N35-CX rejected" check fail \
      --gate "GATE-GAUNT-01" --observed "rejected:${_preason}:${_prow}" --expected "clean-registry"
    exit 1
  fi
  _e2e_emit_assert "harness_driver_execution_error" check fail \
    --gate "GATE-GAUNT-01" --observed "exit=${E2E_LAST_EXIT}" --expected "exit=101:${_preason}:${_prow}"
  exit 2
}

if e2e_plant "drop-plant"; then
  _run_plant_arm "drop-plant" "drop-plant" "CX-364"
fi
if e2e_plant "unknown-gate"; then
  _run_plant_arm "unknown-gate" "GATE-SPARK-99" "CX-364"
fi
if e2e_plant "digit-changed"; then
  _run_plant_arm "digit-changed" "0.9969%" "CX-365"
fi
if e2e_plant "extra-same-as"; then
  _run_plant_arm "extra-same-as" "extra-same-as" "CX-371"
fi

CX_BEFORE="$(_file_digest "${CX_LIVE}")"
ALLOC_BEFORE="$(_file_digest "${ALLOC_LIVE}")"
CONTROLS_BEFORE="$(_file_digest "${CONTROLS_LIVE}")"

# ---------------------------------------------------------------------------
# Step 1: Run all 5 N35-CX unit tests
# ---------------------------------------------------------------------------
e2e_step "registry-tests" "Run N35-CX unit test suite (CX-364..CX-373)"
_in_workspace e2e_cmd --name "counterexamples_numerics" -- \
  "${CARGO_CONF[@]}" --test counterexamples_numerics -- --nocapture
e2e_assert_eq "counterexamples_numerics_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 2: Seed and join twice on isolated scratch copy (D0 digest idempotency)
# ---------------------------------------------------------------------------
e2e_step "seed-and-join" "Seed scratch registry twice and verify join and digest idempotency"
_in_workspace e2e_cmd --name "e2e_n35_cx_verify_and_seed" -- \
  "${CARGO_CONF[@]}" --test counterexamples_numerics -- --ignored --exact --nocapture e2e_n35_cx_verify_and_seed
e2e_assert_eq "seed_and_join_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-01"

SEED_OUT="${E2E_WORK_DIR}/seed.combined.out"
_combined_output_file "${SEED_OUT}"
METRICS_LINE="$(grep -m1 '^N35_CX_METRICS ' "${SEED_OUT}" || true)"
DIGESTS_LINE="$(grep -m1 '^N35_CX_DIGESTS ' "${SEED_OUT}" || true)"

ENTRIES_N="$(_kv_field "${METRICS_LINE}" entries || printf '0')"
SEEDED_N="$(_kv_field "${METRICS_LINE}" controls_seeded || printf '0')"
BOUND_N="$(_kv_field "${METRICS_LINE}" bound || printf '0')"
UNBOUND_N="$(_kv_field "${METRICS_LINE}" unbound || printf '0')"
STALE_N="$(_kv_field "${METRICS_LINE}" stale || printf '0')"
CAT_DIGEST="$(_kv_field "${DIGESTS_LINE}" catalogue || printf 'missing')"
CTRL_D1="$(_kv_field "${DIGESTS_LINE}" controls_pass1 || printf 'missing1')"
CTRL_D2="$(_kv_field "${DIGESTS_LINE}" controls_pass2 || printf 'missing2')"

e2e_metric "entries" "${ENTRIES_N}" "rows" "==" "10"
e2e_metric "controls_seeded" "${SEEDED_N}" "controls" "==" "10"
e2e_metric "bound" "${BOUND_N}" "rows" --observe
e2e_metric "unbound" "${UNBOUND_N}" "rows" --observe
e2e_metric "stale" "${STALE_N}" "controls" --observe
e2e_assert_eq "bound_plus_unbound_10" "$((BOUND_N + UNBOUND_N))" "10" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_second_seed_idempotent" "${CTRL_D1}" "${CTRL_D2}" --gate "GATE-GAUNT-01"
e2e_assert_eq "catalogue_digest_recorded" "$([ "${#CAT_DIGEST}" -eq 64 ] && printf 1 || printf 0)" "1" --gate "GATE-GAUNT-01"

# ---------------------------------------------------------------------------
# Step 3: Verify all 4 planted registry defects are caught fail-closed
# ---------------------------------------------------------------------------
e2e_step "planted-defects" "Verify drop-plant, unknown-gate, digit-changed, and extra-same-as fail closed"
PLANTS_CAUGHT=0
PLANTS_FAILED=0

_verify_inline_plant() {
  local _pname="$1" _preason="$2" _prow="$3"
  _in_workspace e2e_cmd --name "neg_${_pname}" --expect-exit "0,101" -- \
    env FROB_TEST_SEED="${E2E_SEED}" FROB_N35_CX_PLANT="${_pname}" \
    "${CARGO_CONF[@]}" --test counterexamples_numerics -- --ignored --exact --nocapture e2e_n35_cx_verify_and_seed
  local _out_file="${E2E_WORK_DIR}/neg_${_pname}.combined.out"
  _combined_output_file "${_out_file}"
  if _plant_output_proves_catch "${E2E_LAST_EXIT}" "e2e_n35_cx_verify_and_seed" "${_preason}" "${_prow}" "${_out_file}"; then
    PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
    _e2e_emit_assert "caught_${_pname}" negative-control pass \
      --caught true --gate "GATE-GAUNT-01" \
      --observed "exit=101:${_preason}:${_prow}" --expected "exit=101:${_preason}:${_prow}"
  else
    PLANTS_FAILED=$((PLANTS_FAILED + 1))
    _e2e_emit_assert "caught_${_pname}" negative-control fail \
      --caught false --gate "GATE-GAUNT-01" \
      --observed "exit=${E2E_LAST_EXIT}" --expected "exit=101:${_preason}:${_prow}"
  fi
}

_verify_inline_plant "drop-plant" "drop-plant" "CX-364"
_verify_inline_plant "unknown-gate" "GATE-SPARK-99" "CX-364"
_verify_inline_plant "digit-changed" "0.9969%" "CX-365"
_verify_inline_plant "extra-same-as" "extra-same-as" "CX-371"

e2e_metric "registry_plants_caught" "${PLANTS_CAUGHT}" "plants" "==" "4"

# ---------------------------------------------------------------------------
# Step 4: Verify committed registries untouched and write evidence summary
# ---------------------------------------------------------------------------
e2e_step "summary" "Confirm live registries untouched and record N35-CX evidence"
e2e_assert_digest_eq "counterexamples_live_untouched" "${CX_BEFORE}" "$(_file_digest "${CX_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "allocations_live_untouched" "${ALLOC_BEFORE}" "$(_file_digest "${ALLOC_LIVE}")" --gate "GATE-GAUNT-01"
e2e_assert_digest_eq "controls_live_untouched" "${CONTROLS_BEFORE}" "$(_file_digest "${CONTROLS_LIVE}")" --gate "GATE-GAUNT-01"

python3 -B - "${E2E_WORK_DIR}/n35_cx_evidence.json" "${ENTRIES_N}" "${SEEDED_N}" "${BOUND_N}" "${UNBOUND_N}" "${STALE_N}" "${PLANTS_CAUGHT}" "${CAT_DIGEST}" "${CTRL_D1}" <<'PY'
import json, pathlib, sys
out, entries, seeded, bound, unbound, stale, caught, cat_d, ctrl_d = sys.argv[1:]
pathlib.Path(out).write_text(json.dumps({
    "bead": "N35-CX",
    "claim": "Known answer",
    "class": "Tested",
    "determinism": "D0",
    "entries": int(entries),
    "controls_seeded": int(seeded),
    "bound": int(bound),
    "unbound": int(unbound),
    "stale": int(stale),
    "registry_plants_caught": int(caught),
    "catalogue_blake3": cat_d,
    "controls_scratch_blake3": ctrl_d,
}, indent=2, sort_keys=True) + "\n", encoding="utf-8")
PY
e2e_assert_file "n35_cx_evidence_json" "${E2E_WORK_DIR}/n35_cx_evidence.json" --gate "GATE-GAUNT-01"

if [ "${PLANTS_FAILED}" -gt 0 ]; then
  exit 1
fi
