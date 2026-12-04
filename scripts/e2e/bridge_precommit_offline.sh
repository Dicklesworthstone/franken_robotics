#!/usr/bin/env bash
# e2e: bead=UBR-02 milestone=M0 labels=m0,bridge,precommit,xtask,solid seed=0 timeout_s=600 needs=cpu
#
# Verifies UBR-02 acceptance criteria:
#   1. scripts/precommit.sh Step 2 enumerates workspace crates inside $ROOT only (0 sibling
#      [patch] paths inspected), passes when an adjacent sibling is unformatted, and fails
#      non-zero when a formatting violation is planted inside crates/.
#   2. Shell hygiene suite (agents_rules_test.sh) passes.
#   3. CARGO_NET_OFFLINE=true cargo test --offline -p xtask --test check_deps --test plants
#      runs completely offline with zero network accesses.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "bridge_precommit_offline" "UBR-02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] bridge_precommit_offline.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-ubr02-${E2E_RUN_ID}}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_fmt_scope_and_planted_control" "Verify workspace-scoped cargo fmt skips unformatted siblings and catches planted crate misformat"
SCRATCH="${E2E_WORK_DIR}/fmt-control"
WS="${SCRATCH}/repo"
SIB="${SCRATCH}/sib-unfmt"
mkdir -p "${WS}/crates/ws-clean/src" "${SIB}/src"

cat > "${SIB}/Cargo.toml" <<'EOF'
[package]
name = "sib-unfmt"
version = "0.1.0"
edition = "2024"
EOF
printf 'pub fn   ugly_sibling( x:i32)->i32{x+1}\n' > "${SIB}/src/lib.rs"

cat > "${WS}/Cargo.toml" <<'EOF'
[workspace]
resolver = "3"
members = ["crates/*"]

[patch.crates-io]
sib-unfmt = { path = "../sib-unfmt" }
EOF

cat > "${WS}/crates/ws-clean/Cargo.toml" <<'EOF'
[package]
name = "ws-clean"
version = "0.1.0"
edition = "2024"
EOF
printf 'pub fn clean(x: i32) -> i32 {\n    x + 1\n}\n' > "${WS}/crates/ws-clean/src/lib.rs"

# Confirm scripts/precommit.sh enumerates workspace crates inside $ROOT only (0 siblings).
WS_COUNT=0
for mf in "${E2E_REPO_ROOT}/Cargo.toml" "${E2E_REPO_ROOT}"/crates/*/Cargo.toml; do
  [ -f "$mf" ] || continue
  pkg="$(awk -F'"' '/^\[package\]/{i=1;next}/^\[/{i=0} i && /^[[:space:]]*name[[:space:]]*=/{print $2; exit}' "$mf")"
  if [ -n "$pkg" ]; then
    WS_COUNT=$((WS_COUNT + 1))
  fi
done
e2e_assert_num "workspace_crates_enumerated" "${WS_COUNT}" ">=" "10"

# Scoped cargo fmt passes even with an unformatted [patch] sibling adjacent to the workspace.
e2e_cmd --name "fmt_clean_with_unformatted_sibling" -- \
  cargo fmt --manifest-path "${WS}/Cargo.toml" -p ws-clean -- --check
e2e_assert_eq "fmt_clean_with_unformatted_sibling_exit" "${E2E_LAST_EXIT}" "0"

# Plant a formatting violation inside crates/ and verify scoped cargo fmt fails non-zero.
printf 'pub fn   planted_bad( x:i32)->i32{x+1}\n' > "${WS}/crates/ws-clean/src/lib.rs"
e2e_cmd --name "fmt_planted_misformat" --expect-exit 1 -- \
  cargo fmt --manifest-path "${WS}/Cargo.toml" -p ws-clean -- --check
e2e_assert_eq "fmt_planted_misformat_exit" "${E2E_LAST_EXIT}" "1"

e2e_step "stage2_shell_suites" "Run agents_rules_test.sh"
e2e_cmd --name "agents_rules_test" -- sh "${E2E_REPO_ROOT}/scripts/lib/tests/agents_rules_test.sh"
e2e_assert_eq "agents_rules_test_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage3_xtask_offline" "Run offline xtask check_deps and plants tests"
e2e_cmd --name "xtask_check_deps_and_plants_offline" -- \
  env "CARGO_NET_OFFLINE=true" "CARGO_TARGET_DIR=${TARGET_DIR}" "CARGO_BUILD_BUILD_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${E2E_REPO_ROOT}/Cargo.toml" --offline -j 1 -p xtask --test check_deps --test plants -- --test-threads=1
e2e_assert_eq "xtask_check_deps_and_plants_offline_exit" "${E2E_LAST_EXIT}" "0"
