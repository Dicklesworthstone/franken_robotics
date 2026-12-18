#!/usr/bin/env bash
# e2e: bead=RCB-17 milestone=M1 labels=m1,reality-check,conformal,crc,martingale,ground,arena,alien-math,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=cal-test-leak,shift-ignored
#
# Self-contained STD-E2E stage script for RCB-17 (Lever M11: Mondrian Conformal Risk Control
# with <30 bucket parent-phylum merge + split-boundary leakage guard in frob-arena + online
# Conformal Martingale exchangeability surveillance emitting reality: no-claim in frob-ground).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_17_mondrian_crc" "RCB-17" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_17_mondrian_crc.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb17.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    files = [
        repo / "crates/frob-arena/src/study/mondrian_crc.rs",
        repo / "crates/frob-ground/src/reality_crc.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "serde"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    assert "MIN_STRATUM_CALIBRATION_SIZE" in files[0].read_text(encoding="utf-8")
    assert "SplitBoundaryLeakage" in files[0].read_text(encoding="utf-8")
    assert "ShiftAbstainNoClaim" in files[1].read_text(encoding="utf-8")
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-split-disjoint":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    overlap = set(p.get("cal_ids", [])) & set(p.get("test_ids", []))
    if overlap:
        print(json.dumps({"ok": False, "error": "split-boundary-leakage", "overlap": sorted(overlap)}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-shift-abstain":
    p = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if p.get("martingale_wealth", 0.0) >= p.get("threshold", 20.0) and p.get("reality_line") != "no-claim":
        print(json.dumps({"ok": False, "error": "shift-ignored-without-no-claim"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cal-test-leak"; then
  e2e_step "plant_cal_test_leak" "Plant overlapping episode ID between calibration and test sets (must fail)"
  cat > "${E2E_WORK_DIR}/leak.json" <<'JSON'
{"cal_ids":["ep-1","ep-2","ep-3"],"test_ids":["ep-9","ep-2"]}
JSON
  e2e_cmd --name "verify_split_cal-test-leak" -- \
    python3 "${HELPER_PY}" check-split-disjoint "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/leak.json"
  e2e_assert_eq "split_ok_cal-test-leak" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "shift-ignored"; then
  e2e_step "plant_shift_ignored" "Plant martingale alarm ignored without reality: no-claim abstention (must fail)"
  cat > "${E2E_WORK_DIR}/shift.json" <<'JSON'
{"martingale_wealth":120.0,"threshold":20.0,"reality_line":"calibrated-estimated"}
JSON
  e2e_cmd --name "verify_shift_shift-ignored" -- \
    python3 "${HELPER_PY}" check-shift-abstain "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/shift.json"
  e2e_assert_eq "shift_ok_shift-ignored" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb17-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_crc_and_martingale" "Verify Mondrian CRC and Conformal Martingale sources obey L-5/L-7"
e2e_assert_file "crc_src" "${E2E_REPO_ROOT}/crates/frob-arena/src/study/mondrian_crc.rs"
e2e_assert_file "crc_test" "${E2E_REPO_ROOT}/crates/frob-arena/tests/mondrian_crc_validity.rs"
e2e_assert_file "ground_crc_src" "${E2E_REPO_ROOT}/crates/frob-ground/src/reality_crc.rs"
e2e_assert_file "ground_crc_test" "${E2E_REPO_ROOT}/crates/frob-ground/tests/reality_martingale_shift.rs"

e2e_cmd --name "verify_rcb17_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb17_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb17_sources_ok" "/ok" "true"

e2e_step "stage2_cargo_crc_and_martingale_tests" "Run frob-arena mondrian_crc_validity and frob-ground reality_martingale_shift via rch cargo"
e2e_cmd --name "cargo_test_mondrian_crc" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-arena --test mondrian_crc_validity
e2e_assert_eq "mondrian_crc_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_reality_martingale" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-ground --test reality_martingale_shift
e2e_assert_eq "reality_martingale_exit" "${E2E_LAST_EXIT}" "0"
