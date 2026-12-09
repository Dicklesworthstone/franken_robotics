#!/usr/bin/env bash
# e2e: bead=N25a-01 milestone=M1 labels=augur,frob-mission,boundaries gates=GATE-AUGUR-06 plants=link-frob-cert,enable-frontier-default seed=0 timeout_s=420 needs=cpu
#
# End-to-end verification of `frob-mission` layer-5 boundaries and L-12 Solid-only default build
# (N25a-01, ADR-AUGUR-05, INV-AUGUR-01..11):
#   1. Runs `frob-core --test candidate`, `frob-mission --test conformance`, and
#      `xtask --test check_deps -- mission_never_links_checker` on the positive path.
#   2. Builds `xtask`, verifies `cargo tree -p frob-mission -e normal` contains zero forbidden
#      checker/oracle edges, runs live `xtask check-deps`, `check-layers`, and `check-contracts`,
#      and verifies a clean synthetic minimal workspace passes `xtask check-deps` with 0 findings.
#   3. Under --verify-plants (`link-frob-cert`, `enable-frontier-default`), mutates a real
#      symlink-free minimal workspace under ${E2E_WORK_DIR} and fails with a plant-named assert
#      when `xtask check-deps` rejects the planted violation (exit 2).
#   4. Always verifies both negative controls via `e2e_expect_caught` (verifying exit == 2 and
#      the exact expected rule `L-9.cert-dependent` / `tier.default-on`) so GATE-AUGUR-06
#      carries caught controls on every positive and planted run.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "mission_boundaries" "N25a-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] mission_boundaries.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"
e2e_gate "GATE-AUGUR-06"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-n25a-01-${E2E_RUN_ID}}}"
mkdir -p "${TARGET_DIR}"
export CARGO_TARGET_DIR="${TARGET_DIR}"
export CARGO_BUILD_BUILD_DIR="${TARGET_DIR}"

SCRATCH="${E2E_WORK_DIR}/scratch_mission_boundaries"
mkdir -p "${SCRATCH}"

ACTIVE_PLANT=""
PLANT_TAG=""
if e2e_plant "link-frob-cert"; then
  ACTIVE_PLANT="link-frob-cert"
  PLANT_TAG="link-frob-cert:"
elif e2e_plant "enable-frontier-default"; then
  ACTIVE_PLANT="enable-frontier-default"
  PLANT_TAG="enable-frontier-default:"
fi

# ---------------------------------------------------------------------------
# Stage 1: Build xtask & run unit/conformance tests on the positive path
# ---------------------------------------------------------------------------
e2e_step "stage1_unit_tests" "Build xtask and run Candidate, frob-mission conformance, and xtask boundary tests"
e2e_cmd --name "build_xtask" -- \
  cargo build --manifest-path "${MANIFEST}" --offline -j 4 -p xtask
e2e_assert_eq "build_xtask_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

XTASK_BIN="${TARGET_DIR}/debug/xtask"
e2e_assert_file "xtask_binary_exists" "${XTASK_BIN}" --gate "GATE-AUGUR-06"

if [ -z "${ACTIVE_PLANT}" ]; then
  e2e_cmd --name "core_candidate_test" -- \
    cargo test --manifest-path "${MANIFEST}" --offline -j 4 -p frob-core --test candidate -- --test-threads=1
  e2e_assert_eq "core_candidate_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

  e2e_cmd --name "mission_conformance_test" -- \
    cargo test --manifest-path "${MANIFEST}" --offline -j 4 -p frob-mission --test conformance -- --test-threads=1
  e2e_assert_eq "mission_conformance_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

  e2e_cmd --name "xtask_mission_never_links_checker" -- \
    cargo test --manifest-path "${MANIFEST}" --offline -j 4 -p xtask --test check_deps -- mission_never_links_checker --test-threads=1
  e2e_assert_eq "xtask_mission_never_links_checker_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
fi

# ---------------------------------------------------------------------------
# Stage 2: Dependency tree, workspace gates, and synthetic boundary check
# ---------------------------------------------------------------------------
e2e_step "stage2_dep_and_contract_gates" "Verify cargo tree, workspace checks, and active-plant gate"

BUILD_WS_PY="${SCRATCH}/build_synth_ws.py"
cat >"${BUILD_WS_PY}" <<'PY'
import shutil
import sys
from pathlib import Path

src = Path(sys.argv[1])
dst = Path(sys.argv[2])
mode = sys.argv[3]

dst.mkdir(parents=True, exist_ok=True)
for fname in ("franken-stack.lock", "LICENSE"):
    fpath = src / fname
    if fpath.is_file():
        shutil.copy2(fpath, dst / fname)

adr_rel = Path("docs/adr/ADR-WS-07-fork-service-inversion.md")
if (src / adr_rel).is_file():
    (dst / adr_rel).parent.mkdir(parents=True, exist_ok=True)
    shutil.copy2(src / adr_rel, dst / adr_rel)

root_manifest = """[workspace]
resolver = "3"
members = ["crates/*"]

[workspace.package]
version = "0.0.1"
edition = "2024"
license-file = "LICENSE"
repository = "https://github.com/Dicklesworthstone/franken_robotics"
authors = ["FrankenRobotics contributors"]

[workspace.lints.rust]
unsafe_code = "deny"
deprecated = "deny"

[workspace.lints.clippy]
print_stdout = "deny"
print_stderr = "deny"
dbg_macro = "deny"
"""
(dst / "Cargo.toml").write_text(root_manifest, encoding="utf-8")

stub_crates = [
    ("frob-core", 0, 1, "[features]\ntest-support = []\n"),
    ("frob-scene", 2, 5, ""),
    ("frob-spec", 4, 1, ""),
    ("frob-arena", 4, 6, ""),
    ("frob-cert", 6, 1, ""),
]
for cname, layer, rank, extra in stub_crates:
    cdir = dst / "crates" / cname
    (cdir / "src").mkdir(parents=True, exist_ok=True)
    (cdir / "Cargo.toml").write_text(
        f'[package]\nname = "{cname}"\nversion = "0.0.1"\nedition = "2024"\n\n'
        f"[package.metadata.frob]\nlayer = {layer}\nrank = {rank}\n\n{extra}",
        encoding="utf-8",
    )
    ident = cname.upper().replace("-", "_")
    (cdir / "src" / "lib.rs").write_text(
        f"pub const STUB_{ident}_MARKER: usize = {layer * 100 + rank};\n",
        encoding="utf-8",
    )

cert_tc = src / "crates/frob-cert/rust-toolchain.toml"
if cert_tc.is_file():
    shutil.copy2(cert_tc, dst / "crates/frob-cert/rust-toolchain.toml")

mission_dir = dst / "crates/frob-mission"
(mission_dir / "src").mkdir(parents=True, exist_ok=True)
shutil.copy2(src / "crates/frob-mission/Cargo.toml", mission_dir / "Cargo.toml")
shutil.copy2(src / "crates/frob-mission/contract.toml", mission_dir / "contract.toml")
if (src / "crates/frob-mission/CONTRACT.md").is_file():
    shutil.copy2(src / "crates/frob-mission/CONTRACT.md", mission_dir / "CONTRACT.md")
(mission_dir / "src" / "lib.rs").write_text("pub const BOUNDARY_PROBE: bool = true;\n", encoding="utf-8")

manifest_path = mission_dir / "Cargo.toml"
txt = manifest_path.read_text(encoding="utf-8")
if mode == "clean":
    pass
elif mode == "link-frob-cert":
    updated = txt.replace(
        "[dependencies]\n",
        '[dependencies]\nfrob-cert = { path = "../frob-cert" }\n',
        1,
    )
    assert updated != txt, "failed to inject frob-cert dependency into frob-mission/Cargo.toml"
    manifest_path.write_text(updated, encoding="utf-8")
elif mode == "enable-frontier-default":
    updated = txt.replace("default = []", 'default = ["frontier-region"]', 1)
    assert updated != txt, "failed to inject frontier-region into [features].default"
    manifest_path.write_text(updated, encoding="utf-8")
else:
    raise SystemExit(f"unknown synthetic workspace mode: {mode}")

print(f"SYNTH_WS mode={mode} root={dst}")
PY

if [ -z "${ACTIVE_PLANT}" ]; then
  TREE_OUT="${SCRATCH}/mission_tree.txt"
  e2e_cmd --name "cargo_tree_frob_mission" -- \
    cargo tree --manifest-path "${MANIFEST}" --offline -p frob-mission -e normal
  e2e_assert_eq "cargo_tree_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  cp "${E2E_LAST_STDOUT}" "${TREE_OUT}"

  CHECK_TREE_PY="${SCRATCH}/check_tree.py"
  cat >"${CHECK_TREE_PY}" <<'PY'
import sys
from pathlib import Path

txt = Path(sys.argv[1]).read_text(encoding="utf-8")
assert "frob-mission" in txt, f"cargo tree output missing frob-mission header: {txt[:200]!r}"
forbidden = ("frob-cert", "frob-lemma", "frob-verbs", "frob-conformance", "fsci-")
bad = [k for k in forbidden if k in txt]
assert not bad, f"forbidden edges found in frob-mission tree: {bad}"
lines = [ln for ln in txt.splitlines() if ln.strip()]
print(f"TREE_CLEAN lines={len(lines)} forbidden_edges=0")
PY
  e2e_cmd --name "forbidden_edges_absent" -- python3 "${CHECK_TREE_PY}" "${TREE_OUT}"
  e2e_assert_eq "forbidden_edges_absent_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  e2e_metric "mission_forbidden_edges" "0" "edges" "==" "0" --gate "GATE-AUGUR-06"

  e2e_cmd --name "xtask_check_deps" -- "${XTASK_BIN}" check-deps --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "xtask_check_deps_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

  e2e_cmd --name "xtask_check_layers" -- "${XTASK_BIN}" check-layers --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "xtask_check_layers_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

  e2e_cmd --name "xtask_check_contracts" -- "${XTASK_BIN}" check-contracts --root "${E2E_REPO_ROOT}"
  e2e_assert_eq "xtask_check_contracts_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

  WS_CLEAN="${SCRATCH}/ws_clean"
  e2e_cmd --name "build_synth_ws_clean" -- python3 "${BUILD_WS_PY}" "${E2E_REPO_ROOT}" "${WS_CLEAN}" "clean"
  e2e_assert_eq "build_synth_ws_clean_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  e2e_cmd --name "lockfile_synth_ws_clean" -- \
    cargo generate-lockfile --offline --manifest-path "${WS_CLEAN}/Cargo.toml"
  e2e_assert_eq "lockfile_synth_ws_clean_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  e2e_cmd --name "xtask_check_deps_synth_clean" -- "${XTASK_BIN}" check-deps --root "${WS_CLEAN}"
  e2e_assert_eq "xtask_check_deps_synth_clean_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
else
  PLANT_WS="${SCRATCH}/ws_plant_${ACTIVE_PLANT}"
  e2e_cmd --name "build_synth_ws_plant" -- \
    python3 "${BUILD_WS_PY}" "${E2E_REPO_ROOT}" "${PLANT_WS}" "${ACTIVE_PLANT}"
  e2e_assert_eq "build_synth_ws_plant_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  e2e_cmd --name "lockfile_synth_ws_plant" -- \
    cargo generate-lockfile --offline --manifest-path "${PLANT_WS}/Cargo.toml"
  e2e_assert_eq "lockfile_synth_ws_plant_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
  e2e_cmd --name "xtask_check_deps_plant" --expect-exit "0,2" -- \
    "${XTASK_BIN}" check-deps --root "${PLANT_WS}" --json
  e2e_assert_eq "${PLANT_TAG}xtask_check_deps_clean" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
fi

# ---------------------------------------------------------------------------
# Stage 3: Negative controls (always verified via e2e_expect_caught)
# ---------------------------------------------------------------------------
e2e_step "stage3_planted_negative_controls" "Verify planted frob-cert edge and frontier default feature are caught"

CTRL_CERT_WS="${SCRATCH}/ws_ctrl_link_frob_cert"
e2e_cmd --name "build_ctrl_link_frob_cert" -- \
  python3 "${BUILD_WS_PY}" "${E2E_REPO_ROOT}" "${CTRL_CERT_WS}" "link-frob-cert"
e2e_assert_eq "build_ctrl_link_frob_cert_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
e2e_cmd --name "lockfile_ctrl_link_frob_cert" -- \
  cargo generate-lockfile --offline --manifest-path "${CTRL_CERT_WS}/Cargo.toml"
e2e_assert_eq "lockfile_ctrl_link_frob_cert_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

CTRL_DEF_WS="${SCRATCH}/ws_ctrl_enable_frontier_default"
e2e_cmd --name "build_ctrl_enable_frontier_default" -- \
  python3 "${BUILD_WS_PY}" "${E2E_REPO_ROOT}" "${CTRL_DEF_WS}" "enable-frontier-default"
e2e_assert_eq "build_ctrl_enable_frontier_default_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"
e2e_cmd --name "lockfile_ctrl_enable_frontier_default" -- \
  cargo generate-lockfile --offline --manifest-path "${CTRL_DEF_WS}/Cargo.toml"
e2e_assert_eq "lockfile_ctrl_enable_frontier_default_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-AUGUR-06"

VERIFY_CONTROL_PY="${SCRATCH}/verify_control.py"
cat >"${VERIFY_CONTROL_PY}" <<'PY'
import json
import subprocess
import sys

try:
    xtask_bin, ws_root, expected_rule = sys.argv[1], sys.argv[2], sys.argv[3]
    proc = subprocess.run(
        [xtask_bin, "check-deps", "--root", ws_root, "--json"],
        capture_output=True,
        text=True,
        timeout=60,
    )
    if proc.returncode != 2:
        print(
            f"UNCAUGHT expected exit=2 with rule={expected_rule}, got exit={proc.returncode} "
            f"stderr={proc.stderr.strip()[:300]}"
        )
        raise SystemExit(0)

    doc = json.loads(proc.stdout)
    rules = sorted({f.get("rule", "") for f in doc.get("findings", [])})
    if expected_rule not in rules:
        print(f"UNCAUGHT exit=2 but missing expected rule={expected_rule}, got rules={rules}")
        raise SystemExit(0)

    print(f"CAUGHT rule={expected_rule} total_findings={len(doc.get('findings', []))} rules={rules}")
except SystemExit:
    raise
except Exception as exc:
    print(f"CONTROL_CRASH expected_rule={sys.argv[3] if len(sys.argv) > 3 else '?'}: {exc}", file=sys.stderr)
    raise SystemExit(0)

raise SystemExit(2)
PY

e2e_expect_caught "plant_link_frob_cert" --gate "GATE-AUGUR-06" -- \
  python3 "${VERIFY_CONTROL_PY}" "${XTASK_BIN}" "${CTRL_CERT_WS}" "L-9.cert-dependent"
e2e_expect_caught "plant_enable_frontier_default" --gate "GATE-AUGUR-06" -- \
  python3 "${VERIFY_CONTROL_PY}" "${XTASK_BIN}" "${CTRL_DEF_WS}" "tier.default-on"
e2e_metric "mission_controls_caught" "2" "controls" "==" "2" --gate "GATE-AUGUR-06"
