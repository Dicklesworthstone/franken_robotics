#!/usr/bin/env bash
# e2e: bead=N35-21 milestone=M2 labels=chronicle,frob-core,solid,spark plants=sketch-instead-of-hist,scalar-quantile
#
# End-to-end verification of order-independent integer histograms (`N35-21`, `KA-800`):
#   1. unit_tests: `FROB_TEST_SEED=<s> cargo test -p frob-core --release hist`
#      (sampled exhaustive sweep, 10^4 property cases, integer bin inverse,
#      compile-fail `no_scalar_quantile`, and KA-800/NC-0413 sketch control).
#   2. hist_shards: `cargo run -p frob-core --release --example hist_shards -- --seed <s>`
#      (10^6 seeded f32 values including ±0.0, subnormals, ±inf, NaN across 1..8 shards
#      merged on 1 and 8 threads; `int_bin` at s=5 and s=3; QuantileInterval check).
#   3. sketch_control: two-centroid sketch negative control in both orders (expected to differ),
#      plus planted controls (`sketch-instead-of-hist`, `scalar-quantile`) under `--verify-plants`.
#
# Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "num_histogram" "N35-21" "$@"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${E2E_REPO_ROOT}/target}}"

# ---------------------------------------------------------------------------
# Step 1: unit_tests (frob-core hist unit + integration + compile-fail tests)
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-core hist unit and integration tests under FROB_TEST_SEED=${E2E_SEED}"
e2e_cmd --name frob_core_hist_unit_tests -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --offline --release --manifest-path "${MANIFEST}" -p frob-core --lib hist
e2e_assert_eq "frob_core_hist_unit_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name frob_core_hist_integration_tests -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED}" \
  cargo test --offline --release --manifest-path "${MANIFEST}" -p frob-core --test hist
e2e_assert_eq "frob_core_hist_integration_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: hist_shards (10^6 seeded values across 1..8 shards on 1 & 8 threads)
# ---------------------------------------------------------------------------
e2e_step "hist_shards" "Run 10^6 seeded f32 values across 1..8 shards on 1 and 8 threads plus int_bin s=5,3"
SHARDS_PLANT=""
MISMATCH_ASSERT="hist_shards_mismatches_zero"
QTYPE_ASSERT="quantile_field_is_interval_object"
QSCHEMA_ASSERT="quantile_schema_valid"
EXIT_ASSERT="hist_shards_exit"
if e2e_plant "sketch-instead-of-hist"; then
  SHARDS_PLANT="sketch-instead-of-hist"
  MISMATCH_ASSERT="sketch-instead-of-hist:hist_shards_mismatches_zero"
  EXIT_ASSERT="sketch-instead-of-hist:hist_shards_exit"
elif e2e_plant "scalar-quantile"; then
  SHARDS_PLANT="scalar-quantile"
  QTYPE_ASSERT="scalar-quantile:quantile_field_is_interval_object"
  QSCHEMA_ASSERT="scalar-quantile:quantile_schema_valid"
  EXIT_ASSERT="scalar-quantile:hist_shards_exit"
fi

if [ -n "${SHARDS_PLANT}" ]; then
  e2e_cmd --name "hist_shards_${SHARDS_PLANT}" --expect-exit 0 -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo run --offline --quiet --release --manifest-path "${MANIFEST}" \
    -p frob-core --example hist_shards -- --seed "${E2E_SEED}" --plant "${SHARDS_PLANT}"
else
  e2e_cmd --name hist_shards_run -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo run --offline --quiet --release --manifest-path "${MANIFEST}" \
    -p frob-core --example hist_shards -- --seed "${E2E_SEED}"
fi
e2e_assert_eq "${EXIT_ASSERT}" "${E2E_LAST_EXIT}" "0"

SUMMARY_JSON="${E2E_WORK_DIR}/hist_shards_summary.json"
tail -n 1 "${E2E_LAST_STDOUT}" > "${SUMMARY_JSON}"

BINS_COMPARED="$(e2e_get --file "${SUMMARY_JSON}" "/bins_compared")"
MISMATCHES="$(e2e_get --file "${SUMMARY_JSON}" "/mismatches")"
BYTE_MISMATCHES="$(e2e_get --file "${SUMMARY_JSON}" "/byte_mismatches")"
QUANTILE_MISMATCHES="$(e2e_get --file "${SUMMARY_JSON}" "/quantile_mismatches")"
INT_BIN_ERRORS="$(e2e_get --file "${SUMMARY_JSON}" "/int_bin_errors")"
Q50_LO="$(e2e_get --file "${SUMMARY_JSON}" "/q50_lower")"
Q50_HI="$(e2e_get --file "${SUMMARY_JSON}" "/q50_upper")"
Q95_LO="$(e2e_get --file "${SUMMARY_JSON}" "/q95_lower")"
Q95_HI="$(e2e_get --file "${SUMMARY_JSON}" "/q95_upper")"
Q100_LO="$(e2e_get --file "${SUMMARY_JSON}" "/q100_lower")"
Q100_HI="$(e2e_get --file "${SUMMARY_JSON}" "/q100_upper")"
QUANTILE_TYPE="$(e2e_get --file "${SUMMARY_JSON}" "/quantile_field_type")"
QUANTILE_SCHEMA_OK="$(e2e_get --file "${SUMMARY_JSON}" "/quantile_schema_ok")"
SKETCH_DIFFERS="$(e2e_get --file "${SUMMARY_JSON}" "/sketch_differs")"

e2e_metric "bins_compared" "${BINS_COMPARED}" "bins" ">=" "1"
if [ -n "${SHARDS_PLANT}" ]; then
  e2e_metric "${SHARDS_PLANT}:bin_mismatches" "${MISMATCHES}" "bins" "==" "0"
else
  e2e_metric "bin_mismatches" "${MISMATCHES}" "bins" "==" "0"
fi
e2e_metric "q50_lower" "${Q50_LO}" "f32" --observe
e2e_metric "q50_upper" "${Q50_HI}" "f32" --observe
e2e_metric "q95_lower" "${Q95_LO}" "f32" --observe
e2e_metric "q95_upper" "${Q95_HI}" "f32" --observe
e2e_metric "q100_lower" "${Q100_LO}" "f32" --observe
e2e_metric "q100_upper" "${Q100_HI}" "f32" --observe

e2e_assert_num "${MISMATCH_ASSERT}" "${MISMATCHES}" "==" "0"
e2e_assert_num "hist_shards_byte_mismatches_zero" "${BYTE_MISMATCHES}" "==" "0"
e2e_assert_num "hist_shards_quantile_mismatches_zero" "${QUANTILE_MISMATCHES}" "==" "0"
e2e_assert_num "int_bin_inverse_errors_zero" "${INT_BIN_ERRORS}" "==" "0"
e2e_assert_eq "${QTYPE_ASSERT}" "${QUANTILE_TYPE}" "object"
e2e_assert_eq "${QSCHEMA_ASSERT}" "${QUANTILE_SCHEMA_OK}" "true"

# ---------------------------------------------------------------------------
# Step 3: sketch_control (two-centroid sketch negative control in both orders)
# ---------------------------------------------------------------------------
e2e_step "sketch_control" "Verify KA-800 two-centroid sketch diverges across insertion orders and planted controls are caught"
e2e_assert_eq "two_centroid_sketch_differs_across_orders" "${SKETCH_DIFFERS}" "true"

if [ -z "${SHARDS_PLANT}" ]; then
  e2e_expect_caught "sketch-instead-of-hist" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo run --offline --quiet --release --manifest-path "${MANIFEST}" \
    -p frob-core --example hist_shards -- --seed "${E2E_SEED}" --count 1000 --plant sketch-instead-of-hist
  e2e_expect_caught "scalar-quantile" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo run --offline --quiet --release --manifest-path "${MANIFEST}" \
    -p frob-core --example hist_shards -- --seed "${E2E_SEED}" --count 1000 --plant scalar-quantile
fi
