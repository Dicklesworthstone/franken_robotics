#!/usr/bin/env bash
# e2e: bead=N25e-13 milestone=M4 labels=augur,e2e,frob-conformance,frontier,m4,pilot,test seed=0 timeout_s=600 needs=cpu plants=incomplete-relaxation,tuned-controller
#
# End-to-end verification of the exact-rational utility-bracket pilot on the
# 576-pair synthetic ramp-and-carrier family (bead N25e-13, GATE-AUGUR-28 pilot reading):
#   1. Run `cargo test -p frob-conformance --test pilot_utility_bracket`.
#   2. Run `pilot_utility_bracket` twice into isolated scratch paths, asserting
#      zero complete-relaxation false stops, >0 incomplete-relaxation false stops,
#      worked-case falsification under incomplete relaxation, and D0 byte-identical
#      JSON + Markdown outputs. When an `e2e_plant` defect is active, run with the
#      corresponding planted mode (`--mode incomplete` or `--plant-tuned-controller`)
#      under `--assert-sound` and assert the real verifier rejects it.
#   3. Run both negative controls (`incomplete-relaxation` and `tuned-controller`)
#      through `e2e_expect_caught --gate GATE-AUGUR-28`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "augur_pilot_utility_bracket" "N25e-13" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] augur_pilot_utility_bracket.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25e-13-${E2E_RUN_ID}"
mkdir -p "${TARGET_BASE}"

e2e_gate "GATE-AUGUR-28"

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test pilot_utility_bracket`
# ---------------------------------------------------------------------------
e2e_step "pilot_unit_tests" "Run exact-rational utility-bracket pilot unit and metamorphic tests"

e2e_cmd --name "cargo_test_pilot_utility_bracket" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_utility_bracket
e2e_assert_eq "pilot_unit_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Run full 576-pair pilot + D0 determinism (and active plant branches)
# ---------------------------------------------------------------------------
e2e_step "pilot_family_run" "Solve all 576 pairs in exact rationals and assert bracket soundness + D0 identity"

ACTIVE_PLANT=""
OUT_JSON_1="${E2E_WORK_DIR}/pilot_utility_bracket_run1.json"
OUT_MD_1="${E2E_WORK_DIR}/utility_bracket_run1.md"

if e2e_plant "incomplete-relaxation"; then
  ACTIVE_PLANT="incomplete-relaxation"
  e2e_cmd --name "pilot_utility_bracket_run1" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
      --mode incomplete --assert-sound --out-json "${OUT_JSON_1}" --out-report "${OUT_MD_1}" --json
elif e2e_plant "tuned-controller"; then
  ACTIVE_PLANT="tuned-controller"
  e2e_cmd --name "pilot_utility_bracket_run1" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
      --mode complete --plant-tuned-controller --assert-sound --out-json "${OUT_JSON_1}" --out-report "${OUT_MD_1}" --json
else
  e2e_cmd --name "pilot_utility_bracket_run1" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
      --mode complete --assert-sound --out-json "${OUT_JSON_1}" --out-report "${OUT_MD_1}" --json
fi

if [ -n "${ACTIVE_PLANT}" ]; then
  FIRST_VIOL="$(e2e_get /first_violating_pair)"
  e2e_assert_eq "pilot_soundness_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0"
  e2e_assert_eq "pilot_first_violating_pair:${ACTIVE_PLANT}" "${FIRST_VIOL}" ""
else
  e2e_assert_eq "pilot_run1_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "pilot_ok" "/ok" "true"
  e2e_assert_json "pilot_pair_count" "/pair_count" "576"
  e2e_assert_json "pilot_false_stops_complete" "/false_stops_complete" "0"
  e2e_assert_json "pilot_upper_below_opt" "/upper_below_optimum_complete" "0"
  e2e_assert_json "pilot_lower_above_opt" "/lower_above_optimum" "0"
  e2e_assert_json "pilot_first_violating_pair_empty" "/first_violating_pair" ""
  e2e_assert_json "pilot_worked_complete_no_false_stop" "/worked_complete_false_stop_vs_060" "false"
  e2e_assert_json "pilot_worked_incomplete_false_stop" "/worked_incomplete_false_stop_vs_060" "true"
  e2e_assert_file "pilot_json_written" "${OUT_JSON_1}"
  e2e_assert_file "pilot_report_written" "${OUT_MD_1}"

  FALSE_COMP="$(e2e_get /false_stops_complete)"
  FALSE_INCOMP="$(e2e_get /false_stops_incomplete)"
  SOUND_STOPS="$(e2e_get /sound_stops_complete)"
  WK_USTAR="$(e2e_get /worked_u_star)"
  WK_L="$(e2e_get /worked_l)"
  WK_UC="$(e2e_get /worked_u_complete)"
  WK_UI="$(e2e_get /worked_u_incomplete)"
  FC_USTAR="$(e2e_get /force_cap_u_star)"
  FC_L="$(e2e_get /force_cap_l)"
  FC_UC="$(e2e_get /force_cap_u_complete)"
  FC_UI="$(e2e_get /force_cap_u_incomplete)"

  e2e_metric "false_stops_complete" "${FALSE_COMP}" "count" "==" "0" --gate "GATE-AUGUR-28"
  e2e_metric "false_stops_incomplete" "${FALSE_INCOMP}" "count" ">" "0" --gate "GATE-AUGUR-28"
  e2e_metric "sound_stops_complete" "${SOUND_STOPS}" "count" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pilot_pairs_solved" "576" "count" "==" "576" --gate "GATE-AUGUR-28"
  e2e_metric "pair:D14_S17:u_star" "${WK_USTAR}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D14_S17:l_utility" "${WK_L}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D14_S17:u_complete" "${WK_UC}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D14_S17:u_incomplete" "${WK_UI}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D21_S17:u_star" "${FC_USTAR}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D21_S17:l_utility" "${FC_L}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D21_S17:u_complete" "${FC_UC}" "utility" --observe --gate "GATE-AUGUR-28"
  e2e_metric "pair:D21_S17:u_incomplete" "${FC_UI}" "utility" --observe --gate "GATE-AUGUR-28"

  OUT_JSON_2="${E2E_WORK_DIR}/pilot_utility_bracket_run2.json"
  OUT_MD_2="${E2E_WORK_DIR}/utility_bracket_run2.md"
  e2e_cmd --name "pilot_utility_bracket_run2" -- \
    env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
      --mode complete --assert-sound --out-json "${OUT_JSON_2}" --out-report "${OUT_MD_2}" --json
  e2e_assert_eq "pilot_run2_exit" "${E2E_LAST_EXIT}" "0"

  J1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_1}")"
  J2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_2}")"
  M1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_1}")"
  M2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_2}")"
  e2e_assert_digest_eq "pilot_json_d0_identical" "${J1_SHA}" "${J2_SHA}"
  e2e_assert_digest_eq "pilot_report_d0_identical" "${M1_SHA}" "${M2_SHA}"
fi

# ---------------------------------------------------------------------------
# Step 3: Negative controls for GATE-AUGUR-28 (incomplete relaxation & tuned controller)
# ---------------------------------------------------------------------------
e2e_step "pilot_negative_controls" "Assert incomplete relaxation and tuned controller controls are caught"

e2e_expect_caught "incomplete_relaxation_false_stop" --gate "GATE-AUGUR-28" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
    --mode incomplete --assert-sound --json
e2e_assert_eq "incomplete_control_exit" "${E2E_LAST_EXIT}" "3"

e2e_expect_caught "tuned_controller_rejected" --gate "GATE-AUGUR-28" -- \
  env "CARGO_TARGET_DIR=${TARGET_BASE}/conformance" "CARGO_BUILD_BUILD_DIR=${TARGET_BASE}/conformance" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilot_utility_bracket -- \
    --mode complete --plant-tuned-controller --assert-sound --json
e2e_assert_eq "tuned_control_exit" "${E2E_LAST_EXIT}" "3"

e2e_metric "pilot_controls_caught" "2" "count"
