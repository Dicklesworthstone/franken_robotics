#!/usr/bin/env bash
# e2e: bead=RCB-070 milestone=M1 labels=m1,reality-check,contracts,architecture,parallel,frob-core,frob-cert,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=serde-in-core,frob-cert-ext-dep
#
# Self-contained STD-E2E stage script for RCB-070 (M1 Frozen Layer-0/Layer-1 Trait &
# Versioned Schema Contract Freeze enabling 5-way zero-contention parallel M1 tracks
# RCB-07A..07E). Verifies L-5 (zero serde in frob-core), zero external dependencies in
# frob-cert (`cargo tree --locked -p frob-cert`), all 5 frozen Track A-E contracts in
# `crates/frob-core/src/m1_contracts.rs`, integration tests (`m1_contract_schemas`), and
# the rustdoc `compile_fail` encapsulation proof for `Checked<TorqueCmd>`.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

FAST_OFFLINE=0
E2E_ARGS=()
for arg in "$@"; do
  if [ "$arg" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    E2E_ARGS+=("$arg")
  fi
done

e2e_init "rcb_070_m1_contracts" "RCB-070" ${E2E_ARGS[@]+"${E2E_ARGS[@]}"}

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_070_m1_contracts.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_m1_contracts.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-core-deps":
    toml_path = Path(sys.argv[3])
    data = tomllib.loads(toml_path.read_text(encoding="utf-8"))
    deps = sorted(data.get("dependencies", {}).keys())
    if "serde" in deps:
        print(json.dumps({"ok": False, "error": "serde-forbidden-in-frob-core", "deps": deps}))
        sys.exit(1)
    allowed_bedrock = {"fs-blake3", "fs-qty", "fs-rand"}
    if not {"fs-blake3", "fs-qty"}.issubset(deps) or not set(deps).issubset(allowed_bedrock):
        print(json.dumps({"ok": False, "error": "unexpected-core-deps", "deps": deps}))
        sys.exit(1)
    print(json.dumps({"ok": True, "deps": deps}))
    sys.exit(0)

if mode == "check-cert-deps":
    toml_path = Path(sys.argv[3])
    data = tomllib.loads(toml_path.read_text(encoding="utf-8"))
    deps = sorted(data.get("dependencies", {}).keys())
    dev_deps = sorted(data.get("dev-dependencies", {}).keys())
    if deps or dev_deps:
        print(json.dumps({"ok": False, "error": "frob-cert-must-have-zero-deps", "deps": deps, "dev_deps": dev_deps}))
        sys.exit(1)
    print(json.dumps({"ok": True, "deps": deps, "dev_deps": dev_deps}))
    sys.exit(0)

if mode == "check-m1-src":
    src = (repo / "crates/frob-core/src/m1_contracts.rs").read_text(encoding="utf-8")
    code_lines = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
    forbidden = ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "dbg!", "serde")
    for tok in forbidden:
        assert tok not in code_lines, f"forbidden token `{tok}` in non-comment code of m1_contracts.rs"
    required = (
        "struct ModelId",
        "enum SymmetryGroupTag",
        "struct SignedPermutation",
        "struct BodyDescriptor",
        "struct ContactImpulseRecord",
        "struct ContactEnergyTelemetry",
        "trait DynamicsStep",
        "struct Proposed",
        "struct Checked",
        "struct ShieldGate",
        "struct RunTraceHeader",
        "struct EnergyHeader",
        "enum SpecVerdict",
        "struct NextAction",
        "struct CertWireEnvelope",
        "INT53_MAX",
        "compile_fail",
    )
    missing = [r for r in required if r not in src]
    assert not missing, f"missing frozen M1 contract symbols: {missing}"
    print(json.dumps({"ok": True, "checked_symbols": len(required)}))
    sys.exit(0)

if mode == "check-cargo-tree":
    lines = [ln.strip() for ln in Path(sys.argv[3]).read_text(encoding="utf-8").splitlines() if ln.strip()]
    if len(lines) != 1 or not lines[0].startswith("frob-cert "):
        print(json.dumps({"ok": False, "lines": lines}))
        sys.exit(1)
    print(json.dumps({"ok": True, "tree_lines": len(lines), "root": lines[0]}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "serde-in-core"; then
  e2e_step "plant_serde_in_core" "Plant serde into scratch frob-core Cargo.toml [dependencies] and verify L-5 check fails"
  PLANT_TOML="${E2E_WORK_DIR}/plant_core_Cargo.toml"
  python3 -c 'import pathlib, sys; p = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"); pathlib.Path(sys.argv[2]).write_text(p.replace("[dependencies]\n", "[dependencies]\nserde = \"1.0\"\n", 1), encoding="utf-8")' "${E2E_REPO_ROOT}/crates/frob-core/Cargo.toml" "${PLANT_TOML}"
  e2e_cmd --name "check_core_deps_serde-in-core" -- \
    python3 "${HELPER_PY}" check-core-deps "${E2E_REPO_ROOT}" "${PLANT_TOML}"
  e2e_assert_eq "core_deps_ok_serde-in-core" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "frob-cert-ext-dep"; then
  e2e_step "plant_frob_cert_ext_dep" "Plant external dep into scratch frob-cert Cargo.toml and verify zero-dep check fails"
  PLANT_TOML="${E2E_WORK_DIR}/plant_cert_Cargo.toml"
  cat > "${E2E_WORK_DIR}/inject_dep.py" <<'PY'
import sys
from pathlib import Path
src = Path(sys.argv[1]).read_text(encoding="utf-8")
out = src.replace("[dependencies]\n", '[dependencies]\nanyhow = "1.0"\n', 1) if "[dependencies]\n" in src else src + '\n[dependencies]\nanyhow = "1.0"\n'
Path(sys.argv[2]).write_text(out, encoding="utf-8")
PY
  python3 "${E2E_WORK_DIR}/inject_dep.py" "${E2E_REPO_ROOT}/crates/frob-cert/Cargo.toml" "${PLANT_TOML}"
  e2e_cmd --name "check_cert_deps_frob-cert-ext-dep" -- \
    python3 "${HELPER_PY}" check-cert-deps "${E2E_REPO_ROOT}" "${PLANT_TOML}"
  e2e_assert_eq "cert_deps_ok_frob-cert-ext-dep" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb070-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_l5_and_cert_zero_dep" "Verify L-5 (zero serde in frob-core), zero deps in frob-cert, and all 5 frozen M1 contract boundaries"
e2e_assert_file "m1_contracts_src_exists" "${E2E_REPO_ROOT}/crates/frob-core/src/m1_contracts.rs"
e2e_assert_file "m1_contracts_test_exists" "${E2E_REPO_ROOT}/crates/frob-core/tests/m1_contract_schemas.rs"

e2e_cmd --name "verify_core_deps_l5" -- \
  python3 "${HELPER_PY}" check-core-deps "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/crates/frob-core/Cargo.toml"
e2e_assert_eq "core_deps_l5_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "core_deps_l5_ok" "/ok" "true"

e2e_cmd --name "verify_cert_zero_deps" -- \
  python3 "${HELPER_PY}" check-cert-deps "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/crates/frob-cert/Cargo.toml"
e2e_assert_eq "cert_zero_deps_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "cert_zero_deps_ok" "/ok" "true"

e2e_cmd --name "verify_m1_contract_symbols" -- \
  python3 "${HELPER_PY}" check-m1-src "${E2E_REPO_ROOT}"
e2e_assert_eq "m1_symbols_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "m1_symbols_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "1" ]; then
  e2e_step "stage2_fast_offline_skip" "Fast offline mode: Cargo.toml static L-5 and zero-dep checks passed; cargo tree/test delegated to central orchestrator"
  e2e_assert_eq "fast_offline_static_complete" "1" "1"
  exit 0
fi

e2e_step "stage2_cargo_tree_frob_cert" "Confirm cargo tree --locked --offline -p frob-cert has strictly zero external dependencies"
e2e_cmd --name "cargo_tree_frob_cert" -- \
  cargo tree --locked --offline --manifest-path "${MANIFEST}" -p frob-cert --depth 1
e2e_assert_eq "cargo_tree_exit" "${E2E_LAST_EXIT}" "0"
TREE_OUT="${E2E_LAST_STDOUT}"

e2e_cmd --name "verify_cargo_tree_single_root" -- \
  python3 "${HELPER_PY}" check-cargo-tree "${E2E_REPO_ROOT}" "${TREE_OUT}"
e2e_assert_eq "cargo_tree_check_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "cargo_tree_zero_ext" "/ok" "true"

e2e_step "stage3_m1_contract_tests_and_compile_fail" "Run m1_contract_schemas integration tests and compile_fail doctest via rch cargo"
e2e_cmd --name "cargo_test_m1_contract_schemas" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --test m1_contract_schemas
e2e_assert_eq "m1_contract_schemas_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_doctest_checked_compile_fail" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --doc m1_contracts
e2e_assert_eq "m1_contracts_doctest_exit" "${E2E_LAST_EXIT}" "0"
