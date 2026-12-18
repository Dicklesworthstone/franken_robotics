#!/usr/bin/env bash
# e2e: bead=RCB-07D milestone=M1 labels=m1,reality-check,spec,arena,eprocess,mlmc,alien-math,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=biased-fast-tier,inverted-temporal-window
#
# Self-contained STD-E2E stage script for RCB-07D (M1 Track D: frob-analyze 8-stage
# design check, bounded CEGIS repair, explain taxonomy & TDA H_0/H_1 + frob-spec
# requirement AST & 3-valued Kleene evaluator + frob-arena ONS betting e-process
# 1,000-trial A/A null calibration & Giles 2-level MLMC control variates with
# rho^2 < 0.50 tier-sensitive automatic guard).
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

e2e_init "rcb_07d_analyze_spec_arena" "RCB-07D" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07d_analyze_spec_arena.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb07d.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    files = [
        repo / "crates/frob-arena/src/study/eprocess_mlmc.rs",
        repo / "crates/frob-spec/src/ast/mod.rs",
        repo / "crates/frob-spec/src/eval/mod.rs",
        repo / "crates/frob-analyze/src/design_check.rs",
        repo / "crates/frob-analyze/src/cegis_repair.rs",
        repo / "crates/frob-analyze/src/explain.rs",
        repo / "crates/frob-analyze/src/tda_reach.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    assert "MIN_MLMC_RHO_SQUARED" in files[0].read_text(encoding="utf-8")
    assert "TierSensitive" in files[0].read_text(encoding="utf-8")
    assert "CEGIS_MAX_ITERS" in files[4].read_text(encoding="utf-8")
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-mlmc-guard":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("rho_squared", 0.0) < 0.50 and p.get("tag") == "MlmcActive":
        print(json.dumps({"ok": False, "error": "uncorrelated-fast-tier-not-dropped"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-window":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("start_tick", 0) > p.get("end_tick", 0):
        print(json.dumps({"ok": False, "error": "inverted-temporal-window"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "biased-fast-tier"; then
  e2e_step "plant_biased_fast" "Plant rho^2=0.12 fast tier marked MlmcActive instead of TierSensitive (must fail)"
  cat > "${E2E_WORK_DIR}/bad_mlmc.json" <<'JSON'
{"rho_squared":0.12,"tag":"MlmcActive"}
JSON
  e2e_cmd --name "verify_mlmc_biased-fast-tier" -- \
    python3 "${HELPER_PY}" check-mlmc-guard "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_mlmc.json"
  e2e_assert_eq "mlmc_ok_biased-fast-tier" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "inverted-temporal-window"; then
  e2e_step "plant_inverted_window" "Plant inverted Always[5, 2] temporal window (must fail)"
  cat > "${E2E_WORK_DIR}/bad_win.json" <<'JSON'
{"start_tick":5,"end_tick":2}
JSON
  e2e_cmd --name "verify_win_inverted-temporal-window" -- \
    python3 "${HELPER_PY}" check-window "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_win.json"
  e2e_assert_eq "win_ok_inverted-temporal-window" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_static_spec_and_arena" "Verify frob-analyze, frob-spec AST/eval, and frob-arena ONS/MLMC sources"
e2e_assert_file "analyze_check" "${E2E_REPO_ROOT}/crates/frob-analyze/src/design_check.rs"
e2e_assert_file "analyze_cegis" "${E2E_REPO_ROOT}/crates/frob-analyze/src/cegis_repair.rs"
e2e_assert_file "analyze_explain" "${E2E_REPO_ROOT}/crates/frob-analyze/src/explain.rs"
e2e_assert_file "analyze_tda" "${E2E_REPO_ROOT}/crates/frob-analyze/src/tda_reach.rs"
e2e_assert_file "analyze_test" "${E2E_REPO_ROOT}/crates/frob-analyze/tests/design_check.rs"
e2e_assert_file "spec_ast" "${E2E_REPO_ROOT}/crates/frob-spec/src/ast/mod.rs"
e2e_assert_file "spec_eval" "${E2E_REPO_ROOT}/crates/frob-spec/src/eval/mod.rs"
e2e_assert_file "spec_test" "${E2E_REPO_ROOT}/crates/frob-spec/tests/ast_eval.rs"
e2e_assert_file "arena_ep" "${E2E_REPO_ROOT}/crates/frob-arena/src/study/eprocess_mlmc.rs"
e2e_assert_file "arena_ep_test" "${E2E_REPO_ROOT}/crates/frob-arena/tests/eprocess_mlmc.rs"

e2e_cmd --name "verify_rcb07d_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb07d_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb07d_sources_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb07d-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage2_cargo_spec_and_arena_tests" "Run frob-analyze, frob-spec ast_eval, and frob-arena eprocess_mlmc via rch cargo"
  e2e_cmd --name "cargo_test_analyze_design_check" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-analyze --test design_check --test conformance
  e2e_assert_eq "analyze_design_check_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_spec_ast_eval" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-spec --test ast_eval
  e2e_assert_eq "spec_ast_eval_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_arena_eprocess_mlmc" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-arena --test eprocess_mlmc
  e2e_assert_eq "arena_eprocess_mlmc_exit" "${E2E_LAST_EXIT}" "0"
fi
