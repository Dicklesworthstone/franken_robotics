#!/usr/bin/env bash
# e2e: bead=N00-17 milestone=M0 labels=gauntlet,tenfold,thesis gates=GATE-TENFOLD-09 seed=0 timeout_s=900 needs=cpu plants=phase-sum-mismatch
#
# End-to-end verification of N00-17 (exact thesis ceiling calculators & phase-ledger report):
#   1. Runs `cargo test -p frob-conformance --test thesis_arithmetic` (all 17 test-plan tests,
#      bare-rustc compilation parity, std/frob_cert boundary, single-implementation scan,
#      and all 7 thesis negative controls).
#   2. Runs `cargo run -p frob-conformance --example thesis -- ceilings --ledger <file> --json`
#      on the published-figure ledger fixture and the synthetic measured ledger fixture, plus
#      side-by-side comparison, asserting every computed rational and decimal against the
#      known-answer table and logging inputs, rationals, decimals, labels, and ledger digests.
#   3. Plants a ledger whose phases do not sum to `wall_clock_us` and asserts refusal
#      `thesis.ledger-phase-sum-mismatch` (exit 101).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "thesis_ceilings" "N00-17" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] thesis_ceilings.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "GATE-TENFOLD-09"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
PUB_LEDGER="${E2E_REPO_ROOT}/crates/frob-conformance/fixtures/thesis/published_ledger.json"
MEAS_LEDGER="${E2E_REPO_ROOT}/crates/frob-conformance/fixtures/thesis/synthetic_measured_ledger.json"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n00-17-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}}"
mkdir -p "${CARGO_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_thesis_ceilings"
mkdir -p "${SCRATCH}"

BAD_LEDGER="${SCRATCH}/bad_phase_sum_ledger.json"
CHECK_PY="${SCRATCH}/check_thesis_reports.py"

cat > "${CHECK_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
if mode == "make-bad":
    src = Path(sys.argv[2]).read_text(encoding="utf-8")
    dst = Path(sys.argv[3])
    mutated = src.replace('"wall_clock_us": 842800', '"wall_clock_us": 900000', 1)
    if mutated == src:
        raise SystemExit("failed to mutate wall_clock_us for phase-sum-mismatch plant")
    dst.write_text(mutated, encoding="utf-8")
    raise SystemExit(0)

if mode == "verify-published":
    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    assert doc["schema"] == "frob.thesis.ceilings.report/1", doc["schema"]
    assert doc["label"] == "published", doc["label"]
    assert doc["phase_sum_us"] == doc["wall_clock_us"] == 1000000
    assert len(doc["ledger_blake3"]) == 64
    expected = {
        "completion_cap": ("25/3", "8.3333", "unfinished share"),
        "step_share_ceiling": ("100/13", "7.6923", "step share"),
        "cycle_ratio": ("3", "3.0000", "design cycle"),
        "turn_cap": ("6", "6.0000", "agent latency"),
        "compute_per_decision": ("205/19", "10.7895", "cheap rung"),
        "general_bound": ("4000/297", "13.4680", "unremovable fraction"),
        "residual_ceiling": ("50/3", "16.6667", "untouched residual"),
        "pruning_cap": ("25/21", "1.1905", "trivial-failure share"),
        "paired_gain": ("100/51", "1.9608", "tier correlation"),
    }
    by_calc = {c["calculator"]: c for c in doc["ceilings"]}
    assert set(by_calc.keys()) == set(expected.keys()), sorted(by_calc.keys())
    for calc, (exp_rat, exp_dec, exp_bind) in expected.items():
        row = by_calc[calc]
        if row["rational"] != exp_rat or row["decimal"] != exp_dec or row["binding_quantity"] != exp_bind:
            raise SystemExit(
                f"published mismatch for {calc} in {sys.argv[2]}: "
                f"got ({row['rational']}, {row['decimal']}, {row['binding_quantity']}), "
                f"expected ({exp_rat}, {exp_dec}, {exp_bind})"
            )
    print(f"OK published ledger_blake3={doc['ledger_blake3']} ceilings={len(by_calc)}")
    raise SystemExit(0)

if mode == "verify-measured":
    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    assert doc["schema"] == "frob.thesis.ceilings.report/1", doc["schema"]
    assert doc["label"] == "measured", doc["label"]
    assert doc["fixture_kind"] == "synthetic", doc["fixture_kind"]
    assert doc["phase_sum_us"] == doc["wall_clock_us"] == 842800
    assert len(doc["ledger_blake3"]) == 64
    expected = {
        "completion_cap": ("8", "8.0000", "unfinished share"),
        "step_share_ceiling": ("4/3", "1.3333", "step share"),
        "cycle_ratio": ("7/2", "3.5000", "design cycle"),
        "turn_cap": ("53/12", "4.4167", "agent latency"),
        "compute_per_decision": ("10", "10.0000", "cheap rung"),
        "general_bound": ("20/3", "6.6667", "unremovable fraction"),
        "residual_ceiling": ("8428/5757", "1.4640", "untouched residual"),
        "pruning_cap": ("25/21", "1.1905", "trivial-failure share"),
        "paired_gain": ("400/39", "10.2564", "tier correlation"),
    }
    by_calc = {c["calculator"]: c for c in doc["ceilings"]}
    assert set(by_calc.keys()) == set(expected.keys()), sorted(by_calc.keys())
    for calc, (exp_rat, exp_dec, exp_bind) in expected.items():
        row = by_calc[calc]
        if row["rational"] != exp_rat or row["decimal"] != exp_dec or row["binding_quantity"] != exp_bind:
            raise SystemExit(
                f"measured mismatch for {calc} in {sys.argv[2]}: "
                f"got ({row['rational']}, {row['decimal']}, {row['binding_quantity']}), "
                f"expected ({exp_rat}, {exp_dec}, {exp_bind})"
            )
    assert by_calc["general_bound"]["tenfold_unreachable_in_this_stage"] is True
    print(f"OK measured ledger_blake3={doc['ledger_blake3']} ceilings={len(by_calc)}")
    raise SystemExit(0)

if mode == "verify-side-by-side":
    doc = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    assert doc["schema"] == "frob.thesis.ceilings.comparison/1", doc["schema"]
    assert doc["published"]["label"] == "published"
    assert doc["measured"]["label"] == "measured"
    print(
        f"OK comparison pub={doc['published']['ledger_blake3'][:16]} "
        f"meas={doc['measured']['ledger_blake3'][:16]}"
    )
    raise SystemExit(0)

raise SystemExit(f"unknown mode: {mode}")
PY

python3 "${CHECK_PY}" "make-bad" "${MEAS_LEDGER}" "${BAD_LEDGER}"

# ---------------------------------------------------------------------------
# Step 1: Run thesis_arithmetic unit & integration tests
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run thesis_arithmetic unit tests (KA-001, KA-009..KA-016, bare rustc, boundary, negative controls)"

e2e_cmd --name "cargo_test_thesis_arithmetic" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --test thesis_arithmetic
e2e_assert_eq "thesis_arithmetic_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: Run CLI ceilings report on published, synthetic measured, and side-by-side
# ---------------------------------------------------------------------------
e2e_step "ceilings_reports" "Compute canonical ceiling reports for published and synthetic measured ledgers"

e2e_cmd --name "thesis_ceilings_published" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example thesis -- \
    ceilings --ledger "${PUB_LEDGER}" --json
e2e_assert_eq "published_ceilings_exit" "${E2E_LAST_EXIT}" "0"
PUB_OUT="${SCRATCH}/published_report.json"
cp "${E2E_LAST_STDOUT}" "${PUB_OUT}"

e2e_cmd --name "verify_published_table" --expect-exit "0" -- \
  python3 "${CHECK_PY}" "verify-published" "${PUB_OUT}"
e2e_assert_eq "verify_published_table_exit" "${E2E_LAST_EXIT}" "0"

SUBJECT_MEAS="${MEAS_LEDGER}"
PLANT_TAG=""
if e2e_plant "phase-sum-mismatch"; then
  SUBJECT_MEAS="${BAD_LEDGER}"
  PLANT_TAG="phase-sum-mismatch:"
fi

e2e_cmd --name "thesis_ceilings_measured" --expect-exit "0,101" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example thesis -- \
    ceilings --ledger "${SUBJECT_MEAS}" --json
e2e_assert_eq "${PLANT_TAG}measured_ceilings_exit" "${E2E_LAST_EXIT}" "0"
MEAS_OUT="${SCRATCH}/measured_report.json"
cp "${E2E_LAST_STDOUT}" "${MEAS_OUT}"

if [ "${E2E_LAST_EXIT}" = "0" ]; then
  e2e_cmd --name "verify_measured_table" --expect-exit "0" -- \
    python3 "${CHECK_PY}" "verify-measured" "${MEAS_OUT}"
  e2e_assert_eq "verify_measured_table_exit" "${E2E_LAST_EXIT}" "0"
fi

e2e_cmd --name "thesis_ceilings_side_by_side" --expect-exit "0" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example thesis -- \
    ceilings --published "${PUB_LEDGER}" --measured "${MEAS_LEDGER}" --json
e2e_assert_eq "side_by_side_exit" "${E2E_LAST_EXIT}" "0"
CMP_OUT="${SCRATCH}/side_by_side_report.json"
cp "${E2E_LAST_STDOUT}" "${CMP_OUT}"

e2e_cmd --name "verify_side_by_side" --expect-exit "0" -- \
  python3 "${CHECK_PY}" "verify-side-by-side" "${CMP_OUT}"
e2e_assert_eq "verify_side_by_side_exit" "${E2E_LAST_EXIT}" "0"

e2e_metric "published_ceilings_count" "9" "ceilings" "==" "9" --gate "GATE-TENFOLD-09"
e2e_metric "measured_ceilings_count" "9" "ceilings" "==" "9" --gate "GATE-TENFOLD-09"

# ---------------------------------------------------------------------------
# Step 3: Negative control — planted ledger with phase sum != wall_clock_us
# ---------------------------------------------------------------------------
e2e_step "refusal_control" "Verify planted phase-sum-mismatch ledger is refused with exit 101"

e2e_expect_caught "plant_phase_sum_mismatch" --gate "GATE-TENFOLD-09" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo run --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --example thesis -- \
    ceilings --ledger "${BAD_LEDGER}" --json
e2e_assert_eq "phase_sum_mismatch_exit" "${E2E_LAST_EXIT}" "101"

_refusal_hits=0
if [ -f "${E2E_LAST_STDERR}" ]; then
  _refusal_hits="$(grep -c "thesis.ledger-phase-sum-mismatch" "${E2E_LAST_STDERR}" || true)"
fi
e2e_assert_eq "phase_sum_mismatch_code_logged" "${_refusal_hits}" "1"

e2e_metric "thesis_controls_caught" "1" "controls" "==" "1" --gate "GATE-TENFOLD-09"
