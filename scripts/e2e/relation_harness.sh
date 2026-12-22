#!/usr/bin/env bash
# e2e: bead=N38a-14 milestone=M2 labels=gauntlet gates=GATE-GAUNT-03 plants=harmless-mutation
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "relation_harness" "N38a-14"
gate=GATE-GAUNT-03
e2e_gate "$gate"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi

frob_disk_preflight "$E2E_WORK_DIR" 3
base="$(frob_target_dir "frob-n38a-14-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$base}"
export CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
mkdir -p "$CARGO_TARGET_DIR"
frob_disk_preflight "$CARGO_TARGET_DIR" 10
common=(--manifest-path "$E2E_REPO_ROOT/Cargo.toml" -p frob-conformance --offline)

e2e_step "exact" "Sorting, pendulum, shrink, replay and mutation registry"
e2e_cmd --name examples -- cargo test "${common[@]}" --test relation_harness -- --nocapture --test-threads=1
e2e_assert_eq examples_exit "$E2E_LAST_EXIT" 0 --gate "$gate"
for id in MR-97 MR-98 MR-97@host MR-98@referee; do
  case "$id" in
    MR-97@host) expected=32 ;;
    MR-98@referee) expected=1000 ;;
    *) expected=10000 ;;
  esac
  count="$(awk -v id="$id" '$1 == "G3" && $2 == id && $4 == "violations=0" { sub(/^scenarios=/,"",$3); print $3 }' "$E2E_LAST_STDOUT")"
  e2e_assert_eq "${id/@/_}_count" "$count" "$expected" --gate "$gate"
  e2e_metric "${id/@/_}_scenarios" "$count" scenarios "==" "$expected" --gate "$gate"
done

e2e_step "mutation" "Run each branch via single planted build and FROB_PLANTED"
for number in 9997 9998 9999; do
  e2e_cmd --name "plant_$number" -- env "FROB_PLANTED=frob-conformance/nc-$number" \
    cargo test "${common[@]}" --test relation_harness \
    --features planted -- compiled_plant --exact --nocapture
  expected="reports at least one violation feature=nc-$number"
  if [ "$number" = 9999 ]; then
    expected="reason=mutation-survived MR-98 feature=nc-9999 scenarios=1000"
    if e2e_plant harmless-mutation; then expected="reports at least one violation feature=nc-9999"; fi
  fi
  observed=absent
  if grep -Fq "$expected" "$E2E_LAST_STDOUT"; then observed=present; fi
  e2e_assert_eq "nc_${number}_observable" "$observed" present --gate "$gate"
done

e2e_step "mut_feature_guard" "Require a debug profile for planted"
flags=(--release --features planted)
# An umbrella dependency may issue its release guard before this crate.
marker='error: .*((conformance|planted).*forbidden (in|under) release builds|requires `gauntlet-mutations`)'
e2e_expect_caught "mut_feature_guard_release" --gate "$gate" -- \
  cargo check "${common[@]}" "${flags[@]}"
observed=absent
if grep -Eq "$marker" "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR"; then observed=present; fi
e2e_assert_eq "guard_release_diagnostic" "$observed" present --gate "$gate"
