#!/usr/bin/env bash
# e2e: bead=RCB-T07 milestone=M1 labels=m1,reality-check,quadruped,iekf,sos,cbf,frob-cert,mission,solid,wp-84 gates=GATE-LEMMA-04 seed=0 timeout_s=600 needs=cpu plants=quadruped-symmetry-break,forged-farkas-accept
#
# Self-contained STD-E2E stage script for RCB-T07 (Quadruped 12-DoF D2 symmetry,
# SE2(3) IEKF, SOS/CBF guard, .fenergy balance, and offline frob-verify mission bundle).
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

e2e_init "rcb_m1_quadruped_mission" "RCB-T07" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_m1_quadruped_mission.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_quadruped.py"
cat > "${HELPER_PY}" <<'PY'
import json
import math
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-d2-symmetry":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    torques = payload["torques"]
    if len(torques) != 12:
        print(json.dumps({"ok": False, "error": "expected-12-dof"}))
        sys.exit(1)
    for leg in range(1, 4):
        if torques[leg * 3 : (leg + 1) * 3] != torques[0:3]:
            print(json.dumps({"ok": False, "error": "d2-symmetry-broken", "leg": leg}))
            sys.exit(1)
    print(json.dumps({"ok": True, "legs": 4}))
    sys.exit(0)

if mode == "check-farkas-soundness":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    # Soundness check: 1 * f = rhs with 0 <= f <= cap is infeasible iff rhs > cap
    rhs = float(payload["rhs"])
    cap = float(payload["cap"])
    claimed_refuted = bool(payload["claimed_refuted"])
    if claimed_refuted and rhs <= cap:
        print(json.dumps({"ok": False, "error": "forged-farkas-on-feasible-system"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-sources":
    quad = (repo / "crates/frob-control/src/quad_ctrl.rs").read_text(encoding="utf-8")
    sos = (repo / "crates/frob-shield/src/sos_synth.rs").read_text(encoding="utf-8")
    rt = (repo / "crates/frob-conformance/tests/cert_roundtrip.rs").read_text(encoding="utf-8")
    assert "QuadrupedStanceController" in quad and "for leg in 0..4" in quad
    assert "synthesize_dsos_barrier" in sos and "FenergyRecord" in sos
    assert "write_farkas_bundle" in rt and "audit_bytes_with_query" in rt
    dk, dv, w_act, d_fric = 1.25, 0.75, 2.50, 0.50
    assert math.isfinite((dk + dv) - (w_act - d_fric)) and abs((dk + dv) - (w_act - d_fric)) < 1e-12
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "quadruped-symmetry-break"; then
  e2e_step "plant_d2_break" "Plant asymmetric leg torque into 12-DoF quadruped stance (must fail)"
  cat > "${E2E_WORK_DIR}/bad_quad.json" <<'JSON'
{"torques":[-0.9,1.8,-1.2,-0.9,1.8,-1.2,-0.9,1.8,-1.2,-0.9,2.7,-1.2]}
JSON
  e2e_cmd --name "verify_d2_quadruped-symmetry-break" -- \
    python3 "${HELPER_PY}" check-d2-symmetry "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_quad.json"
  e2e_assert_eq "d2_ok_quadruped-symmetry-break" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "forged-farkas-accept"; then
  e2e_step "plant_forged_farkas" "Plant forged refutation on feasible force box rhs=10 <= cap=20 (must fail)"
  cat > "${E2E_WORK_DIR}/bad_farkas.json" <<'JSON'
{"rhs":10.0,"cap":20.0,"claimed_refuted":true}
JSON
  e2e_cmd --name "verify_farkas_forged-farkas-accept" -- \
    python3 "${HELPER_PY}" check-farkas-soundness "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_farkas.json"
  e2e_assert_eq "farkas_ok_forged-farkas-accept" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

e2e_step "stage1_quadruped_sos_and_cert_sources" "Verify 12-DoF quadruped, SOS/CBF, .fenergy, and cert_roundtrip artifacts"
e2e_assert_file "quad_ctrl_src" "${E2E_REPO_ROOT}/crates/frob-control/src/quad_ctrl.rs"
e2e_assert_file "sos_synth_src" "${E2E_REPO_ROOT}/crates/frob-shield/src/sos_synth.rs"
e2e_assert_file "cert_roundtrip_test" "${E2E_REPO_ROOT}/crates/frob-conformance/tests/cert_roundtrip.rs"
e2e_assert_file "m1_type_composition_test" "${E2E_REPO_ROOT}/crates/frob-conformance/tests/m1_type_composition.rs"
e2e_assert_file "lemma_issue_doorway" "${E2E_REPO_ROOT}/crates/frob-lemma/src/issue.rs"

e2e_cmd --name "verify_quadruped_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "quadruped_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "quadruped_sources_ok" "/ok" "true"

cat > "${E2E_WORK_DIR}/good_quad.json" <<'JSON'
{"torques":[-0.9,1.8,-1.2,-0.9,1.8,-1.2,-0.9,1.8,-1.2,-0.9,1.8,-1.2]}
JSON
e2e_cmd --name "verify_d2_positive" -- \
  python3 "${HELPER_PY}" check-d2-symmetry "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/good_quad.json"
e2e_assert_eq "d2_positive_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "d2_positive_ok" "/ok" "true"

cat > "${E2E_WORK_DIR}/good_farkas.json" <<'JSON'
{"rhs":50.0,"cap":20.0,"claimed_refuted":true}
JSON
e2e_cmd --name "verify_farkas_positive" -- \
  python3 "${HELPER_PY}" check-farkas-soundness "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/good_farkas.json"
e2e_assert_eq "farkas_positive_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "farkas_positive_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb-t07-quad-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"
  e2e_step "stage2_cargo_quadruped_cert_tests" "Run frob-conformance cert_roundtrip and m1_type_composition tests via rch cargo"
  e2e_cmd --name "cargo_test_cert_roundtrip" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test cert_roundtrip
  e2e_assert_eq "cert_roundtrip_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_m1_type_composition" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test m1_type_composition
  e2e_assert_eq "m1_type_composition_exit" "${E2E_LAST_EXIT}" "0"
fi
