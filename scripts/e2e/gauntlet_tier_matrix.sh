#!/usr/bin/env bash
# e2e: bead=N38a-03 milestone=M1 labels=gauntlet,registry plants=unbind-cell gates=GATE-GAUNT-01,GATE-GAUNT-02
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init gauntlet_tier_matrix N38a-03 "$@"
e2e_gate GATE-GAUNT-01
e2e_gate GATE-GAUNT-02
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

frob_disk_preflight "$E2E_WORK_DIR" 1
base="$(frob_target_dir "frob-n38a-03-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$base}"
export CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
mkdir -p "$CARGO_TARGET_DIR"
frob_disk_preflight "$CARGO_TARGET_DIR" 10
common=(--offline --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-conformance)
matrix=(cargo run "${common[@]}" --example tier_matrix)

e2e_step matrix "Print all cells and check each due binding"
e2e_cmd --name current --expect-exit 0,1 -- "${matrix[@]}"
table="$E2E_LAST_STDOUT"
cat "$table"
e2e_assert_eq current_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq cells "$(awk 'END {print NR-1}' "$table")" 54
for status in bound due-unbound not-evaluated not-yet-due —; do
  count="$(awk -F '\t' -v s="$status" '$2 == s {n++} END {print n+0}' "$table")"
  if [ "$status" = — ]; then status=absent; fi
  e2e_metric "$status" "$count" cells
done
while IFS=$'\t' read -r key status _; do
  case "$status" in
    status|not-yet-due|—) continue ;;
    *) e2e_assert_eq "$key" "$status" bound ;;
  esac
done < "$table"

e2e_step tests "Check both binding directions and deterministic regeneration"
e2e_cmd --name tier_matrix -- cargo test "${common[@]}" --test tier_matrix
e2e_assert_eq tests_exit "$E2E_LAST_EXIT" 0

e2e_step unbind "Remove the Phylum G5 entry at M2"
expected=1
if e2e_plant unbind-cell; then expected=0; fi
e2e_cmd --name unbind --expect-exit "$expected" -- "${matrix[@]}" -- --plant unbind-cell
e2e_assert_eq unbind_exit "$E2E_LAST_EXIT" "$expected"
diagnostic=missing
if grep -Fq 'reason=due-unbound due-unbound: families-of-bodies/G5 ' "$E2E_LAST_STDERR"; then
  diagnostic=caught
fi
e2e_assert_eq unbind-cell "$diagnostic" caught
