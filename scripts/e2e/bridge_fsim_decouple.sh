#!/usr/bin/env bash
# e2e: bead=UBR-03 milestone=M0 labels=m0,bridge,frob-verbs,frob-cli,solid seed=0 timeout_s=300 needs=cpu
#
# Verifies frob-verbs and frob-cli default features are decoupled from frob-fsim/referee
# while keeping --features referee opt-in and recording an honest ledger entry.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_fsim_decouple" "UBR-03" "$@"

TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-ubr03-${E2E_RUN_ID}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_manifest_check" "Confirm default features exclude referee in frob-verbs and frob-cli"
e2e_cmd --name "manifest_decouple_check" -- python3 - "${E2E_REPO_ROOT}" <<'PY'
import sys, tomllib
from pathlib import Path

root = Path(sys.argv[1])
verbs = tomllib.loads((root / "crates/frob-verbs/Cargo.toml").read_text())
cli = tomllib.loads((root / "crates/frob-cli/Cargo.toml").read_text())
assert "referee" not in verbs["features"]["default"], verbs["features"]["default"]
assert "referee" in verbs["features"], "referee opt-in feature must remain"
assert "referee" not in cli["features"]["default"], cli["features"]["default"]
assert "referee" in cli["features"], "referee opt-in feature must remain"
ledger = (root / "docs/delivery/kill-fsim/ledger.toml").read_text()
assert "2026-11-29" in ledger, "kill-fsim ledger must record 2026-11-29 status"
print("UBR-03 manifest & ledger check OK")
PY
e2e_assert_eq "manifest_decouple_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_default_build" "Check frob-verbs and frob-cli compile cleanly with default features"
if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "Dry run mode skips remote cargo check execution"
  exit 0
fi

e2e_cmd --name "cargo_check_verbs_cli_default" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo check --offline -j 3 -p frob-verbs -p frob-cli --all-targets
e2e_assert_eq "cargo_check_verbs_cli_default_exit" "${E2E_LAST_EXIT}" "0"
