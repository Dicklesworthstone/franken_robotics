#!/usr/bin/env bash
# e2e: bead=RCB-07E milestone=M1 labels=m1,reality-check,mission,farkas,affine,krawczyk,lemma,frob-cert,solid,wp-84 gates=GATE-LEMMA-04 seed=0 timeout_s=600 needs=cpu plants=tampered-farkas-dual,forged-budget-verdict
#
# Self-contained STD-E2E stage script for RCB-07E (M1 Track E: Comba-Stolfi affine arithmetic,
# Krawczyk interval-Newton contraction, exact-rational Stern-Brocot Farkas dual search with
# honest UnknownBudgetExhausted fallback, AU-05 Provenance bridge, and zero-dep frob-cert).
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

e2e_init "rcb_07e_mission_farkas_gauntlet" "RCB-07E" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_07e_mission_farkas_gauntlet.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb07e.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from fractions import Fraction
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    src = (repo / "crates/frob-mission/src/exact.rs").read_text(encoding="utf-8")
    code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "frob_cert", "frob_lemma", "println!"):
        assert tok not in code, f"forbidden token `{tok}` in exact.rs"
    for sym in ("AffineForm", "krawczyk_step_1d", "stern_brocot_approx", "verify_exact_farkas_witness", "UnknownBudgetExhausted"):
        assert sym in src, f"missing `{sym}` in exact.rs"
    issue = (repo / "crates/frob-lemma/src/issue.rs").read_text(encoding="utf-8")
    issue_code = "\n".join(ln for ln in issue.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "frob_cert", "println!"):
        assert tok not in issue_code, f"forbidden token `{tok}` in issue.rs"
    for sym in ("AuditorAcceptAttestation", "issue_certified_proof_claim", "issue_proved_proof_claim"):
        assert sym in issue, f"missing `{sym}` in issue.rs"
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-farkas":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    y = [Fraction(v) for v in p["y"]]
    a = [Fraction(v) for v in p["a"]]
    b = [Fraction(v) for v in p["b"]]
    if any(v < 0 for v in y) or sum(yi * ai for yi, ai in zip(y, a)) != 0 or sum(yi * bi for yi, bi in zip(y, b)) >= 0:
        print(json.dumps({"ok": False, "error": "invalid-farkas-dual"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-budget-honesty":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("max_evaluations", 1) == 0 and p.get("verdict") != "UnknownBudgetExhausted":
        print(json.dumps({"ok": False, "error": "forged-verdict-on-zero-budget"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "tampered-farkas-dual"; then
  e2e_step "plant_tampered_dual" "Plant tampered Farkas dual violating y^T A = 0 (must fail)"
  cat > "${E2E_WORK_DIR}/bad_dual.json" <<'JSON'
{"y":["2","1"],"a":["1","-1"],"b":["9/10","-12/10"]}
JSON
  e2e_cmd --name "verify_dual_tampered-farkas-dual" -- \
    python3 "${HELPER_PY}" check-farkas "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_dual.json"
  e2e_assert_eq "dual_ok_tampered-farkas-dual" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "forged-budget-verdict"; then
  e2e_step "plant_forged_budget" "Plant Refuted verdict on zero evaluation budget instead of UnknownBudgetExhausted (must fail)"
  cat > "${E2E_WORK_DIR}/bad_budget.json" <<'JSON'
{"max_evaluations":0,"verdict":"Refuted"}
JSON
  e2e_cmd --name "verify_budget_forged-budget-verdict" -- \
    python3 "${HELPER_PY}" check-budget-honesty "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_budget.json"
  e2e_assert_eq "budget_ok_forged-budget-verdict" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb07e-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_mission_and_frob_cert_boundary" "Verify frob-mission exact.rs and frob-lemma issue.rs doorway obey L-1 (zero frob-cert dep)"
e2e_assert_file "mission_exact" "${E2E_REPO_ROOT}/crates/frob-mission/src/exact.rs"
e2e_assert_file "farkas_test" "${E2E_REPO_ROOT}/crates/frob-mission/tests/farkas_rat.rs"
e2e_assert_file "reval_test" "${E2E_REPO_ROOT}/crates/frob-mission/tests/revalidate_bridge.rs"
e2e_assert_file "lemma_issue_doorway" "${E2E_REPO_ROOT}/crates/frob-lemma/src/issue.rs"
e2e_assert_file "cert_roundtrip_test" "${E2E_REPO_ROOT}/crates/frob-conformance/tests/cert_roundtrip.rs"

e2e_cmd --name "verify_mission_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "mission_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "mission_sources_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage2_cargo_mission_farkas_and_revalidate" "Run frob-mission farkas_rat, revalidate_bridge, and frob-conformance cert_roundtrip via rch cargo"
  e2e_cmd --name "cargo_test_mission_farkas" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-mission --test farkas_rat --test revalidate_bridge
  e2e_assert_eq "mission_farkas_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_cert_roundtrip" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-conformance --test cert_roundtrip
  e2e_assert_eq "cert_roundtrip_exit" "${E2E_LAST_EXIT}" "0"
fi
