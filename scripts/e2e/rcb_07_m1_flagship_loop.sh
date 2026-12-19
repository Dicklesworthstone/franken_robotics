#!/usr/bin/env bash
# e2e: bead=RCB-07 milestone=M1 labels=m1,reality-check,threshold-cart,quadruped,flagship,convergence,wp-84 seed=0 timeout_s=600 needs=cpu plants=swapped-wheel-geometry,false-climb-claim
#
# Self-contained STD-E2E stage script for RCB-07 (M1 Convergence Flagship Threshold Cart
# 60mm/40N/36.0mm/0.750 vs 75mm/32N/40.7mm/0.646 analytic geometry trade-off + exact Farkas
# refutation + temporal requirement + actuator First-Law power balance).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

FAST_OFFLINE=0
PASSTHRU=()
for arg in "$@"; do
  if [ "$arg" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    PASSTHRU+=("$arg")
  fi
done

e2e_init "rcb_07_m1_flagship_loop" "RCB-07" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07_m1_flagship_loop.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_threshold_cart.py"
cat > "${HELPER_PY}" <<'PY'
import json
import math
import sys

mode = sys.argv[1]

def wheel_climb_metrics(diameter_mm: float, lip_mm: float, torque_nm: float):
    r_m = (diameter_mm * 0.5) / 1000.0
    h_m = lip_mm / 1000.0
    # Astra §4.4 exact lip-climb geometry:
    # tread push = tau / r; horizontal lever arm = sqrt(r^2 - (r - h)^2) = sqrt(2*r*h - h^2);
    # required horizontal push / normal load = lever_arm / (r - h)
    tread_n = torque_nm / r_m
    arm_m = math.sqrt(max(0.0, r_m * r_m - (r_m - h_m) * (r_m - h_m)))
    push_over_load = arm_m / (r_m - h_m)
    return {
        "diameter_mm": diameter_mm,
        "tread_n": round(tread_n, 4),
        "lever_arm_mm": round(arm_m * 1000.0, 2),
        "push_over_load": round(push_over_load, 4),
    }

if mode == "verify-analytic":
    # Astra §4.4 exact lip-climb geometry: wheel radius 60 mm vs 75 mm at 12 mm lip,
    # 2.4 N*m front axle (2 front wheels * 1.2 N*m/shaft):
    #   r=60 mm: tread = 40.0 N, arm = sqrt(60^2 - 48^2) = 36.0 mm, ratio = 36/48 = 0.750
    #   r=75 mm: tread = 32.0 N, arm = sqrt(75^2 - 63^2) = 40.694 mm, ratio = 40.694/63 = 0.646
    r60 = 0.060
    r75 = 0.075
    h = 0.012
    tau_axle = 2.4
    tread60 = tau_axle / r60
    tread75 = tau_axle / r75
    arm60_mm = math.sqrt(r60 * r60 - (r60 - h) ** 2) * 1000.0
    arm75_mm = math.sqrt(r75 * r75 - (r75 - h) ** 2) * 1000.0
    ratio60 = (arm60_mm / 1000.0) / (r60 - h)
    ratio75 = (arm75_mm / 1000.0) / (r75 - h)

    assert abs(tread60 - 40.0) < 1e-9
    assert abs(tread75 - 32.0) < 1e-9
    assert abs(arm60_mm - 36.0) < 1e-6
    assert abs(arm75_mm - 40.694) < 0.01
    assert abs(ratio60 - 0.750) < 1e-6
    assert abs(ratio75 - 0.646) < 0.001

    # "Either design can lose":
    # - Under front-axle normal load N = 50 N: 60mm needs 37.5 N <= 40 N (PASS), 75mm needs 32.3 N > 32 N (FAIL!)
    # - Under front-axle normal load N = 55 N (or higher compliance / lower grip where 0.750 > mu = 0.70):
    #   60mm needs mu >= 0.750 (SLIPS/FAILS at mu=0.70!), 75mm needs mu >= 0.646 <= 0.70 (GRIPS!)
    assert (50.0 * ratio60 <= tread60) and (50.0 * ratio75 > tread75)
    assert (ratio60 > 0.70) and (ratio75 < 0.70)

    print(json.dumps({
        "ok": True,
        "r60": {"tread_n": tread60, "arm_mm": round(arm60_mm, 3), "push_over_load": round(ratio60, 4)},
        "r75": {"tread_n": tread75, "arm_mm": round(arm75_mm, 3), "push_over_load": round(ratio75, 4)},
        "either_design_can_lose": True,
    }))
    sys.exit(0)

if mode == "check-plant-swapped":
    # Plant claiming 75mm wheel has higher tread push than 60mm at fixed torque
    tread60, tread75 = float(sys.argv[2]), float(sys.argv[3])
    if tread75 >= tread60:
        print(json.dumps({"ok": False, "error": "swapped-wheel-tread-physics"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-plant-climb":
    required_n, avail_n = float(sys.argv[2]), float(sys.argv[3])
    if required_n > avail_n:
        print(json.dumps({"ok": False, "error": "false-climb-claim-torque-insufficient"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "swapped-wheel-geometry"; then
  e2e_step "plant_swapped_wheel" "Plant inverted tread push (75mm=40N > 60mm=32N) violating tau/r physics (must fail)"
  e2e_cmd --name "verify_wheel_swapped-wheel-geometry" -- \
    python3 "${HELPER_PY}" check-plant-swapped 32.0 40.0
  e2e_assert_eq "wheel_ok_swapped-wheel-geometry" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "false-climb-claim"; then
  e2e_step "plant_false_climb" "Plant climb acceptance where required push (37.5 N) exceeds under-torqued wheel (30 N) (must fail)"
  e2e_cmd --name "verify_climb_false-climb-claim" -- \
    python3 "${HELPER_PY}" check-plant-climb 37.5 30.0
  e2e_assert_eq "climb_ok_false-climb-claim" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_threshold_cart_analytic_tradeoff" "Verify exact Astra §4.4 Threshold Cart 60mm (40N/36.0mm/0.750) vs 75mm (32N/40.7mm/0.646) 'either design can lose' physics"
e2e_cmd --name "verify_threshold_cart_analytic" -- \
  python3 "${HELPER_PY}" verify-analytic
e2e_assert_eq "analytic_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "analytic_ok" "/ok" "true"
e2e_assert_json "either_can_lose" "/either_design_can_lose" "true"

e2e_step "stage2_verify_m1_track_artifacts" "Verify all M1 Track A-E and flagship convergence deliverables exist on disk"
e2e_assert_file "m1_contracts" "${E2E_REPO_ROOT}/crates/frob-core/src/m1_contracts.rs"
e2e_assert_file "design_parser" "${E2E_REPO_ROOT}/crates/frob-design/src/parser.rs"
e2e_assert_file "model_src" "${E2E_REPO_ROOT}/crates/frob-model/src/model.rs"
e2e_assert_file "io_lib" "${E2E_REPO_ROOT}/crates/frob-io/src/lib.rs"
e2e_assert_file "actuate_env" "${E2E_REPO_ROOT}/crates/frob-actuate/src/envelope/mod.rs"
e2e_assert_file "algebra_reynolds" "${E2E_REPO_ROOT}/crates/frob-algebra/src/reynolds.rs"
e2e_assert_file "dyn_aba" "${E2E_REPO_ROOT}/crates/frob-dyn/src/aba.rs"
e2e_assert_file "contact_socp" "${E2E_REPO_ROOT}/crates/frob-contact/src/socp_newton.rs"
e2e_assert_file "control_iekf" "${E2E_REPO_ROOT}/crates/frob-control/src/iekf_se23.rs"
e2e_assert_file "analyze_check" "${E2E_REPO_ROOT}/crates/frob-analyze/src/design_check.rs"
e2e_assert_file "nemesis_ldfi" "${E2E_REPO_ROOT}/crates/frob-nemesis/src/ldfi.rs"
e2e_assert_file "autopsy_rough" "${E2E_REPO_ROOT}/crates/frob-autopsy/src/rough_sig.rs"
e2e_assert_file "foundry_packet" "${E2E_REPO_ROOT}/crates/frob-foundry/src/packet.rs"
e2e_assert_file "spec_eval" "${E2E_REPO_ROOT}/crates/frob-spec/src/eval/mod.rs"
e2e_assert_file "arena_eproc" "${E2E_REPO_ROOT}/crates/frob-arena/src/study/eprocess_mlmc.rs"
e2e_assert_file "mission_farkas" "${E2E_REPO_ROOT}/crates/frob-mission/src/exact.rs"
e2e_assert_file "lemma_sos" "${E2E_REPO_ROOT}/crates/frob-lemma/src/bundle/sos.rs"
e2e_assert_file "m1_flagship_loop_test" "${E2E_REPO_ROOT}/crates/frob-conformance/tests/m1_flagship_loop.rs"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb07-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage3_cargo_flagship_vertical_slice" "Run end-to-end Rust Threshold Cart flagship loop (design -> model -> dyn -> contact -> control -> analyze -> mission -> m1_flagship_loop) via rch cargo"
  e2e_cmd --name "cargo_test_flagship_design" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-design --test fbot_and_units
  e2e_assert_eq "flagship_design_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_model" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-model --test conformance
  e2e_assert_eq "flagship_model_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_dyn" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-dyn --test aba_noether
  e2e_assert_eq "flagship_dyn_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_contact" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-contact --test socp_woodbury
  e2e_assert_eq "flagship_contact_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_control" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-control --test iekf_and_shield
  e2e_assert_eq "flagship_control_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_analyze" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-analyze --test design_check
  e2e_assert_eq "flagship_analyze_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_flagship_mission" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-mission --test farkas_rat
  e2e_assert_eq "flagship_mission_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_m1_flagship_loop" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test m1_flagship_loop
  e2e_assert_eq "m1_flagship_loop_exit" "${E2E_LAST_EXIT}" "0"
fi
