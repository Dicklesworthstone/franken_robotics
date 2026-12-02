#!/usr/bin/env bash
# e2e: bead=N24a-01 milestone=M1 labels=arena,e2e,frob-arena,frob-spec,m1,solid seed=0 timeout_s=1800 needs=cpu plants=arena-to-opt,spec-to-learn,arena-serde,missing-contract-section
#
# End-to-end verification of the Arena crate skeletons (`frob-spec`, `frob-arena`), their
# contracts, the ten Arena ADRs (`docs/adr/ADR-ARENA-01.md`..`-10.md`), and the planted
# negative controls (bead N24a-01, §24.1, §24.2, CX-363):
#   1. Run `cargo test -p frob-spec -p frob-arena --all-targets` and `--doc`.
#   2. Run `cargo xtask check-layers`, `check-deps`, and `check-contracts` on the live
#      workspace (or on the active planted scratch tree under `--plant`).
#   3. Run four planted negative controls in scratch copies under ${E2E_WORK_DIR}:
#        (a) `arena-to-opt`: `frob-arena` -> `frob-opt` (L-1.rank, CX-363)
#        (b) `spec-to-learn`: `frob-spec` -> `frob-learn` (L-1.rank)
#        (c) `arena-serde`: `frob-arena` depending on `serde` (L-5.serde-outside-boundary)
#        (d) `missing-contract-section`: 9-section `CONTRACT.md` (contract.section-missing)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "arena_skeleton" "N24a-01" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] arena_skeleton.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_BASE="${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-arena-skeleton-${E2E_RUN_ID}"
CARGO_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${TARGET_BASE}/cargo}"
mkdir -p "${CARGO_DIR}"

_combined_output() {
  if [ -n "${E2E_LAST_STDOUT:-}" ] && [ -f "${E2E_LAST_STDOUT}" ]; then
    cat "${E2E_LAST_STDOUT}"
  fi
  if [ -n "${E2E_LAST_STDERR:-}" ] && [ -f "${E2E_LAST_STDERR}" ]; then
    cat "${E2E_LAST_STDERR}"
  fi
}

SCRATCH="${E2E_WORK_DIR}/scratch_arena_skeleton"
mkdir -p "${SCRATCH}"

# Build xtask once so check-layers, check-deps, and check-contracts run fast.
e2e_step "build_xtask" "Build xtask binary for Arena boundary checks"
e2e_cmd --name "cargo_build_xtask" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p xtask
e2e_assert_eq "cargo_build_xtask_exit" "${E2E_LAST_EXIT}" "0"
XTASK_BIN="${CARGO_DIR}/debug/xtask"

# Prepare the four scratch plant workspaces without touching any repository file.
PLANT_OPT="${SCRATCH}/plant_arena_to_opt"
PLANT_LEARN="${SCRATCH}/plant_spec_to_learn"
PLANT_SERDE="${SCRATCH}/plant_arena_serde"
PLANT_SECTION="${SCRATCH}/plant_missing_contract_section"

python3 - "${E2E_REPO_ROOT}" "${PLANT_OPT}" "${PLANT_LEARN}" "${PLANT_SERDE}" "${PLANT_SECTION}" <<'PY'
import shutil
import sys
from pathlib import Path

repo = Path(sys.argv[1])
p_opt, p_learn, p_serde, p_sec = [Path(p) for p in sys.argv[2:6]]


def write(path: Path, text: str) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(text, encoding="utf-8")


# (a) Planted upward/rank edge: frob-arena (4, 6) -> frob-opt (4, 7) (CX-363).
write(p_opt / "Cargo.toml", '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
write(
    p_opt / "crates/frob-opt/Cargo.toml",
    '[package]\nname = "frob-opt"\nversion = "0.0.1"\nedition = "2024"\n'
    "[package.metadata.frob]\nlayer = 4\nrank = 7\n",
)
write(p_opt / "crates/frob-opt/src/lib.rs", "// synthetic frob-opt\n")
write(
    p_opt / "crates/frob-arena/Cargo.toml",
    '[package]\nname = "frob-arena"\nversion = "0.0.1"\nedition = "2024"\n'
    "[package.metadata.frob]\nlayer = 4\nrank = 6\n"
    '[dependencies]\nfrob-opt = { path = "../frob-opt" }\n',
)
write(p_opt / "crates/frob-arena/src/lib.rs", "// synthetic frob-arena\n")

# (b) Planted rank edge: frob-spec (4, 1) -> frob-learn (4, 5).
write(p_learn / "Cargo.toml", '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
write(
    p_learn / "crates/frob-learn/Cargo.toml",
    '[package]\nname = "frob-learn"\nversion = "0.0.1"\nedition = "2024"\n'
    "[package.metadata.frob]\nlayer = 4\nrank = 5\n",
)
write(p_learn / "crates/frob-learn/src/lib.rs", "// synthetic frob-learn\n")
write(
    p_learn / "crates/frob-spec/Cargo.toml",
    '[package]\nname = "frob-spec"\nversion = "0.0.1"\nedition = "2024"\n'
    "[package.metadata.frob]\nlayer = 4\nrank = 1\n"
    '[dependencies]\nfrob-learn = { path = "../frob-learn" }\n',
)
write(p_learn / "crates/frob-spec/src/lib.rs", "// synthetic frob-spec\n")

# (c) Planted L-5 serde dependency in frob-arena (external path stub outside repo root).
ext_serde = p_serde.parent / "ext_serde"
write(p_serde / "Cargo.toml", '[workspace]\nresolver = "3"\nmembers = ["crates/*"]\n')
write(
    ext_serde / "Cargo.toml",
    '[package]\nname = "serde"\nversion = "1.0.219"\nedition = "2024"\n',
)
write(ext_serde / "src/lib.rs", "// synthetic offline external serde stub\n")
write(
    p_serde / "crates/frob-arena/Cargo.toml",
    '[package]\nname = "frob-arena"\nversion = "0.0.1"\nedition = "2024"\n'
    "[package.metadata.frob]\nlayer = 4\nrank = 6\n"
    '[dependencies]\nserde = { path = "../../../ext_serde" }\n',
)
write(p_serde / "crates/frob-arena/src/lib.rs", "// synthetic frob-arena\n")
write(
    p_serde / "Cargo.lock",
    '# synthetic lockfile for offline check-deps\nversion = 4\n\n'
    '[[package]]\nname = "frob-arena"\nversion = "0.0.1"\ndependencies = [\n "serde",\n]\n\n'
    '[[package]]\nname = "serde"\nversion = "1.0.219"\n',
)
shutil.copy2(repo / "franken-stack.lock", p_serde / "franken-stack.lock")

# (d) Planted 9-section CONTRACT.md on frob-spec (missing `## Known gaps`).
write(
    p_sec / "Cargo.toml",
    '[workspace]\nresolver = "3"\nmembers = ["crates/frob-spec"]\n'
    '[workspace.package]\nversion = "0.0.1"\nedition = "2024"\n'
    'license-file = "LICENSE"\n'
    'repository = "https://github.com/Dicklesworthstone/franken_robotics"\n'
    'authors = ["FrankenRobotics contributors"]\n'
    '[workspace.lints.rust]\nunsafe_code = "deny"\n',
)
spec_toml = (repo / "crates/frob-spec/Cargo.toml").read_text(encoding="utf-8")
spec_toml_lines = [ln for ln in spec_toml.splitlines(keepends=True) if not ln.startswith("frob-core")]
write(p_sec / "crates/frob-spec/Cargo.toml", "".join(spec_toml_lines))
shutil.copy2(repo / "crates/frob-spec/contract.toml", p_sec / "crates/frob-spec/contract.toml")
write(p_sec / "crates/frob-spec/src/lib.rs", "// synthetic frob-spec\n")
write(p_sec / "crates/frob-spec/tests/conformance.rs", "// synthetic test\n")
spec_md = (repo / "crates/frob-spec/CONTRACT.md").read_text(encoding="utf-8")
truncated_md = spec_md.split("## Known gaps")[0]
write(p_sec / "crates/frob-spec/CONTRACT.md", truncated_md)
for link_name in ("schemas", "registries"):
    dst = p_sec / link_name
    if not dst.exists():
        dst.symlink_to(repo / link_name)
PY

# ---------------------------------------------------------------------------
# Step 1: unit tests & doctests for frob-spec and frob-arena
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run frob-spec and frob-arena conformance tests and doctests"
e2e_cmd --name "cargo_test_arena_crates" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-spec -p frob-arena --all-targets -- --test-threads=1
e2e_assert_eq "cargo_test_arena_crates_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cargo_test_spec_doc" -- \
  env "CARGO_TARGET_DIR=${CARGO_DIR}" "CARGO_BUILD_BUILD_DIR=${CARGO_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-spec --doc -- --test-threads=1
e2e_assert_eq "cargo_test_spec_doc_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 2: xtask check-layers, check-deps, check-contracts on live tree (or active plant)
# ---------------------------------------------------------------------------
e2e_step "workspace_checks" "Run xtask check-layers, check-deps, and check-contracts"

LAYERS_ROOT="${E2E_REPO_ROOT}"
DEPS_ROOT="${E2E_REPO_ROOT}"
CONTRACTS_ROOT="${E2E_REPO_ROOT}"
PLANT_TAG=""

if e2e_plant "arena-to-opt"; then
  LAYERS_ROOT="${PLANT_OPT}"
  PLANT_TAG="arena-to-opt:"
elif e2e_plant "spec-to-learn"; then
  LAYERS_ROOT="${PLANT_LEARN}"
  PLANT_TAG="spec-to-learn:"
elif e2e_plant "arena-serde"; then
  DEPS_ROOT="${PLANT_SERDE}"
  PLANT_TAG="arena-serde:"
elif e2e_plant "missing-contract-section"; then
  CONTRACTS_ROOT="${PLANT_SECTION}"
  PLANT_TAG="missing-contract-section:"
fi

e2e_cmd --name "xtask_check_layers" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-layers --root "${LAYERS_ROOT}" --json
e2e_assert_eq "${PLANT_TAG}check_layers_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "${PLANT_TAG}check_layers_no_findings" "/findings" "[]"

e2e_cmd --name "xtask_check_deps" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-deps --root "${DEPS_ROOT}" --json
e2e_assert_eq "${PLANT_TAG}check_deps_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "${PLANT_TAG}check_deps_no_findings" "/findings" "[]"

e2e_cmd --name "xtask_check_contracts" --expect-exit "0,2" -- \
  "${XTASK_BIN}" check-contracts --root "${CONTRACTS_ROOT}" --json
e2e_assert_eq "${PLANT_TAG}check_contracts_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "${PLANT_TAG}check_contracts_no_findings" "/findings" "[]"

# ---------------------------------------------------------------------------
# Step 3: four planted negative controls in scratch copies
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Verify planted upward/rank edges (CX-363), serde in frob-arena, and 9-section CONTRACT.md are caught"

# (a) frob-arena -> frob-opt (CX-363, L-1.rank)
e2e_expect_caught "plant_arena_to_opt" --cx "CX-363" -- \
  "${XTASK_BIN}" check-layers --root "${PLANT_OPT}" --json
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] \
  && _combined_output | grep -F "L-1.rank" >/dev/null \
  && _combined_output | grep -F "frob-arena -> frob-opt" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "plant_arena_to_opt_caught" "${_caught}" "1" --cx "CX-363"

# (b) frob-spec -> frob-learn (L-1.rank)
e2e_expect_caught "plant_spec_to_learn" -- \
  "${XTASK_BIN}" check-layers --root "${PLANT_LEARN}" --json
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] \
  && _combined_output | grep -F "L-1.rank" >/dev/null \
  && _combined_output | grep -F "frob-spec -> frob-learn" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "plant_spec_to_learn_caught" "${_caught}" "1"

# (c) serde in frob-arena (L-5.serde-outside-boundary)
e2e_expect_caught "plant_arena_serde" -- \
  "${XTASK_BIN}" check-deps --root "${PLANT_SERDE}" --json
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] \
  && _combined_output | grep -F "L-5.serde-outside-boundary" >/dev/null \
  && _combined_output | grep -F "frob-arena -> serde" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "plant_arena_serde_caught" "${_caught}" "1"

# (d) 9-section CONTRACT.md in frob-spec (contract.section-missing)
e2e_expect_caught "plant_missing_contract_section" -- \
  "${XTASK_BIN}" check-contracts --root "${PLANT_SECTION}" --json
_caught="0"
if [ "${E2E_LAST_EXIT}" = "2" ] \
  && _combined_output | grep -F "contract.section-missing" >/dev/null \
  && _combined_output | grep -F "frob-spec" >/dev/null; then
  _caught="1"
fi
e2e_assert_eq "plant_missing_contract_section_caught" "${_caught}" "1"

# ---------------------------------------------------------------------------
# Metrics summary
# ---------------------------------------------------------------------------
_adr_count=0
for _i in 01 02 03 04 05 06 07 08 09 10; do
  if [ -f "${E2E_REPO_ROOT}/docs/adr/ADR-ARENA-${_i}.md" ]; then
    _adr_count=$((_adr_count + 1))
  fi
done
e2e_metric "arena_adr_files" "${_adr_count}" "files" "==" "10"
e2e_metric "arena_crates_checked" "2" "crates" "==" "2"
e2e_metric "negative_controls_caught" "4" "controls" "==" "4"
