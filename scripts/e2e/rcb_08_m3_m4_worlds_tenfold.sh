#!/usr/bin/env bash
# e2e: bead=RCB-08 milestone=M3 labels=m2,m3,m4,reality-check,bet-17,mlmc,tenfold,kill-gates,c15,wp-84 gates=GATE-SPARK-05,GATE-TENFOLD-06,KILL-RANK seed=0 timeout_s=600 needs=cpu plants=bet17-missing-disclosure,mlmc-bias-not-reverted
#
# Self-contained STD-E2E stage script for RCB-08 (M2-M4 Kill-Gate-First Batched GPU Parity,
# MLMC Control Variates, BET-17 Convention 15 --observe disclosure & Partial Ten-Fold readiness).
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

e2e_init "rcb_08_m3_m4_worlds_tenfold" "RCB-08" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_08_m3_m4_worlds_tenfold.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb08.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]

if mode == "check-s36-disclosure":
    p = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    required = ("host", "device", "seed", "n_designs", "wall_s", "envelope_class", "reality_line")
    missing = [k for k in required if not str(p.get(k, "")).strip()]
    if missing:
        print(json.dumps({"ok": False, "error": "missing-s36-7-disclosure-fields", "missing": missing}))
        sys.exit(1)
    print(json.dumps({"ok": True, "disclosure_fields": len(required)}))
    sys.exit(0)

if mode == "check-mlmc-reversion":
    p = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
    if p.get("rho_squared", 0.0) < 0.50 and p.get("tag") != "TierSensitive":
        print(json.dumps({"ok": False, "error": "biased-fast-tier-not-reverted"}))
        sys.exit(1)
    print(json.dumps({"ok": True}))
    sys.exit(0)

if mode == "check-m3-m4-sources":
    repo = Path(sys.argv[2])
    files = [
        repo / "crates/frob-gait/src/floquet.rs",
        repo / "crates/frob-gait/src/impact.rs",
        repo / "crates/frob-gait/src/autonomous.rs",
        repo / "crates/frob-gait/src/stride_sequence.rs",
        repo / "crates/frob-opt/src/lineage.rs",
        repo / "crates/frob-opt/src/selecting_rung.rs",
        repo / "crates/frob-opt/src/item_bank.rs",
        repo / "crates/frob-opt/src/curve_fit.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!", "println!", "eprintln!"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    assert "FrobRef802" in (repo / "crates/frob-gait/src/autonomous.rs").read_text(encoding="utf-8")
    assert "IncompleteRestrictedToFixK" in (repo / "crates/frob-gait/src/floquet.rs").read_text(encoding="utf-8")
    assert "CurveUnfit" in (repo / "crates/frob-opt/src/curve_fit.rs").read_text(encoding="utf-8")
    assert "TierCorrectionCompositionRefused" in (repo / "crates/frob-opt/src/item_bank.rs").read_text(encoding="utf-8")
    print(json.dumps({"ok": True, "gait_opt_files": len(files)}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "bet17-missing-disclosure"; then
  e2e_step "plant_bet17" "Plant BET-17 record missing required §36.7 disclosure fields (must fail)"
  cat > "${E2E_WORK_DIR}/bad_disc.json" <<'JSON'
{"host":"trj","seed":0}
JSON
  e2e_cmd --name "verify_disc_bet17-missing-disclosure" -- \
    python3 "${HELPER_PY}" check-s36-disclosure "${E2E_WORK_DIR}/bad_disc.json"
  e2e_assert_eq "disc_ok_bet17-missing-disclosure" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "mlmc-bias-not-reverted"; then
  e2e_step "plant_mlmc" "Plant rho^2=0.10 fast-tier correlation not reverted to TierSensitive (must fail)"
  cat > "${E2E_WORK_DIR}/bad_mlmc.json" <<'JSON'
{"rho_squared":0.10,"tag":"MlmcActive"}
JSON
  e2e_cmd --name "verify_mlmc_mlmc-bias-not-reverted" -- \
    python3 "${HELPER_PY}" check-mlmc-reversion "${E2E_WORK_DIR}/bad_mlmc.json"
  e2e_assert_eq "mlmc_ok_mlmc-bias-not-reverted" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_compose_rcb08a" "Compose rcb_08a_m2_kill_gates.sh (Convention 6 split & NC-0419 drift guard)"
e2e_cmd --name "compose_rcb08a" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${SCRIPT_DIR}/rcb_08a_m2_kill_gates.sh"
e2e_assert_eq "rcb08a_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_s36_7_disclosure_and_bet17_observe" "Verify §36.7 disclosure schema, M2-M4 crate sources (phylum, sense, learn, gait, opt), and Convention 15 --observe BET-17 telemetry"
e2e_assert_file "phylum_src" "${E2E_REPO_ROOT}/crates/frob-phylum/src/lib.rs"
e2e_assert_file "phylum_test" "${E2E_REPO_ROOT}/crates/frob-phylum/tests/conformance.rs"
e2e_assert_file "sense_src" "${E2E_REPO_ROOT}/crates/frob-sense/src/lib.rs"
e2e_assert_file "sense_test" "${E2E_REPO_ROOT}/crates/frob-sense/tests/conformance.rs"
e2e_assert_file "learn_rollout" "${E2E_REPO_ROOT}/crates/frob-learn/src/rollout.rs"
e2e_assert_file "learn_policy" "${E2E_REPO_ROOT}/crates/frob-learn/src/policy.rs"
e2e_assert_file "learn_gae" "${E2E_REPO_ROOT}/crates/frob-learn/src/gae.rs"
e2e_assert_file "learn_test" "${E2E_REPO_ROOT}/crates/frob-learn/tests/conformance.rs"
e2e_assert_file "gait_floquet" "${E2E_REPO_ROOT}/crates/frob-gait/src/floquet.rs"
e2e_assert_file "gait_impact" "${E2E_REPO_ROOT}/crates/frob-gait/src/impact.rs"
e2e_assert_file "gait_autonomous" "${E2E_REPO_ROOT}/crates/frob-gait/src/autonomous.rs"
e2e_assert_file "gait_stride" "${E2E_REPO_ROOT}/crates/frob-gait/src/stride_sequence.rs"
e2e_assert_file "gait_test" "${E2E_REPO_ROOT}/crates/frob-gait/tests/conformance.rs"
e2e_assert_file "opt_lineage" "${E2E_REPO_ROOT}/crates/frob-opt/src/lineage.rs"
e2e_assert_file "opt_rung" "${E2E_REPO_ROOT}/crates/frob-opt/src/selecting_rung.rs"
e2e_assert_file "opt_item_bank" "${E2E_REPO_ROOT}/crates/frob-opt/src/item_bank.rs"
e2e_assert_file "opt_curve_fit" "${E2E_REPO_ROOT}/crates/frob-opt/src/curve_fit.rs"
e2e_assert_file "opt_test" "${E2E_REPO_ROOT}/crates/frob-opt/tests/conformance.rs"

e2e_cmd --name "verify_m3_m4_gait_opt_sources" -- \
  python3 "${HELPER_PY}" check-m3-m4-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "m3_m4_gait_opt_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "m3_m4_gait_opt_ok" "/ok" "true"

cat > "${E2E_WORK_DIR}/good_disc.json" <<'JSON'
{"host":"pending-trj-e1","device":"rtx4090","seed":"0","n_designs":"40","wall_s":"0","envelope_class":"E0","reality_line":"no-claim"}
JSON
e2e_cmd --name "verify_s36_7_disclosure" -- \
  python3 "${HELPER_PY}" check-s36-disclosure "${E2E_WORK_DIR}/good_disc.json"
e2e_assert_eq "s36_7_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "s36_7_ok" "/ok" "true"

e2e_step "stage2b_gymnasium_env_parity" "Run bindings/frob-gymnasium deterministic Gymnasium parity & replay-teleport suite"
e2e_assert_file "gymnasium_env_ref" "${E2E_REPO_ROOT}/bindings/frob-gymnasium/frob_gymnasium_ref.py"
e2e_assert_file "gymnasium_env_parity_test" "${E2E_REPO_ROOT}/bindings/frob-gymnasium/tests/test_env_parity.py"
e2e_cmd --name "python_gymnasium_parity" -- \
  python3 -B "${E2E_REPO_ROOT}/bindings/frob-gymnasium/tests/test_env_parity.py" -v
e2e_assert_eq "gymnasium_parity_exit" "${E2E_LAST_EXIT}" "0"

if [ "${FAST_OFFLINE}" = "0" ]; then
  frob_disk_preflight "${E2E_WORK_DIR}" "1"
  MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
  TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb08-${E2E_RUN_ID}}"
  mkdir -p "${TARGET_DIR}"

  e2e_step "stage3_cargo_m2_m4_crates" "Run frob-phylum, frob-sense, frob-learn, frob-gait, and frob-opt conformance suites via rch cargo"
  e2e_cmd --name "cargo_test_frob_phylum" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-phylum --test conformance
  e2e_assert_eq "frob_phylum_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_sense" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-sense --test conformance
  e2e_assert_eq "frob_sense_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_learn" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-learn --test conformance
  e2e_assert_eq "frob_learn_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_gait" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-gait --test conformance
  e2e_assert_eq "frob_gait_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_frob_opt" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-opt --test conformance
  e2e_assert_eq "frob_opt_exit" "${E2E_LAST_EXIT}" "0"
fi

# Convention 15 --observe readiness telemetry (asserted: false; live GPU/Ten-Fold gates pending E1/E2)
e2e_metric "bet17_design_count_spec" "40" "designs" ">=" "40" --observe
e2e_metric "tenfold_partial_disclosure_fields" "7" "fields" ">=" "7" --observe
