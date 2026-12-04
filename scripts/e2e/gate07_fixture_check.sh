#!/usr/bin/env bash
# e2e: bead=N25a-14 milestone=M1 labels=augur,frob-conformance,gauntlet,m1,solid,test gates=GATE-AUGUR-07 seed=0 timeout_s=600 needs=cpu plants=mutated-card,mutated-truth,tool-name-in-card
#
# End-to-end verification of the frozen GATE-AUGUR-07 fixture (bead N25a-14):
#   1. Builds and runs `frob-conformance` example `gate07_fixture` on the live tree
#      (or active planted scratch copy), asserting ok=true, 10 cards, 10 truths,
#      20 BLAKE3 freeze digests, >= 2 unresolved-cell cards (A1, A10), and
#      status="fixture ready".
#   2. Logs each amendment's truth summary, derivation line, and card/truth BLAKE3
#      digests through STD-E2E helpers.
#   3. Runs `cargo test -p frob-conformance --test gate07_fixture`.
#   4. Exercises three negative-control plants in isolated scratch copies:
#        - mutated-card: changing one number in A02.md fails freeze.digest-mismatch
#        - mutated-truth: changing one number in A06.toml fails freeze.digest-mismatch + truth.value-mismatch
#        - tool-name-in-card: inserting a verb/flag into A03.md fails card.forbidden-*
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "gate07_fixture_check" "N25a-14" "$@"
e2e_gate "GATE-AUGUR-07"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] gate07_fixture_check.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25a-14-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/conformance}}"
mkdir -p "${CARGO_DIR}"

FIXTURE_BIN="${FROB_GATE07_FIXTURE_BIN:-${CARGO_DIR}/debug/examples/gate07_fixture}"
if [ ! -x "${FIXTURE_BIN}" ]; then
  e2e_step "build_gate07_fixture" "Build frob-conformance gate07_fixture example binary"
  e2e_cmd --name "cargo_build_gate07_fixture" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example gate07_fixture
  e2e_assert_eq "build_gate07_fixture_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-07"
fi
e2e_assert_file "gate07_fixture_bin_exists" "${FIXTURE_BIN}" --gate "GATE-AUGUR-07"

FIXTURE_REL="crates/frob-conformance/tests/fixtures/gate07"

_make_scratch_fixture_root() {
  local label="$1"
  local dst="${E2E_WORK_DIR}/ws_${label}"
  mkdir -p "${dst}/${FIXTURE_REL}"
  cp -R "${E2E_REPO_ROOT}/${FIXTURE_REL}/." "${dst}/${FIXTURE_REL}/"
  printf '%s' "${dst}"
}

_plant_mutated_card() {
  local root="$1"
  python3 - "${root}/${FIXTURE_REL}/cards/A02.md" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
assert "5/16" in txt
p.write_text(txt.replace("5/16", "6/16", 1), encoding="utf-8")
PY
}

_plant_mutated_truth() {
  local root="$1"
  python3 - "${root}/${FIXTURE_REL}/sealed_truths/A06.toml" <<'PY'
import sys
from pathlib import Path
p = Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
assert 'min_peak_force = "165"' in txt
p.write_text(txt.replace('min_peak_force = "165"', 'min_peak_force = "164"', 1), encoding="utf-8")
PY
}

_plant_tool_name_in_card() {
  local root="$1"
  # shellcheck disable=SC2016
  printf '\nRun `frob mission synthesize --json` on a `.fmission` file.\n' \
    >> "${root}/${FIXTURE_REL}/cards/A03.md"
}

# ---------------------------------------------------------------------------
# Step 1: Verify frozen fixture suite + log all 10 truths, derivations & digests
# ---------------------------------------------------------------------------
e2e_step "verify_frozen_fixture" "Run exact evaluator and 20-digest freeze check on GATE-AUGUR-07 fixture"

RUN_ROOT="${E2E_REPO_ROOT}"
if e2e_plant "mutated-card"; then
  RUN_ROOT="$(_make_scratch_fixture_root "active_mutated_card")"
  _plant_mutated_card "${RUN_ROOT}"
elif e2e_plant "mutated-truth"; then
  RUN_ROOT="$(_make_scratch_fixture_root "active_mutated_truth")"
  _plant_mutated_truth "${RUN_ROOT}"
elif e2e_plant "tool-name-in-card"; then
  RUN_ROOT="$(_make_scratch_fixture_root "active_tool_name")"
  _plant_tool_name_in_card "${RUN_ROOT}"
fi

e2e_cmd --name "gate07_fixture_verify_json" --expect-exit "0,2" -- \
  "${FIXTURE_BIN}" --root "${RUN_ROOT}" --json
e2e_assert_eq "gate07_fixture_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_fixture_ok" "/ok" "true" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_fixture_gate" "/gate" "GATE-AUGUR-07" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_fixture_status" "/status" "fixture ready" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_cards_count" "/cards_count" "10" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_truths_count" "/truths_count" "10" --gate "GATE-AUGUR-07"
e2e_assert_json "gate07_freeze_digests_count" "/freeze_digests_count" "20" --gate "GATE-AUGUR-07"

CARDS_COUNT="$(e2e_get /cards_count)"
TRUTHS_COUNT="$(e2e_get /truths_count)"
DIGESTS_COUNT="$(e2e_get /freeze_digests_count)"
UNRESOLVED_COUNT="$(e2e_get /unresolved_cards_count)"

# Emit one structured per-amendment assertion checking verdict + 64-hex card/truth digests for A1..A10.
idx=0
while [ "${idx}" -lt 10 ]; do
  row_id="$(e2e_get "/rows/${idx}/id")"
  row_verdict="$(e2e_get "/rows/${idx}/verdict_category")"
  row_card_b3="$(e2e_get "/rows/${idx}/card_blake3")"
  row_truth_b3="$(e2e_get "/rows/${idx}/truth_blake3")"
  e2e_assert_eq "amendment_${row_id}_has_digests" "${row_verdict}:${#row_card_b3}:${#row_truth_b3}" "${row_verdict}:64:64" --gate "GATE-AUGUR-07"
  idx=$((idx + 1))
done

# Run human summary output so every truth value, derivation line, digest prefix, and "fixture ready"
# summary line is recorded verbatim in the E2E transcript.
e2e_cmd --name "gate07_fixture_human_summary" --expect-exit "0,2" -- \
  "${FIXTURE_BIN}" --root "${RUN_ROOT}"
e2e_assert_eq "gate07_human_summary_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-07"
SUMMARY_READY="0"
if grep -F "GATE-AUGUR-07" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
  && grep -F "fixture ready" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
  SUMMARY_READY="1"
fi
e2e_assert_eq "gate07_summary_fixture_ready" "${SUMMARY_READY}" "1" --gate "GATE-AUGUR-07"

e2e_metric "gate07_cards" "${CARDS_COUNT}" "cards" "==" "10" --gate "GATE-AUGUR-07"
e2e_metric "gate07_truths" "${TRUTHS_COUNT}" "truths" "==" "10" --gate "GATE-AUGUR-07"
e2e_metric "gate07_freeze_digests" "${DIGESTS_COUNT}" "digests" "==" "20" --gate "GATE-AUGUR-07"
e2e_metric "gate07_unresolved_cards" "${UNRESOLVED_COUNT}" "cards" ">=" "2" --gate "GATE-AUGUR-07"

# ---------------------------------------------------------------------------
# Step 2: Unit, cross-check, freeze, and rubric negative-control tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-conformance gate07_fixture unit and rubric negative-control tests"
e2e_cmd --name "cargo_test_gate07_fixture" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test gate07_fixture -- --test-threads=1
e2e_assert_eq "cargo_test_gate07_fixture_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-07"

# ---------------------------------------------------------------------------
# Step 3: Three negative-control plants in isolated scratch copies
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify mutated-card, mutated-truth, and tool-name-in-card plants are caught"

_check_plant() {
  local name="$1"
  local scratch="$2"
  local expected_code="$3"
  local expected_subject="$4"

  e2e_expect_caught "${name}" --gate "GATE-AUGUR-07" -- \
    "${FIXTURE_BIN}" --root "${scratch}" --json
  local matched="0"
  if [ "${E2E_LAST_EXIT}" = "2" ] \
    && grep -F "${expected_code}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1 \
    && grep -F "${expected_subject}" "${E2E_LAST_STDOUT}" >/dev/null 2>&1; then
    matched="1"
  fi
  e2e_assert_eq "${name}_caught_exact" "${matched}" "1" --gate "GATE-AUGUR-07"
}

WS_MUT_CARD="$(_make_scratch_fixture_root "neg_mutated_card")"
_plant_mutated_card "${WS_MUT_CARD}"
_check_plant "plant_mutated_card" "${WS_MUT_CARD}" "freeze.digest-mismatch" "A02.md"

WS_MUT_TRUTH="$(_make_scratch_fixture_root "neg_mutated_truth")"
_plant_mutated_truth "${WS_MUT_TRUTH}"
_check_plant "plant_mutated_truth" "${WS_MUT_TRUTH}" "truth.value-mismatch" "A6"

WS_TOOL_NAME="$(_make_scratch_fixture_root "neg_tool_name")"
_plant_tool_name_in_card "${WS_TOOL_NAME}"
_check_plant "plant_tool_name_in_card" "${WS_TOOL_NAME}" "card.forbidden-" "A3"
