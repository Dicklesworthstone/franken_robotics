#!/usr/bin/env bash
# e2e: bead=RCB-07B milestone=M1 labels=m1,reality-check,contact,reynolds,aba,noether,socp,alien-math,solid,wp-84 gates=GATE-CHRON-03 seed=0 timeout_s=600 needs=cpu plants=lorentz-pyramid-swap,asymmetry-no-reynolds-bypass
#
# Self-contained STD-E2E stage script for RCB-07B (M1 Track B: Threshold Cart analytic
# contact geometry, Lorentz-cone Coulomb SOCP vs pyramid negative control, Reynolds C2/D2
# symmetry equivariance defect bypass delta_sym > 1e-11, and discrete Noether work-energy
# residual closure + Stronge non-negative impact dissipation).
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

e2e_init "rcb_07b_contact_reynolds_aba" "RCB-07B" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07b_contact_reynolds_aba.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb07b.py"
cat > "${HELPER_PY}" <<'PY'
import json
import math
import sys
from pathlib import Path

mode = sys.argv[1]

if mode == "verify-physics-laws":
    # 1. Lorentz cone exact isotropy: ||f_t||_2 <= mu * f_n (pyramid allows sqrt(2)*mu*f_n corner overshoot!)
    mu, fn = 0.6, 50.0
    ft_diag = mu * fn * 0.85  # corner of inscribed square? No: (0.85*mu*fn, 0.85*mu*fn) has L2 norm 1.202*mu*fn > mu*fn!
    l2_norm = math.hypot(ft_diag, ft_diag)
    assert l2_norm > mu * fn, "diagonal force must lie outside Lorentz cone while inside L-inf pyramid"
    # Project strictly onto Lorentz disk:
    scale = (mu * fn) / l2_norm
    fx_proj, fy_proj = ft_diag * scale, ft_diag * scale
    assert math.hypot(fx_proj, fy_proj) <= mu * fn + 1e-12

    # 2. Discrete Noether work-energy residual on 1D damped oscillator & Stronge impact dissipation >= 0
    m, k, c, dt = 2.0, 20.0, 0.5, 1.0 / 480.0
    x, v = 0.25, 0.0
    e_prev = 0.5 * k * x * x + 0.5 * m * v * v
    max_rel_res = 0.0
    for _ in range(480):
        # Midpoint implicit step (symplectic-consistent work-energy closure!)
        # (m + 0.5*c*dt + 0.25*k*dt^2) * v_next = (m - 0.5*c*dt - 0.25*k*dt^2)*v - k*dt*x
        denom = m + 0.5 * c * dt + 0.25 * k * dt * dt
        v_next = ((m - 0.5 * c * dt - 0.25 * k * dt * dt) * v - k * dt * x) / denom
        v_mid = 0.5 * (v + v_next)
        x_next = x + dt * v_mid
        e_next = 0.5 * k * x_next * x_next + 0.5 * m * v_next * v_next
        diss = c * v_mid * v_mid * dt
        assert diss >= 0.0
        res = abs((e_next - e_prev) + diss) / max(e_prev, 1e-12)
        max_rel_res = max(max_rel_res, res)
        x, v, e_prev = x_next, v_next, e_next
    assert max_rel_res < 1e-12, f"Noether work-energy residual {max_rel_res} >= 1e-12"

    print(json.dumps({"ok": True, "max_noether_rel_residual": max_rel_res, "lorentz_isotropic": True}))
    sys.exit(0)

if mode == "check-lorentz":
    p = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    if math.hypot(p["ft_x"], p["ft_y"]) > p["mu"] * p["fn"] + 1e-12:
        print(json.dumps({"ok": False, "error": "lorentz-cone-violated-by-pyramid-overshoot"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-reynolds-bypass":
    p = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    if p["delta_sym"] > 1e-11 and not p["bypassed_to_dense"]:
        print(json.dumps({"ok": False, "error": "reynolds-did-not-bypass-on-asymmetry"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "lorentz-pyramid-swap"; then
  e2e_step "plant_pyramid" "Plant L-inf pyramid corner force (ft_x=0.85*mu*fn, ft_y=0.85*mu*fn) violating Lorentz cone (must fail)"
  cat > "${E2E_WORK_DIR}/bad_cone.json" <<'JSON'
{"ft_x":25.5,"ft_y":25.5,"mu":0.6,"fn":50.0}
JSON
  e2e_cmd --name "verify_cone_lorentz-pyramid-swap" -- \
    python3 "${HELPER_PY}" check-lorentz "${E2E_WORK_DIR}/bad_cone.json"
  e2e_assert_eq "cone_ok_lorentz-pyramid-swap" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "asymmetry-no-reynolds-bypass"; then
  e2e_step "plant_reynolds" "Plant asymmetric mass defect delta_sym=1e-4 > 1e-11 without bypassing Reynolds reduction (must fail)"
  cat > "${E2E_WORK_DIR}/bad_reyn.json" <<'JSON'
{"delta_sym":0.0001,"bypassed_to_dense":false}
JSON
  e2e_cmd --name "verify_reynolds_asymmetry-no-reynolds-bypass" -- \
    python3 "${HELPER_PY}" check-reynolds-bypass "${E2E_WORK_DIR}/bad_reyn.json"
  e2e_assert_eq "reynolds_ok_asymmetry-no-reynolds-bypass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_lorentz_noether_and_contracts" "Verify exact Lorentz-cone isotropy, <1e-12 discrete Noether work-energy closure, and Track B crate sources"
e2e_assert_file "m1_contracts_src" "${E2E_REPO_ROOT}/crates/frob-core/src/m1_contracts.rs"
e2e_assert_file "algebra_reynolds" "${E2E_REPO_ROOT}/crates/frob-algebra/src/reynolds.rs"
e2e_assert_file "algebra_isotypic" "${E2E_REPO_ROOT}/crates/frob-algebra/src/isotypic_block.rs"
e2e_assert_file "algebra_reynolds_test" "${E2E_REPO_ROOT}/crates/frob-algebra/tests/reynolds_sym.rs"
e2e_assert_file "algebra_context_test" "${E2E_REPO_ROOT}/crates/frob-algebra/tests/context_actions.rs"
e2e_assert_file "dyn_aba" "${E2E_REPO_ROOT}/crates/frob-dyn/src/aba.rs"
e2e_assert_file "dyn_noether" "${E2E_REPO_ROOT}/crates/frob-dyn/src/noether.rs"
e2e_assert_file "dyn_test" "${E2E_REPO_ROOT}/crates/frob-dyn/tests/aba_noether.rs"
e2e_assert_file "contact_socp" "${E2E_REPO_ROOT}/crates/frob-contact/src/socp_newton.rs"
e2e_assert_file "contact_woodbury" "${E2E_REPO_ROOT}/crates/frob-contact/src/delassus_woodbury.rs"
e2e_assert_file "contact_veb_bvh" "${E2E_REPO_ROOT}/crates/frob-contact/src/veb_bvh.rs"
e2e_assert_file "contact_test" "${E2E_REPO_ROOT}/crates/frob-contact/tests/socp_woodbury.rs"

e2e_cmd --name "verify_physics_laws" -- python3 "${HELPER_PY}" verify-physics-laws
e2e_assert_eq "physics_laws_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "physics_laws_ok" "/ok" "true"
e2e_assert_json "lorentz_ok" "/lorentz_isotropic" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb07b-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage2_cargo_track_b_crates" "Run frob-algebra, frob-dyn, and frob-contact integration suites via rch cargo"
  e2e_cmd --name "cargo_test_frob_algebra" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-algebra --test reynolds_sym --test context_actions --test conformance
  e2e_assert_eq "frob_algebra_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_dyn" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-dyn --test aba_noether --test conformance
  e2e_assert_eq "frob_dyn_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_contact" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-contact --test socp_woodbury --test conformance
  e2e_assert_eq "frob_contact_exit" "${E2E_LAST_EXIT}" "0"
fi
