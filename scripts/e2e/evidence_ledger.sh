#!/usr/bin/env bash
# e2e: bead=N00-10 milestone=M0 labels=gauntlet,registry,tenfold seed=0 timeout_s=1200 needs=cpu plants=refuted-strong-form,unlabelled-number,deferred-lever,h15-no-history,unknown-settler,missing-unsettled
#
# End-to-end verification of the hypothesis verdict register and wording lint (bead N00-10):
#   1. Run `cargo test -p frob-conformance --test hypotheses`.
#   2. Print the state table and verify exact conversion counts (4 REFUTED, 1 DEFERRED,
#      11 ACTIVE, 16 NARROWED; 32 total; 8 open disagreements).
#      Compare every settling id and its milestones with the source registers (RC2-54).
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
export RCH_REQUIRE_REMOTE=1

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

TARGET_BASE="$(frob_target_dir "frob-n00-10-${E2E_RUN_ID}")"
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

TABLE_JSON="${E2E_LAST_STDOUT}"
e2e_step "settlements" "Compare each settling test and milestone with the gate and bet registers"
e2e_cmd --name "settlement_milestones" -- python3 -c '
import json, sys, tomllib
from pathlib import Path

def read(path):
    with open(path, "rb") as source:
        return tomllib.load(source)

def check(condition, detail):
    if not condition:
        raise SystemExit(f"settlement mismatch: {detail}")

table, registry, gates = map(Path, sys.argv[1:])
due = {b["id"]: b["milestones"] for b in read(registry.with_name("bets.toml"))["bet"]}
for gate in read(gates)["gate"]:
    if gate["kind"] == "kill":
        milestones = [gate.get("milestone") or gate["decided"]]
    else:
        milestones = sorted({p["milestone"] for p in gate.get("part", [])})
    due[gate["id"]] = milestones

rows = read(registry)["hypothesis"]
actual = json.loads(table.read_text())["settlements"]
check(len(actual) == len(rows) == 32, (len(actual), len(rows)))
for row, report in zip(rows, actual):
    key = row["id"]
    targets = [{"id": ref, "milestones": due[ref]} for ref in row["settled_by"]]
    reason = row.get("unsettled", "")
    check(bool(targets) != bool(reason.strip()), key)
    expected = {"id": key, "settled_by": targets}
    if reason:
        expected["unsettled"] = reason
    check(report == expected, (expected, report))
    labels = [t["id"] + "@" + (",".join(t["milestones"]) or "unscheduled") for t in targets]
    print(key, " ".join(labels) if targets else "unsettled: " + reason)
' "${TABLE_JSON}" "${REG_FILE}" "${E2E_REPO_ROOT}/registries/gates.toml"
e2e_assert_eq "settlement_milestones_exit" "${E2E_LAST_EXIT}" "0"
cat "${E2E_LAST_STDOUT}"

if e2e_plant "unknown-settler" || e2e_plant "missing-unsettled"; then
  PLANT_REG="${E2E_WORK_DIR}/${E2E_PLANT_FAILURE}.toml"
  if e2e_plant "unknown-settler"; then
    row="H-22b"
    diagnostic="GATE-CORR-01"
    awk '
      /^id = / { target = ($0 == "id = \"H-22b\"") }
      target && /^settled_by = / { print "settled_by = [\"GATE-CORR-01\"]"; next }
      { print }
    ' "${REG_FILE}" > "${PLANT_REG}"
  else
    row="H-15"
    diagnostic="unsettled"
    awk '
      /^id = / { target = ($0 == "id = \"H-15\"") }
      target && /^unsettled = / { next }
      { print }
    ' "${REG_FILE}" > "${PLANT_REG}"
  fi
  e2e_cmd --name "plant_${E2E_PLANT_FAILURE}" --expect-exit "0,3" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
      --register "${PLANT_REG}" --print-table --json
  if [ "${E2E_LAST_EXIT}" = 3 ]; then
    grep -F -- "row \`${row}\`" "${E2E_LAST_STDERR}" | grep -F -- "${diagnostic}"
  fi
  e2e_assert_eq "${E2E_PLANT_FAILURE}:register_load" "${E2E_LAST_EXIT}" "0"
fi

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

# ---------------------------------------------------------------------------
# Step 6 (`N00-12` stage `rows_h13_h29`): run `hypotheses_rows_2`, print rows
# H-13..H-29, and verify all 8 banned-wording rows (including ACTIVE H-27 and
# round-4 note #1 `deployable` on H-20) plus H-19 unlogged state-change control
# ---------------------------------------------------------------------------
e2e_step "rows_h13_h29" "Run N00-12 hypotheses_rows_2 tests, print H-13..H-29 table, and catch 8 planted strong-form sentences"

e2e_cmd --name "hypotheses_rows_2_tests" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test hypotheses_rows_2
e2e_assert_eq "hypotheses_rows_2_exit" "${E2E_LAST_EXIT}" "0"

ROWS_H13_H29="H-13,H-14,H-15,H-16,H-17,H-18,H-19,H-20,H-21,H-22a,H-22b,H-23,H-24,H-25,H-26,H-27,H-28,H-29"
e2e_cmd --name "print_rows_h13_h29" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --print-rows "${ROWS_H13_H29}"
e2e_assert_eq "print_rows_h13_h29_exit" "${E2E_LAST_EXIT}" "0"
_printed_rows_2="$(grep -c '^| H-' "${E2E_LAST_STDOUT}")"
e2e_metric "rows_h13_h29_printed" "${_printed_rows_2}" "count" "==" "18"

SCRATCH_H13="${E2E_WORK_DIR}/scratch_rows_h13_h29"
mkdir -p "${SCRATCH_H13}/docs"
cat > "${SCRATCH_H13}/docs/planted_rows_2.md" <<'EOF'
In this framework, requirements replace rewards for locomotion training.
The report template emits a reality band for an unbuilt design.
Contact solves run in half precision on tensor cores.
We simulate full multiphysics in every world at batch speed.
Our solver delivers mission to design by solving as a general capability.
The shield exports a deployable safety filter and certified controller.
Geometric-algebra tree policies provide a clear advantage over plain transformers.
Differentiability through contact is our unique differentiator.
EOF

e2e_expect_caught "NC-N00-12-eight-plants" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --register "${REG_FILE}" --lint-tree "${SCRATCH_H13}" --json
e2e_assert_eq "rows_h13_h29_lint_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "rows_h13_h29_lint_not_ok" "/ok" "false"
e2e_assert_json "rows_h13_h29_eight_findings" "/finding_count" "8"
e2e_assert_json "rows_h13_plant_0_row" "/findings/0/row_id" "H-13"
e2e_assert_json "rows_h13_plant_0_rule" "/findings/0/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_1_row" "/findings/1/row_id" "H-14"
e2e_assert_json "rows_h13_plant_1_rule" "/findings/1/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_2_row" "/findings/2/row_id" "H-15"
e2e_assert_json "rows_h13_plant_2_rule" "/findings/2/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_3_row" "/findings/3/row_id" "H-16"
e2e_assert_json "rows_h13_plant_3_rule" "/findings/3/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_4_row" "/findings/4/row_id" "H-17"
e2e_assert_json "rows_h13_plant_4_rule" "/findings/4/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_5_row" "/findings/5/row_id" "H-20"
e2e_assert_json "rows_h13_plant_5_rule" "/findings/5/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_6_row" "/findings/6/row_id" "H-24"
e2e_assert_json "rows_h13_plant_6_rule" "/findings/6/rule" "hyp.banned-wording"
e2e_assert_json "rows_h13_plant_7_row" "/findings/7/row_id" "H-27"
e2e_assert_json "rows_h13_plant_7_rule" "/findings/7/rule" "hyp.banned-wording"
_rows2_caught="$(python3 -c 'import json,sys; print(json.load(open(sys.argv[1])).get("finding_count", 0))' "${E2E_LAST_STDOUT}")"
e2e_metric "rows_h13_h29_plants_caught" "${_rows2_caught}" "count" "==" "8"

PLANT_H19_REG="${E2E_WORK_DIR}/planted_h19_refuted.toml"
awk '
  /^id = "H-19"/ { in_h19 = 1 }
  in_h19 && /^state = "ACTIVE"/ { print "state = \"REFUTED\""; in_h19 = 0; next }
  { print }
' "${REG_FILE}" > "${PLANT_H19_REG}"

e2e_expect_caught "NC-N00-12-h19-no-history" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example evidence_ledger -- \
    --check-change-rule "${REG_FILE}" "${PLANT_H19_REG}" --json
e2e_assert_eq "planted_h19_exit" "${E2E_LAST_EXIT}" "3"
e2e_assert_json "planted_h19_not_ok" "/ok" "false"
