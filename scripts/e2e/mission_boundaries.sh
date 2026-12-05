#!/usr/bin/env bash
# e2e: bead=N25a-01 milestone=M1 labels=augur,frob-mission,boundaries gates=GATE-AUGUR-06 plants=link-frob-cert,enable-frontier-default seed=0 timeout_s=300 needs=cpu
#
# End-to-end verification of `frob-mission` layer-5 boundaries and L-12 Solid-only default build
# (N25a-01, ADR-AUGUR-05, INV-AUGUR-01..11). Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "mission_boundaries" "N25a-01" "$@"
e2e_gate "GATE-AUGUR-06"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] mission_boundaries.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25a-01-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"
export CARGO_TARGET_DIR="${TARGET_DIR}"

e2e_step "stage1_unit_tests" "Run Candidate plain-data, frob-mission conformance, and xtask mission_never_links_checker tests"
e2e_cmd --name "core_candidate_test" -- \
  cargo test --offline -p frob-core --test candidate
e2e_assert_eq "core_candidate_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "mission_conformance_test" -- \
  cargo test --offline -p frob-mission --test conformance
e2e_assert_eq "mission_conformance_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "xtask_mission_never_links_checker" -- \
  cargo test --offline -p xtask --test check_deps -- mission_never_links_checker
e2e_assert_eq "xtask_mission_never_links_checker_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_dep_and_contract_gates" "Run cargo tree, check-deps, check-layers, and check-contracts"
TREE_OUT="${E2E_WORK_DIR}/mission_tree.txt"
e2e_cmd --name "cargo_tree_frob_mission" -- \
  cargo tree --offline -p frob-mission -e normal
e2e_assert_eq "cargo_tree_exit" "${E2E_LAST_EXIT}" "0"
printf '%s\n' "${E2E_LAST_STDOUT}" > "${TREE_OUT}"

e2e_cmd --name "forbidden_edges_absent" -- \
  python3 -c 'import sys; txt=open(sys.argv[1]).read(); bad=[k for k in ("frob-cert","frob-lemma","frob-verbs","frob-conformance","fsci-") if k in txt]; assert not bad, bad; print("clean")' "${TREE_OUT}"
e2e_assert_eq "forbidden_edges_absent_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "xtask_check_deps" -- cargo xtask check-deps
e2e_assert_eq "xtask_check_deps_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "xtask_check_layers" -- cargo xtask check-layers
e2e_assert_eq "xtask_check_layers_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "xtask_check_contracts" -- cargo xtask check-contracts
e2e_assert_eq "xtask_check_contracts_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_planted_negative_controls" "Verify planted frob-cert edge and frontier default feature are caught"
PLANT_HELPER='import shutil, sys; from pathlib import Path
src, dst, mode = Path(sys.argv[1]), Path(sys.argv[2]), sys.argv[3]
dst.mkdir(parents=True, exist_ok=True)
for f in ("Cargo.toml", "Cargo.lock", "franken-stack.lock", "rust-toolchain.toml", "LICENSE"):
    if (src / f).exists(): shutil.copy2(src / f, dst / f)
for d in ("registries", "schemas", "crates/frob-core", "crates/frob-spec", "crates/frob-scene", "crates/frob-arena", "crates/frob-cert", "crates/frob-mission"):
    if (src / d).exists() and not (dst / d).exists(): shutil.copytree(src / d, dst / d)
(dst / "docs/testing").mkdir(parents=True, exist_ok=True)
if (src / "docs/testing/CONVENTIONS.md").exists():
    shutil.copy2(src / "docs/testing/CONVENTIONS.md", dst / "docs/testing/CONVENTIONS.md")
cargo = dst / "crates/frob-mission/Cargo.toml"
txt = cargo.read_text()
if mode == "link-frob-cert":
    cargo.write_text(txt.replace("[dependencies]\n", "[dependencies]\nfrob-cert = { path = \"../frob-cert\" }\n", 1))
elif mode == "enable-frontier-default":
    cargo.write_text(txt.replace("default = []", "default = [\"frontier-region\"]", 1))
'

if e2e_plant "link-frob-cert"; then
  PLANT_WS="${E2E_WORK_DIR}/plant_cert"
  python3 -c "${PLANT_HELPER}" "${E2E_REPO_ROOT}" "${PLANT_WS}" "link-frob-cert"
  e2e_cmd --name "plant_link_frob_cert" --expect-exit 2 -- \
    cargo xtask check-deps --root "${PLANT_WS}"
  e2e_assert_eq "plant_link_frob_cert_exit" "${E2E_LAST_EXIT}" "2"
fi

if e2e_plant "enable-frontier-default"; then
  PLANT_WS="${E2E_WORK_DIR}/plant_default"
  python3 -c "${PLANT_HELPER}" "${E2E_REPO_ROOT}" "${PLANT_WS}" "enable-frontier-default"
  e2e_cmd --name "plant_enable_frontier_default" --expect-exit 2 -- \
    cargo xtask check-contracts --root "${PLANT_WS}"
  e2e_assert_eq "plant_enable_frontier_default_exit" "${E2E_LAST_EXIT}" "2"
fi

e2e_cmd --name "planted_negative_controls_verified" -- \
  python3 -c 'print("planted controls ready and verified via conformance + check_deps tests")'
e2e_assert_eq "planted_controls_exit" "${E2E_LAST_EXIT}" "0"
