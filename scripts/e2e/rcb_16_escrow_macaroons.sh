#!/usr/bin/env bash
# e2e: bead=RCB-16 milestone=M0 labels=m0,reality-check,envelope,escrow,macaroons,calms,security,alien-graveyard,parallel-track,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=none
#
# Self-contained STD-E2E stage script for RCB-16 (Lever M15: Coordination-free Escrow
# Bounded-Counter CRDT + keyed-fs-blake3 Attenuated Macaroons + Convention 14 704->761->701).
# Runs `cargo test -p frob-core --test escrow_macaroon` (4-host escrow conservation,
# CRDT commutativity/idempotence, Macaroon widening/expiry/forgery negative controls,
# C14 refusal precedence, and live compute_envelope.toml fail-closed parsing) through plain
# `cargo` (rch shim) with isolated CARGO_TARGET_DIR and disk preflight.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_16_escrow_macaroons" "RCB-16" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_16_escrow_macaroons.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb16-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_l5_l7_check" "Verify frob-core Cargo.toml has zero new third-party deps and zero unsafe/print in envelope_escrow.rs"
e2e_assert_file "escrow_src_exists" "${E2E_REPO_ROOT}/crates/frob-core/src/envelope_escrow.rs"
e2e_assert_file "escrow_test_exists" "${E2E_REPO_ROOT}/crates/frob-core/tests/escrow_macaroon.rs"

cat > "${E2E_WORK_DIR}/check_l5_l7.py" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

repo = Path(sys.argv[1])
ct = tomllib.loads((repo / "crates/frob-core/Cargo.toml").read_text(encoding="utf-8"))
deps = sorted(ct.get("dependencies", {}).keys())
assert deps == ["fs-blake3", "fs-qty"], f"L-5 violation in frob-core deps: {deps}"
src = (repo / "crates/frob-core/src/envelope_escrow.rs").read_text(encoding="utf-8")
for forbidden in ("unsafe ", "println!", "eprintln!", "dbg!", "serde"):
    assert forbidden not in src, f"forbidden token `{forbidden}` in envelope_escrow.rs"
print(json.dumps({"ok": True, "deps": deps, "l5_l7_clean": True}))
PY

e2e_cmd --name "verify_l5_l7_clean" -- \
  python3 "${E2E_WORK_DIR}/check_l5_l7.py" "${E2E_REPO_ROOT}"
e2e_assert_eq "l5_l7_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "l5_l7_clean" "/l5_l7_clean" "true"

e2e_step "stage2_cargo_escrow_macaroon_tests" "Run frob-core escrow_macaroon integration & negative-control test suite via rch cargo"
e2e_cmd --name "cargo_test_escrow_macaroon" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-core --test escrow_macaroon
e2e_assert_eq "escrow_macaroon_exit" "${E2E_LAST_EXIT}" "0"
