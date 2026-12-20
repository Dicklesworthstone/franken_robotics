#!/usr/bin/env bash
# e2e: bead=RCB-01 milestone=M0 labels=m0,reality-check,stack,workspace,suite,maxsat,alien-math,solid,wp-84 seed=0 timeout_s=300 needs=cpu plants=none
#
# Self-contained STD-E2E stage script for RCB-01 (Lever M1: 18-Sibling Weighted Partial
# MaxSAT / PubGrub Compatibility-Graph Solver, <2s AST mod completeness pre-check,
# minimal UNSAT-core H^1 obstruction extractor, and deterministic topo-bisect fallback).
# Verifies unit tests, live 18-sibling read-only solve (--solve-stack --pin-only &
# --force-topo-bisect), planted H^1 UNSAT negative control, outside-repo staging, and
# byte-identical Cargo.lock preservation (`git diff --exit-code Cargo.lock`).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_01_stack_solver" "RCB-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_01_stack_solver.sh\n'
  exit 77
fi

e2e_step "stage1_unit_tests" "Run RCB-01 unit and planted H^1 UNSAT negative-control suite (test_fsim_candidate.py)"
e2e_cmd --name "unittest_fsim_candidate" -- \
  python3 "${E2E_REPO_ROOT}/scripts/admission/tests/test_fsim_candidate.py" -v
e2e_assert_eq "unittest_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_live_18_sibling_pin_solve" "Run 18-sibling MaxSAT/H1 solver read-only over franken-stack.lock pins"
e2e_cmd --name "live_solve_stack_pin_only" -- \
  python3 "${E2E_REPO_ROOT}/scripts/admission/fsim_candidate.py" --solve-stack --pin-only --json
e2e_assert_eq "live_solve_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "stack_plan_schema" "/schema" "frob.stack-plan/1"
e2e_assert_json "stack_plan_lock_unchanged" "/protected_lock_sha256_unchanged" "true"
e2e_assert_json "stack_plan_staging_outside_repo" "/depgraph_salt_outside_repo" "true"

PIN_JSON="${E2E_LAST_STDOUT}"
SIB_CNT="$(e2e_get --file "${PIN_JSON}" "/sibling_count")"
AST_REJ="$(e2e_get --file "${PIN_JSON}" "/static_ast_rejected_count")"
e2e_metric "foundation_sibling_count" "${SIB_CNT}" "siblings" "==" "18"
e2e_metric "pin_ast_rejected_count" "${AST_REJ}" "stalks" "==" "0"

# Every module the pinned sources declare is in the pinned commits. The first FD-FSIM pin,
# 08e9195c, lacked two, and the same scan must still report both of them.
cat > "${E2E_WORK_DIR}/verify_pin_cores.py" <<'PY'
import json
import sys
from pathlib import Path

root = Path(sys.argv[2])
sys.path.insert(0, str(root / "scripts/admission"))
import fsim_candidate

with open(sys.argv[1], encoding="utf-8") as stream:
    plan = json.load(stream)
assert plan["sibling_count"] == 18, f"expected 18 siblings, got {plan['sibling_count']}"
kinds = {c["kind"] for c in plan["h1_obstruction_cores"]}
assert not plan["coherent"] and plan["h0_candidate_tuple"] is None
assert "ast-mod-missing" not in kinds, f"a pinned source lacks a declared module: {kinds}"
first = "08e9195c6faea3363377b7fdfb6d6b07f5b552f3"
frankensim = root.parent / "frankensim"
lost = fsim_candidate.module_errors(frankensim, first, fsim_candidate.inventory(frankensim, first))
for module in ("fs-scenario/src/kitchen.rs", "fs-mbd-material/src/lowering_services.rs"):
    assert any(module in error for error in lost), module
assert len(lost) == 2, lost
assert all(plan[key] is None for key in ("cold_s", "warm_s", "peak_rss_mib", "crate_count"))
assert len(plan["upstream_patch_prescriptions"]) >= 1
print(json.dumps({"ok": True, "core_count": len(plan["h1_obstruction_cores"]), "kinds": sorted(kinds)}))
PY

e2e_cmd --name "verify_pin_obstructions" -- \
  python3 "${E2E_WORK_DIR}/verify_pin_cores.py" "${PIN_JSON}" "${E2E_REPO_ROOT}"
e2e_assert_eq "verify_pin_obstructions_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "verify_pin_obstructions_ok" "/ok" "true"

e2e_step "stage3_topo_bisect_fallback_and_lock_immutability" "Verify deterministic topo-bisect fallback and byte-identical Cargo.lock"
e2e_cmd --name "live_solve_topo_bisect" -- \
  python3 "${E2E_REPO_ROOT}/scripts/admission/fsim_candidate.py" --solve-stack --pin-only --force-topo-bisect --json
e2e_assert_eq "topo_bisect_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "topo_bisect_mode" "/solver_mode" "topo-bisect"
e2e_assert_json "topo_bisect_lock_unchanged" "/protected_lock_sha256_unchanged" "true"
e2e_cmd --name "compare_solver_results" -- python3 -c '
import json, sys
plans = []
for path in sys.argv[1:]:
    with open(path, encoding="utf-8") as stream:
        plans.append(json.load(stream))
for key in ("coherent", "h0_candidate_tuple", "h1_obstruction_cores", "weighted_distance"):
    assert plans[0][key] == plans[1][key], key
' "$PIN_JSON" "$E2E_LAST_STDOUT"
e2e_assert_eq "solver_agreement" "$E2E_LAST_EXIT" "0"

e2e_cmd --name "verify_cargo_lock_unchanged" -- \
  git --no-optional-locks -C "${E2E_REPO_ROOT}" diff --exit-code Cargo.lock
e2e_assert_eq "cargo_lock_unchanged_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "verify_stack_lock_unchanged" -- \
  git --no-optional-locks -C "${E2E_REPO_ROOT}" diff --exit-code franken-stack.lock
e2e_assert_eq "stack_lock_unchanged_exit" "${E2E_LAST_EXIT}" "0"
