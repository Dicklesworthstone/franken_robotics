#!/usr/bin/env bash
# e2e: bead=N00-10 milestone=M0 labels=gauntlet,registry,tenfold seed=0 timeout_s=1200 needs=cpu plants=refuted-strong-form,unlabelled-number,deferred-lever,h15-no-history
#
# End-to-end verification of the hypothesis verdict register and wording lint (bead N00-10):
#   1. Run `cargo test -p frob-conformance --test hypotheses`.
#   2. Print the state table and verify exact conversion counts (4 REFUTED, 1 DEFERRED,
#      11 ACTIVE, 16 NARROWED; 32 total; 8 open disagreements).
#   3. Run the wording lint over the real repository tree (assert 0 findings; when an
#      `e2e_plant` is active, run on the planted scratch input and assert exit 0 so
#      genuine detection causes `_e2e_finish` to exit 1 with zero hardcoded `exit 1`).
#   4. Run the wording lint over scratch clones carrying all three planted sentences
#      (refuted strong form, unlabelled surviving number, deferred lever) and run the
#      change-rule negative control (H-15 changed to ACTIVE with no history entry)
#      through `e2e_expect_caught`.
#
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "evidence_ledger" "N00-10" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] evidence_ledger.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
REG_FILE="${E2E_REPO_ROOT}/crates/frob-conformance/registry/hypotheses.toml"

TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n00-10-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}"
mkdir -p "${CARGO_DIR}"

# ---------------------------------------------------------------------------
# Step 1: Run `cargo test -p frob-conformance --test hypotheses`
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-conformance hypotheses unit and conformance tests"

e2e_cmd --name "hypotheses_unit_tests" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test hypotheses
e2e_assert_eq "hypotheses_unit_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Load register, print state table, and verify exact conversion counts
# ---------------------------------------------------------------------------
e2e_step "state_table" "Load hypotheses.toml, print state table, and log state/disagreement counts"

e2e_cmd --name "print_state_table_json" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --print-table --json
e2e_assert_eq "state_table_exit" "${E2E_LAST_EXIT}" "0"

e2e_assert_json "register_ok" "/ok" "true"
e2e_assert_json "register_schema" "/schema" "frob.hypothesis/1"
e2e_assert_json "count_total" "/total" "32"
e2e_assert_json "count_refuted" "/refuted" "4"
e2e_assert_json "count_deferred" "/deferred" "1"
e2e_assert_json "count_active" "/active" "11"
e2e_assert_json "count_narrowed" "/narrowed" "16"
e2e_assert_json "disagreements_open" "/disagreements_open" "8"

e2e_metric "hypotheses_total" "32" "count" --observe
e2e_metric "hypotheses_refuted" "4" "count" --observe
e2e_metric "hypotheses_deferred" "1" "count" --observe
e2e_metric "hypotheses_active" "11" "count" --observe
e2e_metric "hypotheses_narrowed" "16" "count" --observe
e2e_metric "disagreements_open" "8" "count" --observe

# ---------------------------------------------------------------------------
# Step 3: Run wording lint over repository tree (and active-plant branches)
# ---------------------------------------------------------------------------
e2e_step "tree_wording_lint" "Run hypothesis wording lint over workspace docs and contracts"

if e2e_plant "refuted-strong-form"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_refuted"
  mkdir -p "${PLANT_DIR}/docs"
  printf 'Goal: the simulator uses half precision for contact solves.\n' > "${PLANT_DIR}/docs/planted.md"
  e2e_cmd --name "plant_active_refuted_lint" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --register "${REG_FILE}" --lint-tree "${PLANT_DIR}" --json
  e2e_assert_eq "lint_exit:refuted-strong-form" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "unlabelled-number"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_unlabelled"
  mkdir -p "${PLANT_DIR}/docs"
  printf 'H-04b cuts factor operation counts by 2.6x on contact solves.\n' > "${PLANT_DIR}/docs/planted.md"
  e2e_cmd --name "plant_active_unlabelled_lint" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --register "${REG_FILE}" --lint-tree "${PLANT_DIR}" --json
  e2e_assert_eq "lint_exit:unlabelled-number" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "deferred-lever"; then
  PLANT_DIR="${E2E_WORK_DIR}/plant_active_deferred"
  mkdir -p "${PLANT_DIR}/docs"
  printf 'Ten-fold levers: family batches and generative structure.\n' > "${PLANT_DIR}/docs/planted.md"
  e2e_cmd --name "plant_active_deferred_lint" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --register "${REG_FILE}" --lint-tree "${PLANT_DIR}" --json
  e2e_assert_eq "lint_exit:deferred-lever" "${E2E_LAST_EXIT}" "0"
elif e2e_plant "h15-no-history"; then
  PLANT_REG="${E2E_WORK_DIR}/plant_active_h15.toml"
  awk '
    /^id = "H-15"/ { in_h15 = 1 }
    in_h15 && /^state = "REFUTED"/ { print "state = \"ACTIVE\""; in_h15 = 0; next }
    { print }
  ' "${REG_FILE}" > "${PLANT_REG}"
  e2e_cmd --name "plant_active_h15_change" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --check-change-rule "${REG_FILE}" "${PLANT_REG}" --json
  e2e_assert_eq "change_exit:h15-no-history" "${E2E_LAST_EXIT}" "0"
else
  e2e_cmd --name "repo_tree_lint" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --register "${REG_FILE}" --lint-tree "${E2E_REPO_ROOT}" --json
  e2e_assert_eq "repo_tree_lint_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "repo_tree_lint_ok" "/ok" "true"
  e2e_assert_json "repo_tree_lint_zero" "/finding_count" "0"
fi

# ---------------------------------------------------------------------------
# Step 4: Scratch-clone negative controls (3 planted sentences + H-15 change-rule plant)
# ---------------------------------------------------------------------------
e2e_step "planted_controls" "Assert scratch clones catch all 3 planted sentences and H-15 unlogged state change"

PLANTS_CAUGHT=0

SCRATCH_CLONE="${E2E_WORK_DIR}/scratch_clone"
mkdir -p "${SCRATCH_CLONE}/docs"
cat > "${SCRATCH_CLONE}/docs/planted_claims.md" <<'EOF'
Goal: the simulator uses half precision for contact solves.
H-04b cuts factor operation counts by 2.6x across the step.
Ten-fold levers: family batches and generative structure.
EOF

e2e_expect_caught "scratch_clone_lint" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --lint-tree "${SCRATCH_CLONE}" --json
e2e_assert_eq "scratch_clone_lint_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "scratch_clone_not_ok" "/ok" "false"
e2e_assert_json "scratch_clone_three_findings" "/finding_count" "3"
e2e_assert_json "plant_1_rule" "/findings/0/rule" "hyp.banned-wording"
e2e_assert_json "plant_1_row" "/findings/0/row_id" "H-15"
e2e_assert_json "plant_2_rule" "/findings/1/rule" "hyp.unlabelled-number"
e2e_assert_json "plant_2_row" "/findings/1/row_id" "H-04b"
e2e_assert_json "plant_3_rule" "/findings/2/rule" "hyp.deferred-as-lever"
e2e_assert_json "plant_3_row" "/findings/2/row_id" "H-12"
if [ "${E2E_LAST_EXIT}" = "3" ]; then
  PLANTS_CAUGHT=$((PLANTS_CAUGHT + 3))
fi

PLANT_H15_REG="${E2E_WORK_DIR}/planted_h15_active.toml"
awk '
  /^id = "H-15"/ { in_h15 = 1 }
  in_h15 && /^state = "REFUTED"/ { print "state = \"ACTIVE\""; in_h15 = 0; next }
  { print }
' "${REG_FILE}" > "${PLANT_H15_REG}"

e2e_expect_caught "planted_h15_no_history" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --check-change-rule "${REG_FILE}" "${PLANT_H15_REG}" --json
e2e_assert_eq "planted_h15_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "planted_h15_not_ok" "/ok" "false"
if [ "${E2E_LAST_EXIT}" = "3" ]; then
  PLANTS_CAUGHT=$((PLANTS_CAUGHT + 1))
fi

e2e_metric "plants_caught" "${PLANTS_CAUGHT}" "count" "==" "4"

# ---------------------------------------------------------------------------
# Step 5 (`N00-11` stage `rows_h01_h12b`): run `hypotheses_rows_1`, print rows
# H-01..H-12b, and verify all 7 banned-wording plants (6 banned-wording + 1 deferred-as-lever)
# ---------------------------------------------------------------------------
e2e_step "rows_h01_h12b" "Run N00-11 hypotheses_rows_1 tests, print H-01..H-12b table, and catch 7 planted strong-form sentences"

e2e_cmd --name "hypotheses_rows_1_tests" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test hypotheses_rows_1
e2e_assert_eq "hypotheses_rows_1_exit" "${E2E_LAST_EXIT}" "0"

ROWS_H01_H12B="H-01,H-02,H-03,H-04,H-04b,H-05,H-06,H-07,H-08,H-09,H-10,H-11,H-12,H-12b"
e2e_cmd --name "print_rows_h01_h12b" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --print-rows "${ROWS_H01_H12B}"
e2e_assert_eq "print_rows_h01_h12b_exit" "${E2E_LAST_EXIT}" "0"
_printed_rows="$(grep -c '^| H-' "${E2E_LAST_STDOUT}")"
e2e_metric "rows_h01_h12b_printed" "${_printed_rows}" "count" "==" "14"

SCRATCH_H01="${E2E_WORK_DIR}/scratch_rows_h01_h12b"
mkdir -p "${SCRATCH_H01}/docs"
cat > "${SCRATCH_H01}/docs/planted_rows_1.md" <<'EOF'
The robot uses zero-training control for every deployment.
We train a universal policy across all robot designs.
Mixed topologies in one batch are a first and an incumbent gap.
Per-design kernel specialization is the default throughput path.
Incremental re-simulation accelerates every parameter sweep.
The simulator runs an always-on referee over every rollout.
Ten-fold levers include generative structure.
EOF

e2e_expect_caught "NC-N00-11-seven-plants" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --lint-tree "${SCRATCH_H01}" --json
e2e_assert_eq "rows_h01_h12b_lint_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "rows_h01_h12b_lint_not_ok" "/ok" "false"
e2e_assert_json "rows_h01_h12b_seven_findings" "/finding_count" "7"
e2e_assert_json "rows_h01_plant_0_row" "/findings/0/row_id" "H-01"
e2e_assert_json "rows_h01_plant_0_rule" "/findings/0/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_1_row" "/findings/1/row_id" "H-02"
e2e_assert_json "rows_h01_plant_1_rule" "/findings/1/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_2_row" "/findings/2/row_id" "H-03"
e2e_assert_json "rows_h01_plant_2_rule" "/findings/2/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_3_row" "/findings/3/row_id" "H-04"
e2e_assert_json "rows_h01_plant_3_rule" "/findings/3/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_4_row" "/findings/4/row_id" "H-09"
e2e_assert_json "rows_h01_plant_4_rule" "/findings/4/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_5_row" "/findings/5/row_id" "H-11"
e2e_assert_json "rows_h01_plant_5_rule" "/findings/5/rule" "hyp.banned-wording"
e2e_assert_json "rows_h01_plant_6_row" "/findings/6/row_id" "H-12"
e2e_assert_json "rows_h01_plant_6_rule" "/findings/6/rule" "hyp.deferred-as-lever"
_rows1_caught="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("finding_count", 0))' "${E2E_LAST_STDOUT}")"
e2e_metric "rows_h01_h12b_plants_caught" "${_rows1_caught}" "count" "==" "7"
