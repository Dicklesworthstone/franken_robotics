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
#      `unpreserved-feature`) via `e2e_expect_caught` (covering both GATE-AUGUR-25 and KILL-COUPLING).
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
# Step 1: Build binaries and verify PILOT-COUPLING-01 registration & completeness
# ---------------------------------------------------------------------------
e2e_step "pilot_registration" "Build pilot binaries and verify PILOT-COUPLING-01 registration and completeness"
e2e_assert_file "protocol_file_exists" "${PROTO_PATH}" --gate "GATE-AUGUR-25"
e2e_assert_file "pilots_toml_exists" "${PILOTS_TOML}" --gate "GATE-AUGUR-25"

e2e_cmd --name "build_coupling_pilot_bins" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 2 -p frob-conformance --bin pilot-coupling-budget --example pilots
e2e_assert_eq "build_coupling_pilot_bins_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"

PILOTS_BIN="${CARGO_DIR}/debug/examples/pilots"
COUP_BIN="${CARGO_DIR}/debug/pilot-coupling-budget"
e2e_assert_file "pilots_bin_exists" "${PILOTS_BIN}" --gate "GATE-AUGUR-25"
e2e_assert_file "coupling_bin_exists" "${COUP_BIN}" --gate "GATE-AUGUR-25"

e2e_cmd --name "pilots_check_json" -- \
  "${PILOTS_BIN}" check --json --root "${E2E_REPO_ROOT}"
e2e_assert_eq "pilots_check_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"

# `pilots complete --json` prints canonical completeness JSON to stdout and exits 101 whenever
# unrelated future-milestone mechanisms in the repo lack pilots; parse stdout JSON to assert
# zero warnings for PILOT-COUPLING-01 and zero missing entries for KILL-COUPLING.
e2e_cmd --name "pilots_complete_json" --expect-exit "0,101" -- \
  "${PILOTS_BIN}" complete --json --root "${E2E_REPO_ROOT}"
COMPLETE_JSON="${SCRATCH}/pilots_complete.json"
cp "${E2E_LAST_STDOUT}" "${COMPLETE_JSON}"

CHECK_COMPLETE_PY="${SCRATCH}/check_complete.py"
cat >"${CHECK_COMPLETE_PY}" <<'PY'
import json
import sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
warnings = doc.get("warnings")
missing = doc.get("missing")
seed_unreg = doc.get("seed_unregistered")
assert isinstance(warnings, list), f"warnings is not a list: {type(warnings)}"
assert isinstance(missing, list), f"missing is not a list: {type(missing)}"
assert isinstance(seed_unreg, list), f"seed_unregistered is not a list: {type(seed_unreg)}"

coupling_warns = [w for w in warnings if w.get("pilot_id") == "PILOT-COUPLING-01"]
assert not coupling_warns, f"unexpected PILOT-COUPLING-01 warnings: {coupling_warns}"
coupling_missing = [m for m in missing if m.get("kill_gate") == "KILL-COUPLING" or m.get("pilot") == "PILOT-COUPLING-01"]
assert not coupling_missing, f"KILL-COUPLING reported missing: {coupling_missing}"
coupling_unreg = [s for s in seed_unreg if "PILOT-COUPLING-01" in json.dumps(s)]
assert not coupling_unreg, f"PILOT-COUPLING-01 in seed_unregistered: {coupling_unreg}"
print(f"COMPLETE_OK coupling_warnings=0 repo_missing={len(missing)}")
PY
e2e_cmd --name "pilot_coupling_01_no_completeness_warnings" -- \
  python3 "${CHECK_COMPLETE_PY}" "${COMPLETE_JSON}"
e2e_assert_eq "pilot_coupling_01_no_completeness_warnings_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"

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
if [ "${ACTIVE_PLANT}" = "none" ]; then
  e2e_step "pilot_unit_tests" "Run frob-conformance --test pilot_coupling_budget"
  e2e_cmd --name "cargo_test_pilot_coupling_budget" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 2 -p frob-conformance --test pilot_coupling_budget -- --test-threads=1
  e2e_assert_eq "pilot_unit_tests_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
fi

# ---------------------------------------------------------------------------
# Step 3: Run 200-fixture pilot (and D0 determinism check on clean lane)
# ---------------------------------------------------------------------------
e2e_step "pilot_200_fixtures" "Run pilot-coupling-budget --seeds 0..200 (plant=${ACTIVE_PLANT})"
OUT_JSON_1="${SCRATCH}/pilot_coupling_budget_run1.json"
OUT_MD_1="${SCRATCH}/coupling_budget_run1.md"
OUT_NDJSON_1="${SCRATCH}/coupling_budget_run1.ndjson"

e2e_cmd --name "pilot_coupling_budget_run1" --expect-exit "0,3" -- \
  env "FROB_REGISTRY_ROOT=${E2E_REPO_ROOT}" \
  "${COUP_BIN}" --seeds 0..200 --mutant "${ACTIVE_PLANT}" --assert-sound \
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
  e2e_metric "budget_below_0_01_count" "${B01_CNT}" "count" --observe
  e2e_metric "budget_below_0_02_count" "${B02_CNT}" "count" --observe
  e2e_metric "budget_below_0_05_count" "${B05_CNT}" "count" --observe

  # Second run: exact AC1 seeds-only invocation in an isolated cwd writes both default outputs
  # (`pilot_coupling_budget.json` and `docs/pilots/coupling_budget.md`), D0 byte-identical to run 1.
  RUN_IN_DIR="${SCRATCH}/run_in_dir.sh"
  cat >"${RUN_IN_DIR}" <<'SH'
#!/usr/bin/env bash
set -euo pipefail
cd "$1"
shift
exec "$@"
SH
  chmod +x "${RUN_IN_DIR}"

  AC1_CWD="${SCRATCH}/ac1_seeds_only_cwd"
  mkdir -p "${AC1_CWD}"
  OUT_JSON_2="${AC1_CWD}/pilot_coupling_budget.json"
  OUT_MD_2="${AC1_CWD}/docs/pilots/coupling_budget.md"
  e2e_cmd --name "pilot_coupling_budget_run2_seeds_only" -- \
    "${RUN_IN_DIR}" "${AC1_CWD}" \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin pilot-coupling-budget -- \
      --seeds 0..200
  e2e_assert_eq "pilot_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
  e2e_assert_file "pilot_ac1_default_json_written" "${OUT_JSON_2}" --gate "GATE-AUGUR-25"
  e2e_assert_file "pilot_ac1_default_report_written" "${OUT_MD_2}" --gate "GATE-AUGUR-25"

  J1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_1}")"
  J2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_JSON_2}")"
  M1_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_1}")"
  M2_SHA="$("${FROB_E2E_TOOL}" cmp sha256 "${OUT_MD_2}")"
  e2e_assert_digest_eq "pilot_json_d0_identical" "${J1_SHA}" "${J2_SHA}" --gate "GATE-AUGUR-25"
  e2e_assert_digest_eq "pilot_report_d0_identical" "${M1_SHA}" "${M2_SHA}" --gate "GATE-AUGUR-25"

  # Verify --no-write suppresses all default file writes.
  NO_WRITE_CWD="${SCRATCH}/ac1_no_write_cwd"
  mkdir -p "${NO_WRITE_CWD}"
  e2e_cmd --name "pilot_coupling_budget_no_write" -- \
    "${RUN_IN_DIR}" "${NO_WRITE_CWD}" \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin pilot-coupling-budget -- \
      --seeds 0..10 --no-write
  e2e_assert_eq "pilot_no_write_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-25"
  if [ -e "${NO_WRITE_CWD}/pilot_coupling_budget.json" ] || [ -e "${NO_WRITE_CWD}/docs/pilots/coupling_budget.md" ]; then
    e2e_assert_eq "pilot_no_write_creates_no_files" "wrote_files" "none" --gate "GATE-AUGUR-25"
  else
    e2e_assert_eq "pilot_no_write_creates_no_files" "none" "none" --gate "GATE-AUGUR-25"
  fi
fi

# ---------------------------------------------------------------------------
# Step 4: Negative controls (all 3 mutants must violate a bound and exit 3)
# ---------------------------------------------------------------------------
if [ "${ACTIVE_PLANT}" = "none" ]; then
  e2e_step "pilot_negative_controls" "Assert mean-instead-of-max, universal-label, and unpreserved-feature controls are caught"

  for ctrl in mean-instead-of-max universal-label unpreserved-feature; do
    e2e_expect_caught "control_${ctrl}" -- \
      env "FROB_REGISTRY_ROOT=${E2E_REPO_ROOT}" \
      "${COUP_BIN}" --seeds 0..10 --mutant "${ctrl}" --assert-sound \
        --out-json "${SCRATCH}/ctrl_${ctrl}.json" --out-report "${SCRATCH}/ctrl_${ctrl}.md" \
        --ndjson "${SCRATCH}/ctrl_${ctrl}.ndjson" --dump-dir "${DUMP_DIR}"
    e2e_assert_eq "control_${ctrl}_exit_3" "${E2E_LAST_EXIT}" "3" --gate "GATE-AUGUR-25"
  done

  e2e_metric "pilot_controls_caught" "3" "count" "==" "3" --gate "GATE-AUGUR-25"
fi
