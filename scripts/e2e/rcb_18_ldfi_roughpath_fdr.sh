#!/usr/bin/env bash
# e2e: bead=RCB-18 milestone=M2 labels=m2,reality-check,ldfi,rough-path,fdr,alpha-investing,alien-math,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=fdr-wealth-negative,bonferroni-inversion
#
# Self-contained STD-E2E stage script for RCB-18 (Levers M12 & M16: frob-nemesis
# Provenance-Guided LDFI minimal hitting sets with 64-var Sobol fallback, frob-autopsy
# Level-3 Rough-Path Signatures with Chen & reparam invariance, and frob-arena Foster-Stine
# Online Alpha-Investing FDR Control with Bonferroni-Holm fallback across 100-null-gate streams).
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

e2e_init "rcb_18_ldfi_roughpath_fdr" "RCB-18" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_18_ldfi_roughpath_fdr.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb18.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    alpha = (repo / "crates/frob-arena/src/study/alpha_fdr.rs").read_text(encoding="utf-8")
    ldfi = (repo / "crates/frob-nemesis/src/ldfi.rs").read_text(encoding="utf-8")
    rough = (repo / "crates/frob-autopsy/src/rough_sig.rs").read_text(encoding="utf-8")
    for name, src in (("alpha_fdr.rs", alpha), ("ldfi.rs", ldfi), ("rough_sig.rs", rough)):
        code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "serde"):
            assert tok not in code, f"forbidden token `{tok}` in {name}"
    for sym in ("AlphaInvestingController", "bonferroni_holm_fallback", "exhausted_fallback_active"):
        assert sym in alpha, f"missing `{sym}` in alpha_fdr.rs"
    for sym in ("ldfi_search_faults", "minimal_hitting_sets", "SobolBudgetFallback"):
        assert sym in ldfi, f"missing `{sym}` in ldfi.rs"
    for sym in ("compute_level3_signature", "chen_multiply", "signature_distance"):
        assert sym in rough, f"missing `{sym}` in rough_sig.rs"
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-wealth":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("wealth_after", -1.0) < 0.0:
        print(json.dumps({"ok": False, "error": "negative-alpha-wealth"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-bh":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("rejected_large_p_after_unrejected_small_p", False):
        print(json.dumps({"ok": False, "error": "bonferroni-holm-stepdown-violated"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "fdr-wealth-negative"; then
  e2e_step "plant_neg_wealth" "Plant negative alpha-investing wealth (must fail)"
  cat > "${E2E_WORK_DIR}/bad_w.json" <<'JSON'
{"wealth_after":-0.01}
JSON
  e2e_cmd --name "verify_wealth_fdr-wealth-negative" -- \
    python3 "${HELPER_PY}" check-wealth "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_w.json"
  e2e_assert_eq "wealth_ok_fdr-wealth-negative" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "bonferroni-inversion"; then
  e2e_step "plant_bh_inv" "Plant step-down violation rejecting larger p-value after failing smaller p-value (must fail)"
  cat > "${E2E_WORK_DIR}/bad_bh.json" <<'JSON'
{"rejected_large_p_after_unrejected_small_p":true}
JSON
  e2e_cmd --name "verify_bh_bonferroni-inversion" -- \
    python3 "${HELPER_PY}" check-bh "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_bh.json"
  e2e_assert_eq "bh_ok_bonferroni-inversion" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_static_ldfi_roughpath_fdr" "Verify frob-nemesis LDFI, frob-autopsy Rough-Path signatures, and frob-arena Alpha-Investing FDR sources"
e2e_assert_file "nemesis_ldfi_src" "${E2E_REPO_ROOT}/crates/frob-nemesis/src/ldfi.rs"
e2e_assert_file "nemesis_ldfi_test" "${E2E_REPO_ROOT}/crates/frob-nemesis/tests/ldfi_cutset.rs"
e2e_assert_file "autopsy_rough_src" "${E2E_REPO_ROOT}/crates/frob-autopsy/src/rough_sig.rs"
e2e_assert_file "autopsy_rough_test" "${E2E_REPO_ROOT}/crates/frob-autopsy/tests/rough_sig_chatter.rs"
e2e_assert_file "alpha_fdr_src" "${E2E_REPO_ROOT}/crates/frob-arena/src/study/alpha_fdr.rs"
e2e_assert_file "alpha_fdr_test" "${E2E_REPO_ROOT}/crates/frob-arena/tests/alpha_fdr_null.rs"

e2e_cmd --name "verify_rcb18_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb18_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb18_sources_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb18-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage2_cargo_ldfi_roughpath_fdr" "Run frob-nemesis ldfi_cutset, frob-autopsy rough_sig_chatter, and frob-arena alpha_fdr_null via rch cargo"
  e2e_cmd --name "cargo_test_nemesis_ldfi_cutset" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-nemesis --test ldfi_cutset --test conformance
  e2e_assert_eq "nemesis_ldfi_cutset_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_autopsy_rough_sig" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-autopsy --test rough_sig_chatter --test conformance
  e2e_assert_eq "autopsy_rough_sig_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_alpha_fdr_null" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-arena --test alpha_fdr_null
  e2e_assert_eq "alpha_fdr_null_exit" "${E2E_LAST_EXIT}" "0"
fi
