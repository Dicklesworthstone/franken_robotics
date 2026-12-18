#!/usr/bin/env bash
# e2e: bead=RCB-07A milestone=M1 labels=m1,reality-check,actuate,sinew,thermal,envelope,l6,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=bare-f64-qty,negative-dissipation
#
# Self-contained STD-E2E stage script for RCB-07A (M1 Track A: frob-design .fbot
# parser/lenses, frob-model C-03 inertia cone + symmetry detection, frob-io URDF/MJCF
# Loss Report importer, and frob-actuate motor torque-speed-voltage envelope, 4-quadrant
# gearbox loss, battery bus, winding I^2*R thermal derating, and port-Hamiltonian energy
# balance strictly typed via frob_core::qty L-6).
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

e2e_init "rcb_07a_skeleton_actuate" "RCB-07A" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07a_skeleton_actuate.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb07a.py"
cat > "${HELPER_PY}" <<'PY'
import json
import re
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-actuate-l6":
    files = [Path(p) for p in sys.argv[3:]]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
        # Rule L-6 check: public function signatures in frob-actuate must not expose bare f64 physical quantities
        for m in re.finditer(r"pub\s+fn\s+[a-zA-Z0-9_]+\s*\(([^)]*)\)\s*(?:->\s*([^{]+))?", code):
            sig = (m.group(1) or "") + " " + (m.group(2) or "")
            if re.search(r"\bf64\b", sig):
                print(json.dumps({"ok": False, "error": "bare-f64-in-pub-fn-l6-violation", "file": str(fp), "sig": sig.strip()}))
                sys.exit(1)
    print(json.dumps({"ok": True, "files_checked": len(files)}))
    sys.exit(0)

if mode == "check-dissipation":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("dissipated_power_w", 0.0) < 0.0:
        print(json.dumps({"ok": False, "error": "negative-dissipation-violates-passivity"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "bare-f64-qty"; then
  e2e_step "plant_bare_f64" "Plant a bare f64 torque argument in scratch frob-actuate file (must fail Rule L-6)"
  BAD_RS="${E2E_WORK_DIR}/bad_actuate.rs"
  cat > "${BAD_RS}" <<'RS'
pub fn bad_torque_fn(torque_nm: f64) -> f64 { torque_nm }
RS
  e2e_cmd --name "verify_l6_bare-f64-qty" -- \
    python3 "${HELPER_PY}" check-actuate-l6 "${E2E_REPO_ROOT}" "${BAD_RS}"
  e2e_assert_eq "l6_ok_bare-f64-qty" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "negative-dissipation"; then
  e2e_step "plant_neg_diss" "Plant negative passive dissipation power (must fail INV-SINEW-02)"
  cat > "${E2E_WORK_DIR}/bad_diss.json" <<'JSON'
{"dissipated_power_w":-2.5}
JSON
  e2e_cmd --name "verify_diss_negative-dissipation" -- \
    python3 "${HELPER_PY}" check-dissipation "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_diss.json"
  e2e_assert_eq "diss_ok_negative-dissipation" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_static_actuate_l6" "Verify frob-design, frob-model, frob-io, and frob-actuate sources exist and obey Rule L-6"
ACT_FILES=(
  "${E2E_REPO_ROOT}/crates/frob-actuate/src/thermal/mod.rs"
  "${E2E_REPO_ROOT}/crates/frob-actuate/src/envelope/mod.rs"
  "${E2E_REPO_ROOT}/crates/frob-actuate/src/transmission/mod.rs"
  "${E2E_REPO_ROOT}/crates/frob-actuate/src/bus/mod.rs"
  "${E2E_REPO_ROOT}/crates/frob-actuate/src/balance.rs"
)
for f in "${ACT_FILES[@]}"; do e2e_assert_file "src_$(basename "$f")" "$f"; done
e2e_assert_file "actuate_test" "${E2E_REPO_ROOT}/crates/frob-actuate/tests/thermal_envelope.rs"
e2e_assert_file "design_parser" "${E2E_REPO_ROOT}/crates/frob-design/src/parser.rs"
e2e_assert_file "design_lens" "${E2E_REPO_ROOT}/crates/frob-design/src/lens.rs"
e2e_assert_file "design_test" "${E2E_REPO_ROOT}/crates/frob-design/tests/fbot_and_units.rs"
e2e_assert_file "model_inertia" "${E2E_REPO_ROOT}/crates/frob-model/src/inertia.rs"
e2e_assert_file "model_src" "${E2E_REPO_ROOT}/crates/frob-model/src/model.rs"
e2e_assert_file "model_test" "${E2E_REPO_ROOT}/crates/frob-model/tests/conformance.rs"
e2e_assert_file "io_lib" "${E2E_REPO_ROOT}/crates/frob-io/src/lib.rs"
e2e_assert_file "io_test" "${E2E_REPO_ROOT}/crates/frob-io/tests/conformance.rs"

e2e_cmd --name "verify_actuate_l6" -- python3 "${HELPER_PY}" check-actuate-l6 "${E2E_REPO_ROOT}" "${ACT_FILES[@]}"
e2e_assert_eq "actuate_l6_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "actuate_l6_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb07a-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage2_cargo_track_a_crates" "Run frob-actuate, frob-design, frob-model, and frob-io integration suites via rch cargo"
  e2e_cmd --name "cargo_test_thermal_envelope" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-actuate --test thermal_envelope
  e2e_assert_eq "thermal_envelope_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_design" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-design --test fbot_and_units --test conformance
  e2e_assert_eq "frob_design_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_model" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-model --test conformance
  e2e_assert_eq "frob_model_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_io" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-io --test conformance
  e2e_assert_eq "frob_io_exit" "${E2E_LAST_EXIT}" "0"
fi
