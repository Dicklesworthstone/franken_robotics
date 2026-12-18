#!/usr/bin/env bash
# e2e: bead=RCB-19 milestone=M2 labels=m2,reality-check,orbit-compression,burnside,schrodinger-bridge,alien-math,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=asymmetric-slope-no-bypass,orbit-drift-exceeds-1e-12
#
# Self-contained STD-E2E stage script for RCB-19 (Lever M18: Equivariant Orbit-Space Workload
# Compression via Burnside / Orbit-Stabilizer with runtime equivariance defect bypass > 1e-11
# in frob-arena + log-domain Sinkhorn-Knopp Schrodinger-Bridge safe policy morphing with
# cbf-safe-stop-fallback in frob-control).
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

e2e_init "rcb_19_orbit_schrodinger" "RCB-19" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_19_orbit_schrodinger.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb19.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    orbit = (repo / "crates/frob-arena/src/study/orbit_compress.rs").read_text(encoding="utf-8")
    morph = (repo / "crates/frob-control/src/schrodinger_morph.rs").read_text(encoding="utf-8")
    shield = (repo / "crates/frob-shield/src/cbf_guard.rs").read_text(encoding="utf-8")
    for name, src in (("orbit_compress.rs", orbit), ("schrodinger_morph.rs", morph), ("cbf_guard.rs", shield)):
        code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "serde"):
            assert tok not in code, f"forbidden token `{tok}` in {name}"
    for sym in ("MAX_EQUIVARIANCE_DEFECT", "OrbitCompressionBypass", "partition_orbits", "evaluate_with_orbit_compression"):
        assert sym in orbit, f"missing `{sym}` in orbit_compress.rs"
    for sym in ("log_sinkhorn_morph", "CbfSafeStopFallback", "MorphPolicyConfig"):
        assert sym in morph, f"missing `{sym}` in schrodinger_morph.rs"
    for sym in ("CbfBarrierState", "ShieldedMorphDecision", "NoAuthorization"):
        assert sym in shield, f"missing `{sym}` in cbf_guard.rs"
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-bypass":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("delta_sym", 0.0) > 1e-11 and p.get("mode") != "OrbitCompressionBypass":
        print(json.dumps({"ok": False, "error": "asymmetry-did-not-bypass-orbit-compression"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-equivalence":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if abs(p.get("compressed_mean", 0.0) - p.get("dense_mean", 0.0)) >= 1e-12:
        print(json.dumps({"ok": False, "error": "orbit-weighted-mean-drift"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "asymmetric-slope-no-bypass"; then
  e2e_step "plant_asym_no_bypass" "Plant 0.5 deg slope (delta_sym=8.7e-3 > 1e-11) staying compressed without bypass (must fail)"
  cat > "${E2E_WORK_DIR}/bad_bypass.json" <<'JSON'
{"delta_sym":0.0087,"mode":"OrbitCompressed"}
JSON
  e2e_cmd --name "verify_bypass_asymmetric-slope-no-bypass" -- \
    python3 "${HELPER_PY}" check-bypass "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_bypass.json"
  e2e_assert_eq "bypass_ok_asymmetric-slope-no-bypass" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "orbit-drift-exceeds-1e-12"; then
  e2e_step "plant_orbit_drift" "Plant weighted mean discrepancy 1e-6 >= 1e-12 (must fail)"
  cat > "${E2E_WORK_DIR}/bad_drift.json" <<'JSON'
{"compressed_mean":0.625001,"dense_mean":0.625000}
JSON
  e2e_cmd --name "verify_drift_orbit-drift-exceeds-1e-12" -- \
    python3 "${HELPER_PY}" check-equivalence "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_drift.json"
  e2e_assert_eq "drift_ok_orbit-drift-exceeds-1e-12" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_static_orbit_compress" "Verify Burnside orbit-compression (frob-arena), Schrodinger-Bridge morphing (frob-control), and CBF runtime shield (frob-shield)"
e2e_assert_file "orbit_src" "${E2E_REPO_ROOT}/crates/frob-arena/src/study/orbit_compress.rs"
e2e_assert_file "orbit_test" "${E2E_REPO_ROOT}/crates/frob-arena/tests/orbit_compress_exact.rs"
e2e_assert_file "morph_src" "${E2E_REPO_ROOT}/crates/frob-control/src/schrodinger_morph.rs"
e2e_assert_file "morph_test" "${E2E_REPO_ROOT}/crates/frob-control/tests/schrodinger_morph_cbf.rs"
e2e_assert_file "shield_src" "${E2E_REPO_ROOT}/crates/frob-shield/src/cbf_guard.rs"
e2e_assert_file "shield_test" "${E2E_REPO_ROOT}/crates/frob-shield/tests/conformance.rs"

e2e_cmd --name "verify_rcb19_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb19_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb19_sources_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb19-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage2_cargo_orbit_and_schrodinger" "Run frob-arena orbit_compress_exact, frob-control schrodinger_morph_cbf, and frob-shield conformance via rch cargo"
  e2e_cmd --name "cargo_test_orbit_compress_exact" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-arena --test orbit_compress_exact
  e2e_assert_eq "orbit_compress_exact_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_schrodinger_morph_cbf" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-control --test schrodinger_morph_cbf
  e2e_assert_eq "schrodinger_morph_cbf_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_shield" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-shield --test conformance
  e2e_assert_eq "frob_shield_exit" "${E2E_LAST_EXIT}" "0"
fi
