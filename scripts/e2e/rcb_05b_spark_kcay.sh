#!/usr/bin/env bash
# e2e: bead=RCB-05B milestone=M0 labels=m0,reality-check,spark,cuda,metal,derive,frob-verify,soa,extreme-opt,alien-artifact,parallel-track,solid,wp-84 gates=GATE-SPARK-00,GATE-LEMMA-00 seed=0 timeout_s=600 needs=cpu plants=soa-alignment-drift,nc-0414-reordered-sum
#
# Self-contained STD-E2E stage script for RCB-05B (Lever M9: 64-byte aligned SoA K-cay-step
# batch-CPU kernel + fixed-shape binary pairwise reduction trees + zero-dep frob-cert
# offline verification boundary).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_05b_spark_kcay" "RCB-05B" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_05b_spark_kcay.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb05b.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-kir-sources":
    soa = Path(sys.argv[3]).read_text(encoding="utf-8")
    red = Path(sys.argv[4]).read_text(encoding="utf-8")
    for name, txt in (("soa_layout.rs", soa), ("pairwise_reduce.rs", red)):
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "mul_add", "println!", "eprintln!"):
            assert tok not in code, f"forbidden token `{tok}` in {name}"
    if "align(64)" not in soa:
        print(json.dumps({"ok": False, "error": "missing-64-byte-soa-alignment"}))
        sys.exit(1)
    for sym in ("pairwise_sum_f32", "pairwise_sum_f64", "tiled_pairwise_sum_f32", "reversed_linear_sum_f32"):
        assert sym in red, f"missing `{sym}` in pairwise_reduce.rs"
    print(json.dumps({"ok": True, "align_bytes": 64}))
    sys.exit(0)

if mode == "check-nc0414-determinism":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if payload.get("tree_bits") != payload.get("observed_bits"):
        print(json.dumps({"ok": False, "error": "nc-0414-reduction-bit-drift"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "soa-alignment-drift"; then
  e2e_step "plant_soa_alignment_drift" "Plant align(16) instead of align(64) in scratch soa_layout.rs (must fail)"
  BAD_SOA="${E2E_WORK_DIR}/bad_soa_layout.rs"
  python3 -c 'import pathlib, sys; s = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8"); pathlib.Path(sys.argv[2]).write_text(s.replace("align(64)", "align(16)"), encoding="utf-8")' \
    "${E2E_REPO_ROOT}/crates/frob-kir/src/soa_layout.rs" "${BAD_SOA}"
  e2e_cmd --name "verify_kir_soa-alignment-drift" -- \
    python3 "${HELPER_PY}" check-kir-sources "${E2E_REPO_ROOT}" "${BAD_SOA}" "${E2E_REPO_ROOT}/crates/frob-kir/src/pairwise_reduce.rs"
  e2e_assert_eq "kir_ok_soa-alignment-drift" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "nc-0414-reordered-sum"; then
  e2e_step "plant_nc_0414_reordered_sum" "Plant mismatched bit pattern from reordered/contracted reduction (must fail)"
  cat > "${E2E_WORK_DIR}/bad_sum.json" <<'JSON'
{"tree_bits":"0x40c00000","observed_bits":"0x40800000"}
JSON
  e2e_cmd --name "verify_sum_nc-0414-reordered-sum" -- \
    python3 "${HELPER_PY}" check-nc0414-determinism "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_sum.json"
  e2e_assert_eq "sum_ok_nc-0414-reordered-sum" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb05b-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_kir_m9" "Verify Lever M9 64-byte SoA + pairwise reduction sources, all 4 M0 Spark fixtures (NC-0414/0415/0421/0422), ADR-KILL-METAL-M2, and derive/frob-derive annex"
e2e_assert_file "soa_layout_src" "${E2E_REPO_ROOT}/crates/frob-kir/src/soa_layout.rs"
e2e_assert_file "pairwise_reduce_src" "${E2E_REPO_ROOT}/crates/frob-kir/src/pairwise_reduce.rs"
e2e_assert_file "kcay_parity_test" "${E2E_REPO_ROOT}/crates/frob-kir/tests/k_cay_step_parity.rs"
e2e_assert_file "nc0414_fixture" "${E2E_REPO_ROOT}/fixtures/spark/nc_0414_prelude_contraction_on.toml"
e2e_assert_file "nc0415_fixture" "${E2E_REPO_ROOT}/fixtures/spark/nc_0415_fused_contraction_detector.toml"
e2e_assert_file "nc0421_fixture" "${E2E_REPO_ROOT}/fixtures/spark/nc_0421_missing_fingerprint_field.toml"
e2e_assert_file "nc0422_fixture" "${E2E_REPO_ROOT}/fixtures/spark/nc_0422_bare_f32_strict_predicate.toml"
e2e_assert_file "adr_kill_metal_m2" "${E2E_REPO_ROOT}/docs/adr/ADR-KILL-METAL-M2.md"
e2e_assert_file "frob_derive_manifest" "${E2E_REPO_ROOT}/derive/frob-derive/Cargo.toml"
e2e_assert_file "frob_derive_lock" "${E2E_REPO_ROOT}/derive/frob-derive/Cargo.lock"
e2e_assert_file "frob_derive_codegen_test" "${E2E_REPO_ROOT}/derive/frob-derive/tests/codegen.rs"

e2e_cmd --name "verify_kir_sources" -- \
  python3 "${HELPER_PY}" check-kir-sources "${E2E_REPO_ROOT}" \
    "${E2E_REPO_ROOT}/crates/frob-kir/src/soa_layout.rs" \
    "${E2E_REPO_ROOT}/crates/frob-kir/src/pairwise_reduce.rs"
e2e_assert_eq "kir_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "kir_sources_ok" "/ok" "true"

e2e_step "stage2_cargo_kcay_parity" "Run frob-kir k_cay_step_parity test suite via rch cargo"
e2e_cmd --name "cargo_test_kcay_parity" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-kir --test k_cay_step_parity
e2e_assert_eq "kcay_parity_exit" "${E2E_LAST_EXIT}" "0"
