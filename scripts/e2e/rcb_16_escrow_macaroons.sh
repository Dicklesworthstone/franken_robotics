#!/usr/bin/env bash
# e2e: bead=RCB-16 milestone=M0 labels=m0,reality-check,envelope,escrow,macaroons,calms,security,alien-graveyard,parallel-track,solid,wp-84 seed=0 timeout_s=600 needs=cpu plants=overdraft-escrow,widened-macaroon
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

HELPER_PY="${E2E_WORK_DIR}/check_rcb16.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
import tomllib
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-l5-l7":
    ct = tomllib.loads((repo / "crates/frob-core/Cargo.toml").read_text(encoding="utf-8"))
    deps = sorted(ct.get("dependencies", {}).keys())
    assert deps == ["fs-blake3", "fs-qty", "fs-rand"], f"L-5 violation in frob-core deps: {deps}"
    src = (repo / "crates/frob-core/src/envelope_escrow.rs").read_text(encoding="utf-8")
    code = "\n".join(ln for ln in src.splitlines() if not ln.lstrip().startswith("//"))
    for forbidden in ("unsafe ", "println!", "eprintln!", "dbg!", "serde"):
        assert forbidden not in code, f"forbidden token `{forbidden}` in envelope_escrow.rs"
    print(json.dumps({"ok": True, "deps": deps, "l5_l7_clean": True}))
    sys.exit(0)

if mode == "check-escrow-conservation":
    env_cfg = tomllib.loads((repo / "registries/compute_envelope.toml").read_text(encoding="utf-8"))
    e0_ram = int(env_cfg["class"]["E0"]["limits"]["mem_gib"])
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    allocated = sum(int(v) for v in payload["host_ram_gib"].values())
    if allocated > e0_ram:
        print(json.dumps({"ok": False, "error": "escrow-overdraft", "allocated": allocated, "limit": e0_ram}))
        sys.exit(1)
    print(json.dumps({"ok": True, "allocated": allocated, "limit": e0_ram}))
    sys.exit(0)

if mode == "check-macaroon-attenuation":
    env_cfg = tomllib.loads((repo / "registries/compute_envelope.toml").read_text(encoding="utf-8"))
    e0_wall = int(env_cfg["class"]["E0"]["limits"]["wall_s_per_run"])
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    parent_wall = min(int(payload["parent_max_wall_s"]), e0_wall)
    child_wall = int(payload["child_max_wall_s"])
    if child_wall > parent_wall:
        print(json.dumps({"ok": False, "error": "macaroon-caveat-widened", "parent": parent_wall, "child": child_wall}))
        sys.exit(1)
    print(json.dumps({"ok": True, "parent": parent_wall, "child": child_wall}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "overdraft-escrow"; then
  e2e_step "plant_overdraft_escrow" "Plant 4-host escrow sum exceeding registries/compute_envelope.toml E0 ceiling (must fail)"
  cat > "${E2E_WORK_DIR}/overdraft.json" <<'JSON'
{"host_ram_gib":{"h1":8,"h2":8,"h3":4,"h4":4}}
JSON
  e2e_cmd --name "verify_overdraft-escrow" -- \
    python3 "${HELPER_PY}" check-escrow-conservation "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/overdraft.json"
  e2e_assert_eq "escrow_accepted_overdraft-escrow" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "widened-macaroon"; then
  e2e_step "plant_widened_macaroon" "Plant child macaroon caveat widening wall budget beyond parent (must fail)"
  cat > "${E2E_WORK_DIR}/widened.json" <<'JSON'
{"parent_max_wall_s":3600,"child_max_wall_s":7200}
JSON
  e2e_cmd --name "verify_widened-macaroon" -- \
    python3 "${HELPER_PY}" check-macaroon-attenuation "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/widened.json"
  e2e_assert_eq "macaroon_accepted_widened-macaroon" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb16-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_l5_l7_check" "Verify frob-core Cargo.toml has zero new third-party deps and zero unsafe/print in envelope_escrow.rs"
e2e_assert_file "escrow_src_exists" "${E2E_REPO_ROOT}/crates/frob-core/src/envelope_escrow.rs"
e2e_assert_file "escrow_test_exists" "${E2E_REPO_ROOT}/crates/frob-core/tests/escrow_macaroon.rs"

e2e_cmd --name "verify_l5_l7_clean" -- \
  python3 "${HELPER_PY}" check-l5-l7 "${E2E_REPO_ROOT}"
e2e_assert_eq "l5_l7_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "l5_l7_clean" "/l5_l7_clean" "true"

e2e_step "stage2_cargo_escrow_macaroon_tests" "Run frob-core escrow_macaroon integration & negative-control test suite via rch cargo"
e2e_cmd --name "cargo_test_escrow_macaroon" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-core --test escrow_macaroon
e2e_assert_eq "escrow_macaroon_exit" "${E2E_LAST_EXIT}" "0"
