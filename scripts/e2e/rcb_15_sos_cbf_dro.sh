#!/usr/bin/env bash
# e2e: bead=RCB-15 milestone=M1 labels=m1,reality-check,sos,cbf,dro,cvar,frob-cert,frob-lemma,alien-math,solid,wp-84 gates=GATE-LEMMA-00 seed=0 timeout_s=600 needs=cpu plants=negative-sos-pivot,frob-cert-ext-dep
#
# Self-contained STD-E2E stage script for RCB-15 (Lever M10: Exact-rational SOS Gram-matrix
# LDL^T offline verification via zero-dep frob-cert + producer bundle writer in frob-lemma +
# <30 ns/tick CBF guard with static-clamp-fallback + Wasserstein-1 DRO / CVaR_0.95).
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

e2e_init "rcb_15_sos_cbf_dro" "RCB-15" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_15_sos_cbf_dro.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb15.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-cert-deps":
    data = tomllib.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    deps = sorted(data.get("dependencies", {}).keys())
    dev_deps = sorted(data.get("dev-dependencies", {}).keys())
    if deps or dev_deps:
        print(json.dumps({"ok": False, "error": "frob-cert-has-external-deps", "deps": deps, "dev_deps": dev_deps}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-sos-pivot":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if any(p <= 0 for p in payload.get("pivots", [])):
        print(json.dumps({"ok": False, "error": "non-positive-sos-pivot"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-sources":
    sos = (repo / "crates/frob-lemma/src/bundle/sos.rs").read_text(encoding="utf-8")
    code = "\n".join(ln for ln in sos.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "frob_cert", "println!"):
        assert tok not in code, f"forbidden token `{tok}` in sos.rs"
    for sym in ("write_sos_gram_bundle", "cbf_guard_step", "StaticClampFallback", "wasserstein_dro_cvar"):
        assert sym in sos, f"missing `{sym}` in sos.rs"
    shield_sos = (repo / "crates/frob-shield/src/sos_synth.rs").read_text(encoding="utf-8")
    shield_cbf = (repo / "crates/frob-shield/src/cbf_guard.rs").read_text(encoding="utf-8")
    for label, txt in (("sos_synth.rs", shield_sos), ("cbf_guard.rs", shield_cbf)):
        c = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!"):
            assert tok not in c, f"forbidden token `{tok}` in {label}"
    for sym in ("synthesize_dsos_barrier", "verify_gram_psd_exact", "WassersteinDroBudget", "FenergyRecord"):
        assert sym in shield_sos, f"missing `{sym}` in sos_synth.rs"
    assert "evaluate_sos_cbf_tick" in shield_cbf, "missing `evaluate_sos_cbf_tick` in cbf_guard.rs"
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "negative-sos-pivot"; then
  e2e_step "plant_negative_pivot" "Plant a negative Schur pivot in SOS LDL^T certificate (must fail)"
  cat > "${E2E_WORK_DIR}/bad_pivots.json" <<'JSON'
{"pivots":[2.0, 1.5, -0.5]}
JSON
  e2e_cmd --name "verify_pivots_negative-sos-pivot" -- \
    python3 "${HELPER_PY}" check-sos-pivot "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_pivots.json"
  e2e_assert_eq "pivots_ok_negative-sos-pivot" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "frob-cert-ext-dep"; then
  e2e_step "plant_cert_ext_dep" "Plant external dep into scratch frob-cert Cargo.toml (must fail)"
  BAD_TOML="${E2E_WORK_DIR}/bad_cert_Cargo.toml"
  cat > "${E2E_WORK_DIR}/inject_dep.py" <<'PY'
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
out = src.replace("[dependencies]\n", '[dependencies]\nserde = "1.0"\n', 1) if "[dependencies]\n" in src else src + '\n[dependencies]\nserde = "1.0"\n'
Path(sys.argv[2]).write_text(out, encoding="utf-8")
PY
  python3 "${E2E_WORK_DIR}/inject_dep.py" "${E2E_REPO_ROOT}/crates/frob-cert/Cargo.toml" "${BAD_TOML}"
  e2e_cmd --name "verify_deps_frob-cert-ext-dep" -- \
    python3 "${HELPER_PY}" check-cert-deps "${E2E_REPO_ROOT}" "${BAD_TOML}"
  e2e_assert_eq "deps_ok_frob-cert-ext-dep" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb15-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_sos_and_zero_dep_cert" "Verify producer/auditor independence, frob-shield DSOS/CBF/DRO sources, and zero external deps in frob-cert"
e2e_assert_file "sos_bundle_src" "${E2E_REPO_ROOT}/crates/frob-lemma/src/bundle/sos.rs"
e2e_assert_file "sos_cbf_test" "${E2E_REPO_ROOT}/crates/frob-lemma/tests/sos_cbf_dro.rs"
e2e_assert_file "sos_psd_test" "${E2E_REPO_ROOT}/crates/frob-cert/tests/sos_psd_check.rs"
e2e_assert_file "shield_sos_synth" "${E2E_REPO_ROOT}/crates/frob-shield/src/sos_synth.rs"
e2e_assert_file "shield_cbf_guard" "${E2E_REPO_ROOT}/crates/frob-shield/src/cbf_guard.rs"
e2e_assert_file "shield_dro_test" "${E2E_REPO_ROOT}/crates/frob-shield/tests/cbf_guard_latency_and_dro.rs"

e2e_cmd --name "verify_sos_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "sos_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "sos_sources_ok" "/ok" "true"

e2e_cmd --name "verify_cert_zero_deps" -- python3 "${HELPER_PY}" check-cert-deps "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/crates/frob-cert/Cargo.toml"
e2e_assert_eq "cert_deps_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "cert_deps_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage2_cargo_sos_cbf_and_cert_tests" "Run frob-lemma sos_cbf_dro, zero-dep frob-cert sos_psd_check, and frob-shield DSOS/CBF/DRO tests via rch cargo"
  e2e_cmd --name "cargo_test_sos_cbf_dro" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-lemma --test sos_cbf_dro
  e2e_assert_eq "sos_cbf_dro_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_sos_psd_check" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-cert --test sos_psd_check
  e2e_assert_eq "sos_psd_check_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_shield_dsos_cbf_dro" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-shield --test cbf_guard_latency_and_dro --test conformance
  e2e_assert_eq "shield_dsos_cbf_dro_exit" "${E2E_LAST_EXIT}" "0"
fi
