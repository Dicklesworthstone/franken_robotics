#!/usr/bin/env bash
# e2e: bead=RCB-09 milestone=M5 labels=m5,m6,m7,m8,reality-check,safety,authorized-false,ground,lean,fallbacks,wp-84 gates=KILL-TOLERANCE,KILL-FARFIELD,KILL-TOPOPT,GATE-LEMMA-02,GATE-LEMMA-05,GATE-GROUND-01 seed=0 timeout_s=600 needs=cpu plants=authorized-true-ast,uncalibrated-reality-claim
#
# Self-contained STD-E2E stage script for RCB-09 (M5-M8 Fallback-Honest Execution):
# Verifies static single-inhabitant `NoAuthorization` (`False`) AST gate across frob-core &
# frob-ground, enacted fired-pilot fallback ADRs (KILL-TOLERANCE, KILL-FARFIELD, KILL-TOPOPT),
# empty-env Lean 4 zero-sorry proof capsules (RCB-09B), and `frob-ground` `no_claim.rs` +
# Conformal Martingale `reality: no-claim` enforcement.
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

e2e_init "rcb_09_m5_m8_foundry_ground_m7" "RCB-09" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_09_m5_m8_foundry_ground_m7.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb09.py"
cat > "${HELPER_PY}" <<'PY'
import json
import re
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-auth-ast":
    auth_file = Path(sys.argv[3])
    txt = auth_file.read_text(encoding="utf-8")
    # Strip doc comments (///) before checking runtime code so compile_fail doctests are not flagged
    code_lines = [ln for ln in txt.splitlines() if not ln.lstrip().startswith("///")]
    code = "\n".join(code_lines)
    if re.search(r"pub\s+execution_authorized\s*:\s*bool\b", code):
        print(json.dumps({"ok": False, "error": "configurable-bool-authorization-forbidden"}))
        sys.exit(1)
    if re.search(r"execution_authorized\s*:\s*true\b", code):
        print(json.dumps({"ok": False, "error": "execution-authorized-true-forbidden"}))
        sys.exit(1)
    for required in ("pub struct False", "pub struct NoAuthorization", "pub execution_authorized: False", "pub hardware_safety_signoff: False", "pub sim_to_real_certified: False"):
        if required not in code:
            print(json.dumps({"ok": False, "error": "missing-single-inhabitant-false", "missing": required}))
            sys.exit(1)
    print(json.dumps({"ok": True, "single_inhabitant_false": True}))
    sys.exit(0)

if mode == "check-reality-claim":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if not p.get("has_signed_hardware_calibration_receipt", False) and p.get("reality_line") != "no-claim":
        print(json.dumps({"ok": False, "error": "uncalibrated-reality-claim-refused"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-tui-safety":
    cargo_toml = (repo / "crates/frob-tui/Cargo.toml").read_text(encoding="utf-8")
    for forbidden in ("ftui-runtime", "asupersync-executor", "tokio", "serde"):
        assert forbidden not in cargo_toml, f"forbidden dependency `{forbidden}` in frob-tui/Cargo.toml"
    dash = (repo / "crates/frob-tui/src/dashboard.rs").read_text(encoding="utf-8")
    code = "\n".join(ln for ln in dash.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!"):
        assert tok not in code, f"forbidden token `{tok}` in frob-tui/src/dashboard.rs"
    for required in ("NoAuthorization", "sanitize_terminal_text", "render_dashboard"):
        assert required in code, f"missing `{required}` in frob-tui/src/dashboard.rs"
    print(json.dumps({"ok": True, "tui_safe_d0": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "authorized-true-ast"; then
  e2e_step "plant_auth_true" "Plant configurable bool / true execution_authorized in scratch auth.rs (must fail AST gate)"
  BAD_AUTH="${E2E_WORK_DIR}/bad_auth.rs"
  cat > "${BAD_AUTH}" <<'RS'
pub struct NoAuthorization {
    pub execution_authorized: bool,
}
pub const BAD: NoAuthorization = NoAuthorization { execution_authorized: true };
RS
  e2e_cmd --name "verify_auth_authorized-true-ast" -- \
    python3 "${HELPER_PY}" check-auth-ast "${E2E_REPO_ROOT}" "${BAD_AUTH}"
  e2e_assert_eq "auth_ok_authorized-true-ast" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "uncalibrated-reality-claim"; then
  e2e_step "plant_uncalibrated_claim" "Plant calibrated reality line without signed hardware calibration receipt (must fail)"
  cat > "${E2E_WORK_DIR}/bad_reality.json" <<'JSON'
{"has_signed_hardware_calibration_receipt":false,"reality_line":"sim-to-real-verified"}
JSON
  e2e_cmd --name "verify_reality_uncalibrated-reality-claim" -- \
    python3 "${HELPER_PY}" check-reality-claim "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_reality.json"
  e2e_assert_eq "reality_ok_uncalibrated-reality-claim" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_static_no_authorization_ast_gate" "Verify frob-core/src/auth.rs, frob-foundry, frob-shield, frob-synth, frob-lifecycle, frob-ground, and frob-tui enforce static False authorization"
e2e_assert_file "core_auth_rs" "${E2E_REPO_ROOT}/crates/frob-core/src/auth.rs"
e2e_assert_file "foundry_packet_rs" "${E2E_REPO_ROOT}/crates/frob-foundry/src/packet.rs"
e2e_assert_file "foundry_tolerance_rs" "${E2E_REPO_ROOT}/crates/frob-foundry/src/tolerance.rs"
e2e_assert_file "foundry_auth_test" "${E2E_REPO_ROOT}/crates/frob-foundry/tests/authorized_false_ast.rs"
e2e_assert_file "shield_cbf_rs" "${E2E_REPO_ROOT}/crates/frob-shield/src/cbf_guard.rs"
e2e_assert_file "shield_test" "${E2E_REPO_ROOT}/crates/frob-shield/tests/conformance.rs"
e2e_assert_file "synth_src" "${E2E_REPO_ROOT}/crates/frob-synth/src/lib.rs"
e2e_assert_file "synth_test" "${E2E_REPO_ROOT}/crates/frob-synth/tests/conformance.rs"
e2e_assert_file "lifecycle_src" "${E2E_REPO_ROOT}/crates/frob-lifecycle/src/lib.rs"
e2e_assert_file "lifecycle_test" "${E2E_REPO_ROOT}/crates/frob-lifecycle/tests/conformance.rs"
e2e_assert_file "ground_no_claim_test" "${E2E_REPO_ROOT}/crates/frob-ground/tests/no_claim.rs"
e2e_assert_file "tui_cargo_toml" "${E2E_REPO_ROOT}/crates/frob-tui/Cargo.toml"
e2e_assert_file "tui_dashboard_rs" "${E2E_REPO_ROOT}/crates/frob-tui/src/dashboard.rs"
e2e_assert_file "tui_test" "${E2E_REPO_ROOT}/crates/frob-tui/tests/conformance.rs"

e2e_cmd --name "verify_auth_ast_gate" -- \
  python3 "${HELPER_PY}" check-auth-ast "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/crates/frob-core/src/auth.rs"
e2e_assert_eq "auth_ast_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "auth_ast_ok" "/ok" "true"

e2e_cmd --name "verify_tui_safety_gate" -- \
  python3 "${HELPER_PY}" check-tui-safety "${E2E_REPO_ROOT}"
e2e_assert_eq "tui_safety_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "tui_safety_ok" "/ok" "true"

e2e_step "stage2_fired_fallbacks_and_lean_capsules" "Run fired-pilot fallback verification (RCB-09A) and empty-env Lean 4 zero-sorry capsules (RCB-09B)"
e2e_cmd --name "run_rcb09a_fallbacks" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_fired_pilot_fallbacks.sh"
e2e_assert_eq "rcb09a_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "run_rcb09b_lean_capsules" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_09b_lean_capsules.sh"
e2e_assert_eq "rcb09b_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb09-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage3_cargo_foundry_and_ground" "Run frob-foundry, frob-shield, frob-synth, frob-lifecycle, frob-ground, and frob-tui suites via rch cargo"
  e2e_cmd --name "cargo_test_foundry_authorized_false" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-foundry --test authorized_false_ast --test conformance
  e2e_assert_eq "foundry_authorized_false_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_shield" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-shield --test conformance
  e2e_assert_eq "frob_shield_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_synth" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-synth --test conformance
  e2e_assert_eq "frob_synth_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_lifecycle" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-lifecycle --test conformance
  e2e_assert_eq "frob_lifecycle_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_ground_no_claim" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-ground --test no_claim --test reality_martingale_shift
  e2e_assert_eq "ground_no_claim_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_tui" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-tui --test conformance
  e2e_assert_eq "frob_tui_exit" "${E2E_LAST_EXIT}" "0"
fi
