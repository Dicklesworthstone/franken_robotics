#!/usr/bin/env bash
# e2e: bead=UBR-03 milestone=M0 labels=m0,bridge,frob-verbs,frob-cli,solid seed=0 timeout_s=1800 needs=cpu
#
# Verifies that default builds of frob-verbs and frob-cli link no FrankenSim airlock crate
# (`frob-fsim`, `frob-chronicle`, the referee group's `fs-mbd`), that `referee` stays an opt-in
# feature that does link them, that `sim.run` in a default build answers one FROB-REF-790
# envelope with exit 5, and that the KILL-FSIM ledger parses with monotone dates. The planted
# controls (a `default = ["referee"]` on frob-verbs, an out-of-order ledger date) run inside the
# xtask tests of stage 2.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_fsim_decouple" "UBR-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_fsim_decouple.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-ubr03-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_manifest_check" "Default features exclude referee; referee alone links frob-fsim and frob-chronicle"
# e2e_cmd runs its command with a null stdin, so the program is written to a file first.
_py_manifest_decouple_check="${E2E_WORK_DIR}/manifest_decouple_check.py"
cat >"${_py_manifest_decouple_check}" <<'PY'
import sys, tomllib
from pathlib import Path

root = Path(sys.argv[1])
verbs = tomllib.loads((root / "crates/frob-verbs/Cargo.toml").read_text())
cli = tomllib.loads((root / "crates/frob-cli/Cargo.toml").read_text())
vf = verbs["features"]
assert vf["default"] == ["handlers"], vf["default"]
for dep in ("dep:frob-fsim", "dep:frob-chronicle"):
    assert dep not in vf["handlers"], (dep, vf["handlers"])
    assert dep in vf["referee"], (dep, vf["referee"])
assert "frob-fsim/referee" in vf["referee"], vf["referee"]
assert verbs["dependencies"]["frob-fsim"].get("default-features") is False
assert "referee" not in cli["features"]["default"], cli["features"]["default"]
assert cli["features"]["referee"] == ["frob-verbs/referee"], cli["features"]["referee"]
assert cli["dependencies"]["frob-verbs"].get("default-features") is False
print("UBR-03 manifest check OK")
PY
e2e_cmd --name "manifest_decouple_check" -- python3 "${_py_manifest_decouple_check}" "${E2E_REPO_ROOT}"
e2e_assert_eq "manifest_decouple_check_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_xtask_tests" "Feature walk over declared metadata and the KILL-FSIM ledger test, with their planted controls"
e2e_cmd --name "xtask_fsim_decouple_tests" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p xtask --test fsim_decouple
e2e_assert_eq "xtask_fsim_decouple_tests_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_cargo_tree" "cargo tree of frob-verbs and frob-cli (default features) has no frob-fsim, frob-chronicle or fs-mbd"
for pkg in frob-verbs frob-cli; do
  # `cargo tree --output-file` is unstable; e2e_cmd keeps the command's stdout as an artifact.
  e2e_cmd --name "cargo_tree_${pkg}" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo tree --offline --manifest-path "${MANIFEST}" -p "${pkg}" -e normal,build \
    --prefix none --format "{p}" --charset ascii
  e2e_assert_eq "cargo_tree_${pkg}_exit" "${E2E_LAST_EXIT}" "0"
  tree_out="${E2E_LAST_STDOUT}"
  hits=0
  root_lines=0
  if [ -f "${tree_out}" ]; then
    hits="$(grep -cE '^(frob-fsim|frob-chronicle|fs-mbd|fs-mbd-material|fs-contact) ' "${tree_out}" || true)"
    root_lines="$(head -n 1 "${tree_out}" | grep -c "^${pkg} v" || true)"
  fi
  # The tree must be real (its first line is the package itself) before zero hits means anything.
  e2e_assert_eq "cargo_tree_${pkg}_root_listed" "${root_lines}" "1"
  e2e_assert_eq "cargo_tree_${pkg}_airlock_edges" "${hits}" "0"
done

e2e_step "stage4_sim_run_790" "sim.run in a default build answers one FROB-REF-790 envelope with exit 5"
e2e_cmd --name "frob_verbs_790_unit" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --lib \
  -- sim_run_without_referee_feature_returns_790 --exact
e2e_assert_eq "frob_verbs_790_unit_exit" "${E2E_LAST_EXIT}" "0"
e2e_cmd --name "frob_cli_790_envelope" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 --manifest-path "${MANIFEST}" -p frob-cli --test cli \
  -- missing_referee_group_790 --exact
e2e_assert_eq "frob_cli_790_envelope_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage5_referee_opt_in" "frob-verbs and frob-cli still compile with --features referee"
e2e_cmd --name "cargo_check_referee" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo check --offline -j 1 --manifest-path "${MANIFEST}" -p frob-verbs -p frob-cli --features referee
e2e_assert_eq "cargo_check_referee_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage6_ledger" "The KILL-FSIM ledger records the 2026-11-26..29 sibling breakage"
ledger_hits="$(grep -c 'UBR-03: 2026-11-26..29 sibling churn' "${E2E_REPO_ROOT}/docs/delivery/kill-fsim/ledger.toml" || true)"
e2e_assert_eq "kill_fsim_ledger_ubr03_entry" "${ledger_hits}" "1"
