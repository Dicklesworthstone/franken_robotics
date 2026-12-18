#!/usr/bin/env bash
# e2e: bead=RCB-20 milestone=M2 labels=m2,reality-check,raptorq,merkle,por,chronicle,legal,alien-graveyard,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=unrepairable-10pct-loss,missing-legal-clearance
#
# Self-contained STD-E2E stage script for RCB-20 (Lever M15 Recipe A: Clean-room GF(256)
# Cauchy MDS 2% self-healing repair + O(log N) BLAKE3 Merkle PoR + docs/provenance/LEGAL.md).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_20_raptorq_por" "RCB-20" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_20_raptorq_por.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb20.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    src = (repo / "crates/frob-core/src/raptorq_por.rs").read_text(encoding="utf-8")
    code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
    for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "serde"):
        assert tok not in code, f"forbidden token `{tok}` in raptorq_por.rs"
    for sym in ("gf_mul", "gf_inv", "ProtectedChunk", "verify_merkle_por", "UnrepairableCorruption"):
        assert sym in src, f"missing `{sym}` in raptorq_por.rs"
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-legal":
    legal = Path(sys.argv[3])
    if not legal.is_file():
        print(json.dumps({"ok": False, "error": "missing-legal-md"}))
        sys.exit(1)
    txt = legal.read_text(encoding="utf-8")
    for needle in ("RFC 6330", "Reed", "Cauchy", "M1", "M15", "M17"):
        if needle not in txt:
            print(json.dumps({"ok": False, "error": "incomplete-legal-md", "missing": needle}))
            sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-corruption-gate":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    if payload.get("corrupted_blocks", 0) > payload.get("max_repairable", 0) and payload.get("silently_accepted", False):
        print(json.dumps({"ok": False, "error": "silent-corruption-accepted"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "unrepairable-10pct-loss"; then
  e2e_step "plant_10pct_loss" "Plant 10% block loss silently accepted despite 2% repair cap (must fail)"
  cat > "${E2E_WORK_DIR}/bad_corrupt.json" <<'JSON'
{"corrupted_blocks":10,"max_repairable":2,"silently_accepted":true}
JSON
  e2e_cmd --name "verify_gate_unrepairable-10pct-loss" -- \
    python3 "${HELPER_PY}" check-corruption-gate "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_corrupt.json"
  e2e_assert_eq "gate_ok_unrepairable-10pct-loss" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-legal-clearance"; then
  e2e_step "plant_missing_legal" "Point LEGAL.md audit at absent scratch file (must fail)"
  e2e_cmd --name "verify_legal_missing-legal-clearance" -- \
    python3 "${HELPER_PY}" check-legal "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/absent_LEGAL.md"
  e2e_assert_eq "legal_ok_missing-legal-clearance" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb20-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_por_and_legal" "Verify clean-room GF(256) MDS / BLAKE3 Merkle PoR sources and docs/provenance/LEGAL.md"
e2e_assert_file "por_src" "${E2E_REPO_ROOT}/crates/frob-core/src/raptorq_por.rs"
e2e_assert_file "por_test" "${E2E_REPO_ROOT}/crates/frob-core/tests/raptorq_por_healing.rs"
e2e_assert_file "legal_md" "${E2E_REPO_ROOT}/docs/provenance/LEGAL.md"

e2e_cmd --name "verify_por_sources" -- python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "por_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "por_sources_ok" "/ok" "true"

e2e_cmd --name "verify_legal_md" -- python3 "${HELPER_PY}" check-legal "${E2E_REPO_ROOT}" "${E2E_REPO_ROOT}/docs/provenance/LEGAL.md"
e2e_assert_eq "legal_md_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "legal_md_ok" "/ok" "true"

e2e_step "stage2_cargo_por_healing_tests" "Run frob-core raptorq_por_healing integration & 10%-loss negative-control suite via rch cargo"
e2e_cmd --name "cargo_test_raptorq_por_healing" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --test raptorq_por_healing
e2e_assert_eq "raptorq_por_healing_exit" "${E2E_LAST_EXIT}" "0"
