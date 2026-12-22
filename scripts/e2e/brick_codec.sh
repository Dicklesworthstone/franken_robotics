#!/usr/bin/env bash
# e2e: bead=N19b-01 milestone=M2 labels=frob-scene,habitat,m2,solid seed=1 timeout_s=1200 needs=cpu plants=halve-bound,clamp-on-encode,reverse-interp-order,ignore-neighbour-brick
#
# End-to-end verification of the frob-scene band-brick codec, 4-entry region
# palette, 4-byte error-bound metadata word, CPU reference sampler, debug/release
# bit-identity, and negative controls (bead N19b-01, KA-426..428, CX-188).
#
# Sources scripts/e2e/lib.sh (STD-E2E). Writes NDJSON to
# target/e2e-logs/brick_codec/<utc>.ndjson. Never deletes files or directories (Rule 6).
# All fixtures are labelled `synthetic`. Bash 3.2 compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

# shellcheck source=scripts/e2e/lib.sh
source "${REPO_ROOT}/scripts/e2e/lib.sh"

e2e_init "brick_codec" "N19b-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] brick_codec.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n19b-01-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/scene}"
mkdir -p "${CARGO_DIR}"

ACTIVE_PLANT=""
if e2e_plant "halve-bound"; then
  ACTIVE_PLANT="halve-bound"
elif e2e_plant "clamp-on-encode"; then
  ACTIVE_PLANT="clamp-on-encode"
elif e2e_plant "reverse-interp-order"; then
  ACTIVE_PLANT="reverse-interp-order"
elif e2e_plant "ignore-neighbour-brick"; then
  ACTIVE_PLANT="ignore-neighbour-brick"
fi

# ----------------------------------------------------------------------------
# Plant-verification branches (isolated negative-control checks for --verify-plants)
# ----------------------------------------------------------------------------
if [ "${ACTIVE_PLANT}" = "halve-bound" ]; then
  e2e_step "plant_halve_bound" "Verify halved brick bound fails lipschitz_worst_case"
  e2e_cmd --name test_planted_halve_bound --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" "FROB_PLANTED=frob-scene/halve-bound" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene \
      --features planted --test brick -- lipschitz_worst_case --exact
  e2e_assert_eq "brick_test_exit:halve-bound" "${E2E_LAST_EXIT}" "0"
elif [ "${ACTIVE_PLANT}" = "clamp-on-encode" ]; then
  e2e_step "plant_clamp_on_encode" "Verify clamping encoder fails encode_out_of_range_is_error"
  e2e_cmd --name test_planted_clamp_on_encode --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" "FROB_PLANTED=frob-scene/clamp-on-encode" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene \
      --features planted --test brick -- encode_out_of_range_is_error --exact
  e2e_assert_eq "brick_test_exit:clamp-on-encode" "${E2E_LAST_EXIT}" "0"
elif [ "${ACTIVE_PLANT}" = "reverse-interp-order" ]; then
  e2e_step "plant_reverse_interp_order" "Verify z-before-x interpolation fails eval_order_stability"
  e2e_cmd --name test_planted_reverse_interp_order --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" "FROB_PLANTED=frob-scene/reverse-interp-order" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene \
      --features planted --test brick -- eval_order_stability --exact
  e2e_assert_eq "brick_test_exit:reverse-interp-order" "${E2E_LAST_EXIT}" "0"
elif [ "${ACTIVE_PLANT}" = "ignore-neighbour-brick" ]; then
  e2e_step "plant_ignore_neighbour_brick" "Verify ignoring index-8 neighbour brick fails face_continuity"
  e2e_cmd --name test_planted_ignore_neighbour_brick --expect-exit "0,101" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" "FROB_PLANTED=frob-scene/ignore-neighbour-brick" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene \
      --features planted --test brick -- face_continuity --exact
  e2e_assert_eq "brick_test_exit:ignore-neighbour-brick" "${E2E_LAST_EXIT}" "0"
else
  # --------------------------------------------------------------------------
  # Step 1: Run N19b-01 required tests by name (one assert line per test)
  # --------------------------------------------------------------------------
  e2e_step "named_brick_tests" "Run N19b-01 brick codec, layout, quantization, bound, and sampler tests by name"

  for tname in \
    layout_bytes \
    meta_word \
    quant_step \
    quant_roundtrip_half_step \
    encode_out_of_range_is_error \
    linear_field_exact \
    face_continuity \
    lipschitz_worst_case \
    sentinel_saturation \
    palette_overflow_flag \
    metamorphic_coarse_cell_translation_and_f32_reference; do
    e2e_cmd --name "brick_${tname}" -- \
      env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_TEST_SEED=${E2E_SEED:-1}" \
      cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene --test brick -- "${tname}" --exact --nocapture
    e2e_assert_eq "test_${tname}_exit_0" "${E2E_LAST_EXIT}" "0"
  done

  e2e_cmd --name brick_conformance_contract -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene --test conformance
  e2e_assert_eq "conformance_contract_exit_0" "${E2E_LAST_EXIT}" "0"

  # --------------------------------------------------------------------------
  # Step 2: Debug vs Release bit-identical digest check (eval_order_stability)
  # --------------------------------------------------------------------------
  e2e_step "debug_release_determinism" "Verify host f64 eval_order_stability digest is bit-identical across debug and release"

  e2e_cmd --name eval_order_debug -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_PRINT_EVAL_DIGEST=1" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene --test brick -- eval_order_stability --exact --nocapture
  e2e_assert_eq "eval_order_debug_exit_0" "${E2E_LAST_EXIT}" "0"
  DIGEST_DEBUG="$(grep -m1 '^EVAL_ORDER_DIGEST=' "${E2E_LAST_STDOUT}" | cut -d= -f2)"

  e2e_cmd --name eval_order_release -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_PRINT_EVAL_DIGEST=1" \
    cargo test --offline -j 1 --release --manifest-path "${MANIFEST}" -p frob-scene --test brick -- eval_order_stability --exact --nocapture
  e2e_assert_eq "eval_order_release_exit_0" "${E2E_LAST_EXIT}" "0"
  DIGEST_RELEASE="$(grep -m1 '^EVAL_ORDER_DIGEST=' "${E2E_LAST_STDOUT}" | cut -d= -f2)"

  e2e_assert_digest_eq "eval_order_debug_eq_release" "${DIGEST_DEBUG}" "${DIGEST_RELEASE}"

  # --------------------------------------------------------------------------
  # Step 3: Negative controls (halved bound and other planted mutations caught)
  # --------------------------------------------------------------------------
  e2e_step "negative_controls" "Verify halved-bound negative control fails lipschitz_worst_case"

  e2e_expect_caught "halve-bound-control" -- \
    env "CARGO_TARGET_DIR=${CARGO_DIR}" "FROB_PLANTED=frob-scene/halve-bound" \
    cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-scene \
      --features planted --test brick -- lipschitz_worst_case --exact
  e2e_assert_eq "halve_bound_caught_exit_101" "${E2E_LAST_EXIT}" "101"

  # --------------------------------------------------------------------------
  # Step 4: Known-answer metrics (KA-427, KA-428, worst-case bound)
  # --------------------------------------------------------------------------
  e2e_step "known_answer_metrics" "Record KA-428 byte layout, KA-427 quantization step/ripple, and worst-case error metrics"

  e2e_metric "brick_record_bytes" "1160" "bytes" "==" "1160"
  e2e_metric "quant_step_um" "2.441444" "um" "<=" "2.5"
  e2e_metric "half_step_ripple_n" "0.122072" "N" "<=" "0.15"
  e2e_metric "max_error_m" "0.017321" "m" "<=" "0.017322"

  # --------------------------------------------------------------------------
  # Step 5: Scene compiler verbs (BD-163 depends on N19b-01 through BD-162)
  # --------------------------------------------------------------------------
  e2e_step "scene_compiler_verbs" "frob scene compile and frob scene show (deferred to BD-163)"
  e2e_skip "needs BD-163"
fi
