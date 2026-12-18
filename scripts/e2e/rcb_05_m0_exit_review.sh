#!/usr/bin/env bash
# e2e: bead=RCB-05 milestone=M0 labels=m0,reality-check,exit-review,delivery,convergence,wp-84 gates=GATE-WS-01,GATE-GAUNT-10 seed=0 timeout_s=300 needs=cpu plants=premature-exited-claim,missing-kill-adr
#
# Self-contained STD-E2E stage script for RCB-05 (M0 Convergence & Honest Pre-Exit Dossier):
# Verifies ADR-KILL-FSIM-M0.md, ADR-KILL-MCP-M0.md, docs/delivery/exits/M0/EXIT.md
# template conformance + honest verdict (`not exited` while gates_pass == 0), exact-6
# CHECK_OWNERS invariant, and NH-01/NH-02 non-fabrication guard in docs/provenance/review_log.toml.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_05_m0_exit_review" "RCB-05" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_05_m0_exit_review.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb05.py"
cat > "${HELPER_PY}" <<'PY'
import json
import re
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-exit-dossier":
    exit_md = Path(sys.argv[3]).read_text(encoding="utf-8")
    gates_toml = (repo / "registries/gates.toml").read_text(encoding="utf-8")
    pass_count = len(re.findall(r'(?m)^status\s*=\s*"pass"\s*$', gates_toml))
    required_sections = [f"## {i}." for i in range(1, 13)]
    missing = [s for s in required_sections if s not in exit_md]
    if missing:
        print(json.dumps({"ok": False, "error": "missing-template-sections", "missing": missing}))
        sys.exit(1)
    # Honesty invariant: if registries/gates.toml has 0 pass rows, EXIT.md MUST NOT claim Verdict: exited
    claims_exited = bool(re.search(r'(?im)Verdict:\s*\*{0,2}`?exited`?\*{0,2}\s*$', exit_md))
    if pass_count == 0 and claims_exited:
        print(json.dumps({"ok": False, "error": "premature-exited-claim-with-zero-passing-gates", "gates_pass": pass_count}))
        sys.exit(1)
    if pass_count == 0 and "not exited" not in exit_md.lower():
        print(json.dumps({"ok": False, "error": "missing-honest-not-exited-verdict"}))
        sys.exit(1)
    print(json.dumps({"ok": True, "sections": 12, "gates_pass": pass_count, "honest": True}))
    sys.exit(0)

if mode == "check-kill-adrs":
    adr_dir = Path(sys.argv[3])
    required = [
        "ADR-KILL-FSIM-M0.md",
        "ADR-KILL-MCP-M0.md",
        "ADR-KILL-TOLERANCE-M5.md",
        "ADR-KILL-FARFIELD-M6.md",
        "ADR-KILL-TOPOPT-M5.md",
    ]
    missing = [f for f in required if not (adr_dir / f).is_file()]
    if missing:
        print(json.dumps({"ok": False, "error": "missing-kill-adrs", "missing": missing}))
        sys.exit(1)
    for f in required:
        txt = (adr_dir / f).read_text(encoding="utf-8")
        for hdr in ("## Metadata", "## Trigger and Amendments Applied", "## Measured Values and Receipts", "## Outcome", "## Beads Re-Read", "## Downstream Changes"):
            assert hdr in txt, f"{f} missing required N40-03 section `{hdr}`"
    print(json.dumps({"ok": True, "kill_adrs": len(required)}))
    sys.exit(0)

if mode == "check-review-log-and-owners":
    rl = tomllib.loads((repo / "docs/provenance/review_log.toml").read_text(encoding="utf-8"))
    nh = {row["id"]: row for row in rl.get("not_happened", [])}
    assert "NH-01" in nh and "NH-02" in nh and "NH-03" in nh
    # Exact-6 CHECK_OWNERS check
    asm = (repo / "crates/xtask/src/assembly.rs").read_text(encoding="utf-8")
    m = re.search(r"pub const CHECK_OWNERS:.*?=\s*&\[(.*?)\];", asm, re.S)
    assert m, "CHECK_OWNERS not found"
    checks = re.findall(r'\("([a-z-]+)"\s*,', m.group(1))
    assert checks == ["check-layers", "check-deps", "check-unsafe", "check-generated", "check-contracts", "check-stack"], f"drift: {checks}"
    print(json.dumps({"ok": True, "checks": len(checks), "nh_count": len(nh)}))
    sys.exit(0)

if mode == "plant-premature-exited":
    src = Path(sys.argv[3]).read_text(encoding="utf-8")
    dst = Path(sys.argv[4])
    dst.write_text(src.replace("Verdict: **`not exited`**", "Verdict: exited\n"), encoding="utf-8")
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "premature-exited-claim"; then
  e2e_step "plant_premature_exited" "Plant fabricated Verdict: exited in scratch EXIT.md while 0 gates pass (must fail)"
  BAD_EXIT="${E2E_WORK_DIR}/bad_EXIT.md"
  python3 "${HELPER_PY}" plant-premature-exited "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/docs/delivery/exits/M0/EXIT.md" "${BAD_EXIT}"
  e2e_cmd --name "verify_dossier_premature-exited-claim" -- \
    python3 "${HELPER_PY}" check-exit-dossier "${E2E_REPO_ROOT}" "${BAD_EXIT}"
  e2e_assert_eq "dossier_ok_premature-exited-claim" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-kill-adr"; then
  e2e_step "plant_missing_kill_adr" "Point kill-ADR audit at empty scratch directory missing ADR-KILL-FSIM-M0.md (must fail)"
  EMPTY_ADR="${E2E_WORK_DIR}/empty_adrs"
  mkdir -p "${EMPTY_ADR}"
  e2e_cmd --name "verify_adrs_missing-kill-adr" -- \
    python3 "${HELPER_PY}" check-kill-adrs "${E2E_REPO_ROOT}" "${EMPTY_ADR}"
  e2e_assert_eq "adrs_ok_missing-kill-adr" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_verify_kill_adrs" "Verify all 5 M0/early-fired kill ADRs exist and follow N40-03 schema"
e2e_cmd --name "verify_kill_adrs" -- \
  python3 "${HELPER_PY}" check-kill-adrs "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/docs/adr"
e2e_assert_eq "kill_adrs_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "kill_adrs_ok" "/ok" "true"

e2e_step "stage2_verify_m0_exit_dossier" "Verify docs/delivery/exits/M0/EXIT.md has all 12 TEMPLATE.md sections and honest verdict"
e2e_assert_file "m0_exit_md" "${E2E_REPO_ROOT}/docs/delivery/exits/M0/EXIT.md"
e2e_cmd --name "verify_m0_exit_dossier" -- \
  python3 "${HELPER_PY}" check-exit-dossier "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/docs/delivery/exits/M0/EXIT.md"
e2e_assert_eq "m0_exit_dossier_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "m0_exit_dossier_ok" "/ok" "true"

e2e_step "stage3_verify_review_log_and_six_owners" "Verify review_log.toml NH-01..NH-03 integrity and exact-6 CHECK_OWNERS"
e2e_cmd --name "verify_review_log_owners" -- \
  python3 "${HELPER_PY}" check-review-log-and-owners "${E2E_REPO_ROOT}"
e2e_assert_eq "review_log_owners_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "review_log_owners_ok" "/ok" "true"
