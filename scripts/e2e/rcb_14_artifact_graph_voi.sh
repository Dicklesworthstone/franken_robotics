#!/usr/bin/env bash
# e2e: bead=RCB-14 milestone=M1 labels=m1,reality-check,artifact-graph,assurance-ladder,galaxy-brain,voi,explainability,alien-artifact,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=forged-tier-d,missing-gb-field
#
# Self-contained STD-E2E stage script for RCB-14 (Lever M17: Unified Proof-Carrying
# Artifact Graph §0.7/§0.11/§0.19 Assurance Ladder A-E + --explain-level 0..3
# Galaxy-Brain Transparency Cards + Bayesian VOI(probe) engine with 256-particle
# minimax-regret fallback).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_14_artifact_graph_voi" "RCB-14" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_14_artifact_graph_voi.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb14.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    files = [
        repo / "crates/frob-core/src/artifact_graph.rs",
        repo / "crates/frob-core/src/voi_probe.rs",
        repo / "crates/frob-cli/src/galaxy_brain.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!", "dbg!", "serde"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    ag = files[0].read_text(encoding="utf-8")
    for sym in ("TierA", "TierB", "TierC", "TierD", "TierE", "ArtifactGraphNode", "ReproPackRef", "UnverifiedTierPromotion", "requires_offline_receipt"):
        assert sym in ag, f"missing `{sym}` in artifact_graph.rs"
    voi = files[1].read_text(encoding="utf-8")
    for sym in ("VoiBudget", "max_particles", "MinimaxRegretFallback", "rank_probes", "voi_per_cost"):
        assert sym in voi, f"missing `{sym}` in voi_probe.rs"
    gb = files[2].read_text(encoding="utf-8")
    for sym in ("ExplainLevel", "GalaxyBrainCard", "from_wire_envelope", "equation", "substituted_values", "intuition", "validity_assumptions", "what_would_change_decision"):
        assert sym in gb, f"missing `{sym}` in galaxy_brain.rs"
    cli_main = (repo / "crates/frob-cli/src/main.rs").read_text(encoding="utf-8")
    for sym in ("--explain-level", "GalaxyBrainCard::from_wire_envelope", "ExplainLevel::parse_str"):
        assert sym in cli_main, f"missing `{sym}` in frob-cli main.rs"
    print(json.dumps({"ok": True, "files_checked": len(files) + 1}))
    sys.exit(0)

if mode == "check-tier-d-receipt":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    tier = payload.get("tier")
    receipt = (payload.get("verify_receipt_hex") or "").strip()
    if tier in ("TierD", "TierE") and len(receipt) != 64:
        print(json.dumps({"ok": False, "error": "missing-offline-verify-receipt", "tier": tier}))
        sys.exit(1)
    print(json.dumps({"ok": True, "tier": tier}))
    sys.exit(0)

if mode == "check-gb-level2":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    required = ("equation", "substituted_values", "intuition", "validity_assumptions", "what_would_change_decision")
    missing = [k for k in required if not str(payload.get(k, "")).strip()]
    if missing:
        print(json.dumps({"ok": False, "error": "missing-mandatory-galaxy-brain-fields", "missing": missing}))
        sys.exit(1)
    print(json.dumps({"ok": True, "fields": len(required)}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "forged-tier-d"; then
  e2e_step "plant_forged_tier_d" "Plant a forged TierD node lacking frob-verify receipt and require accept (must fail)"
  cat > "${E2E_WORK_DIR}/forged_tier_d.json" <<'JSON'
{"claim_id":"CLM-FORGED","tier":"TierD","verify_receipt_hex":""}
JSON
  e2e_cmd --name "verify_tier_d_forged-tier-d" -- \
    python3 "${HELPER_PY}" check-tier-d-receipt "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/forged_tier_d.json"
  e2e_assert_eq "tier_d_accepted_forged-tier-d" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-gb-field"; then
  e2e_step "plant_missing_gb_field" "Plant a Level-2 Galaxy-Brain card omitting what_would_change_decision (must fail)"
  cat > "${E2E_WORK_DIR}/bad_gb.json" <<'JSON'
{"equation":"a>=b","substituted_values":"2>=1","intuition":"safe","validity_assumptions":"dry","what_would_change_decision":"   "}
JSON
  e2e_cmd --name "verify_gb_card_missing-gb-field" -- \
    python3 "${HELPER_PY}" check-gb-level2 "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bad_gb.json"
  e2e_assert_eq "gb_card_accepted_missing-gb-field" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb14-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_artifact_graph_gb_voi" "Verify RCB-14 sources and tests obey L-5/L-7 and implement Tiers A-E, 5-field Galaxy-Brain, and VOI cap"
e2e_assert_file "artifact_graph_src" "${E2E_REPO_ROOT}/crates/frob-core/src/artifact_graph.rs"
e2e_assert_file "voi_probe_src" "${E2E_REPO_ROOT}/crates/frob-core/src/voi_probe.rs"
e2e_assert_file "galaxy_brain_src" "${E2E_REPO_ROOT}/crates/frob-cli/src/galaxy_brain.rs"
e2e_assert_file "artifact_graph_test" "${E2E_REPO_ROOT}/crates/frob-core/tests/artifact_graph_tiers.rs"
e2e_assert_file "voi_probe_test" "${E2E_REPO_ROOT}/crates/frob-core/tests/voi_probe.rs"
e2e_assert_file "galaxy_brain_test" "${E2E_REPO_ROOT}/crates/frob-cli/tests/galaxy_brain_cards.rs"

e2e_cmd --name "verify_rcb14_sources" -- \
  python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb14_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb14_sources_ok" "/ok" "true"

e2e_step "stage2_cargo_tests_artifact_graph_voi_gb" "Run RCB-14 Rust unit & negative-control suites via rch cargo"
e2e_cmd --name "cargo_test_artifact_graph_and_voi" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --test artifact_graph_tiers --test voi_probe
e2e_assert_eq "artifact_graph_voi_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_galaxy_brain_cards" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-cli --test galaxy_brain_cards --test action_validator_roundtrip
e2e_assert_eq "galaxy_brain_cards_exit" "${E2E_LAST_EXIT}" "0"
