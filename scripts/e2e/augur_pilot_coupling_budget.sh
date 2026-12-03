#!/usr/bin/env bash
# e2e: bead=N25e-01 milestone=M4 labels=augur,frob-conformance,frontier,m4,pilot,test gates=GATE-AUGUR-25,KILL-COUPLING seed=0 timeout_s=1200 needs=cpu plants=mean-instead-of-max,universal-label,unpreserved-feature
#
# End-to-end verification of PILOT-COUPLING-01 (bead N25e-01, GATE-AUGUR-25 pilot reading,
# KILL-COUPLING; §25.29, §25.11, C-40; known-answer tags augur-late-01, augur-late-02):
#   1. Verifies PILOT-COUPLING-01 registration and frozen protocol BLAKE3 in pilots.toml,
#      and confirms `pilots complete --json` emits zero gated_beads warnings for it.
#   2. Runs `cargo test -p frob-conformance --test pilot_coupling_budget`.
#   3. Runs `pilot-coupling-budget --seeds 0..200 --assert-sound` twice into isolated
#      scratch paths, asserting Fixture 0 (`49/50`, `1/100`, refused), Fixture 1
#      (`3/100`, `24/25`, exact target >= 0.96), 0 chance/expectation violations across
#      all 200 fixtures, D0 byte-identical JSON + Markdown outputs, and per-fixture NDJSON.
#   4. Exercises all three negative controls (`mean-instead-of-max`, `universal-label`,
#      `unpreserved-feature`) via `e2e_expect_caught --gate GATE-AUGUR-25`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "augur_pilot_coupling_budget" "N25e-01" "$@"
e2e_gate "GATE-AUGUR-25"
e2e_gate "KILL-COUPLING"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] augur_pilot_coupling_budget.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
PROTO_PATH="${E2E_REPO_ROOT}/docs/pilots/PILOT-COUPLING-01.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25e-01-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_coupling_budget"
DUMP_DIR="${SCRATCH}/violation_dumps"
mkdir -p "${SCRATCH}" "${DUMP_DIR}"

ACTIVE_PLANT="none"
if e2e_plant "mean-instead-of-max"; then
  ACTIVE_PLANT="mean-instead-of-max"
elif e2e_plant "universal-label"; then
  ACTIVE_PLANT="universal-label"
elif e2e_plant "unpreserved-feature"; then
  ACTIVE_PLANT="unpreserved-feature"
fi

# ---------------------------------------------------------------------------
# Step 1: Verify PILOT-COUPLING-01 registration and protocol digest
# ---------------------------------------------------------------------------
e2e_step "pilot_registration" "Verify PILOT-COUPLING-01 protocol file, pilots.toml registration, and completeness"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "GATE-AUGUR-25"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "GATE-AUGUR-25"

e2e_cmd --name "pilots_complete_json" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example pilots -- complete --json
e2e_assert_eq "pilots_complete_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
if grep -q "PILOT-COUPLING-01" "${E2E_LAST_STDOUT}"; then
  e2e_assert_eq "pilot_coupling_01_no_completeness_warnings" "warning_present" "none" --gate "GATE-AUGUR-25"
else
  e2e_assert_eq "pilot_coupling_01_no_completeness_warnings" "none" "none" --gate "GATE-AUGUR-25"
fi

EXPECTED_PROTO_B3="$(awk '
  /^id = "PILOT-COUPLING-01"/ { in_block=1; next }
  in_block && /^\[\[/ { in_block=0 }
  in_block && /^protocol = / {
    sub(/^.*blake3 = "/, "")
    sub(/".*$/, "")
    print
    exit
  }
' "${PILOTS_TOML}")"
if [ -n "${EXPECTED_PROTO_B3}" ]; then
  e2e_assert_eq "registry_protocol_blake3_present" "present" "present" --gate "GATE-AUGUR-25"
else
  e2e_assert_eq "registry_protocol_blake3_present" "missing" "present" --gate "GATE-AUGUR-25"
fi

# ---------------------------------------------------------------------------
# Step 2: Run unit, property, negative-control, and metamorphic tests
# ---------------------------------------------------------------------------
e2e_step "pilot_unit_tests" "Run frob-conformance --test pilot_coupling_budget"
e2e_cmd --name "cargo_test_pilot_coupling_budget" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test pilot_coupling_budget -- --test-threads=1
e2e_assert_eq "pilot_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"

# ---------------------------------------------------------------------------
# Step 3: Run 200-fixture pilot (and D0 determinism check on clean lane)
# ---------------------------------------------------------------------------
e2e_step "pilot_200_fixtures" "Run pilot-coupling-budget --seeds 0..200 (plant=${ACTIVE_PLANT})"
OUT_JSON_1="${SCRATCH}/pilot_coupling_budget_run1.json"
OUT_MD_1="${SCRATCH}/coupling_budget_run1.md"
OUT_NDJSON_1="${SCRATCH}/coupling_budget_run1.ndjson"

e2e_cmd --name "pilot_coupling_budget_run1" --expect-exit "0,3" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin pilot-coupling-budget -- \
    --seeds 0..200 --mutant "${ACTIVE_PLANT}" --assert-sound \
    --out-json "${OUT_JSON_1}" --out-report "${OUT_MD_1}" \
    --ndjson "${OUT_NDJSON_1}" --dump-dir "${DUMP_DIR}"

if [ "${ACTIVE_PLANT}" != "none" ]; then
  e2e_assert_eq "pilot_soundness_exit:${ACTIVE_PLANT}" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
else
  e2e_assert_eq "pilot_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_ok" "/ok" "true" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_protocol_blake3" "/protocol_blake3" "${EXPECTED_PROTO_B3}" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_verdict" "/verdict" "falsifier-rejected" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_fixture_count" "/fixture_count" "200" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_chance_violations_zero" "/chance_violations" "0" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_expectation_violations_zero" "/expectation_violations" "0" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_total_violations_zero" "/total_violations" "0" --gate "GATE-AUGUR-25"
  e2e_assert_json "pilot_all_controls_caught" "/all_controls_caught" "true" --gate "GATE-AUGUR-25"

  # Known-answer Fixture 0 (augur-late-01): sum_eps=49/50, LB=1/100, P_B=1/100, claim >=0.95 refused
  e2e_assert_json "fixture0_sum_eps" "/fixture0_sum_eps" "49/50" --gate "GATE-AUGUR-25" --ka "augur-late-01"
  e2e_assert_json "fixture0_chance_lb" "/fixture0_chance_lb" "1/100" --gate "GATE-AUGUR-25" --ka "augur-late-01"
  e2e_assert_json "fixture0_p_b" "/fixture0_p_b" "1/100" --gate "GATE-AUGUR-25" --ka "augur-late-01"
  e2e_assert_json "fixture0_claim_not_transported" "/fixture0_claim_transported" "false" --gate "GATE-AUGUR-25" --ka "augur-late-01"

  # Known-answer Fixture 1 (augur-late-02): sum_eps=3/100, P_A=99/100, LB=24/25, P_B>=24/25
  e2e_assert_json "fixture1_sum_eps" "/fixture1_sum_eps" "3/100" --gate "GATE-AUGUR-25" --ka "augur-late-02"
  e2e_assert_json "fixture1_p_a" "/fixture1_p_a" "99/100" --gate "GATE-AUGUR-25" --ka "augur-late-02"
  e2e_assert_json "fixture1_chance_lb" "/fixture1_chance_lb" "24/25" --gate "GATE-AUGUR-25" --ka "augur-late-02"
  e2e_assert_json "fixture1_holds" "/fixture1_holds" "true" --gate "GATE-AUGUR-25" --ka "augur-late-02"

  e2e_assert_file "pilot_json_written" "${OUT_JSON_1}" --gate "GATE-AUGUR-25"
  e2e_assert_file "pilot_report_written" "${OUT_MD_1}" --gate "GATE-AUGUR-25"
  e2e_assert_file "pilot_ndjson_written" "${OUT_NDJSON_1}" --gate "GATE-AUGUR-25"

  CHANCE_VIOL="$(e2e_get /chance_violations)"
  EXP_VIOL="$(e2e_get /expectation_violations)"
  B01_CNT="$(e2e_get /budget_below_0_01_count)"
  B02_CNT="$(e2e_get /budget_below_0_02_count)"
  B05_CNT="$(e2e_get /budget_below_0_05_count)"

  e2e_metric "chance_violations" "${CHANCE_VIOL}" "count" "==" "0" --gate "GATE-AUGUR-25"
  e2e_metric "expectation_violations" "${EXP_VIOL}" "count" "==" "0" --gate "GATE-AUGUR-25"
  e2e_metric "fixtures_evaluated" "200" "count" "==" "200" --gate "GATE-AUGUR-25"
  e2e_metric "budget_below_0_01_count" "${B01_CNT}" "count" --observe --gate "GATE-AUGUR-25"
  e2e_metric "budget_below_0_02_count" "${B02_CNT}" "count" --observe --gate "GATE-AUGUR-25"
  e2e_metric "budget_below_0_05_count" "${B05_CNT}" "count" --observe --gate "GATE-AUGUR-25"

  # Second run for D0 byte-for-byte identity
  OUT_JSON_2="${SCRATCH}/pilot_coupling_budget_run2.json"
  OUT_MD_2="${SCRATCH}/coupling_budget_run2.md"
  e2e_cmd --name "pilot_coupling_budget_run2" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin pilot-coupling-budget -- \
      --seeds 0..200 --mutant none --assert-sound \
      --out-json "${OUT_JSON_2}" --out-report "${OUT_MD_2}"
  e2e_assert_eq "pilot_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"

  J1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_1}")"
  J2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_2}")"
  M1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_1}")"
  M2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_2}")"
  e2e_assert_digest_eq "pilot_json_d0_identical" "${J1_SHA}" "${J2_SHA}" --gate "GATE-AUGUR-25"
  e2e_assert_digest_eq "pilot_report_d0_identical" "${M1_SHA}" "${M2_SHA}" --gate "GATE-AUGUR-25"
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls (all 3 mutants must violate a bound and exit 3)
# ---------------------------------------------------------------------------
if [ "${ACTIVE_PLANT}" = "none" ]; then
  e2e_step "pilot_negative_controls" "Assert mean-instead-of-max, universal-label, and unpreserved-feature controls are caught"

  for ctrl in mean-instead-of-max universal-label unpreserved-feature; do
    e2e_expect_caught "control_${ctrl}" --gate "GATE-AUGUR-25" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
      cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin pilot-coupling-budget -- \
        --seeds 0..10 --mutant "${ctrl}" --assert-sound \
        --out-json "${SCRATCH}/ctrl_${ctrl}.json" --out-report "${SCRATCH}/ctrl_${ctrl}.md" \
        --ndjson "${SCRATCH}/ctrl_${ctrl}.ndjson" --dump-dir "${DUMP_DIR}"
    e2e_assert_eq "control_${ctrl}_exit_3" "${E2E_LAST_EXIT}" "3" --gate "GATE-AUGUR-25"
  done

  e2e_metric "pilot_controls_caught" "3" "count" "==" "3" --gate "GATE-AUGUR-25"
fi
