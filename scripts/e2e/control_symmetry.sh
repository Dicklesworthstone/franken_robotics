#!/usr/bin/env bash
# e2e: bead=frob-residual-subgroup-4s5lw milestone=M4 labels=control,geometry,symmetry gates= seed=0 timeout_s=3000 needs=cpu plants=
#
# Native controller lane. The synthetic six-module replay and the supported
# quadruped PD / Galois-shield / ABA replay use separate unrestricted runs.
# Per-tick records and failed Rust assertions stay in the harness transcript.
# No direct hardware action or training is requested.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
export RCH_REQUIRE_REMOTE=1
export CARGO_BUILD_JOBS=1
frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 4
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init "control_symmetry" "frob-residual-subgroup-4s5lw" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] control_symmetry.sh\n'
  exit 77
fi

CARGO_TARGET_DIR="$(frob_target_dir "frob-control-symmetry-${E2E_RUN_ID}")"
export CARGO_TARGET_DIR
cd "${E2E_REPO_ROOT}"
e2e_step "control_symmetry" "Check live stabilizers, full twins and residual-subgroup allocation"
e2e_cmd --name controller_replays -- cargo test --config profile.test.debug=0 -j 1 -p frob-control \
  --test use_group --test symmetric_reduce --test residual_subgroup -- --nocapture --test-threads=1
e2e_assert_eq "cargo_exit" "${E2E_LAST_EXIT}" 0

# A zero-test filter must never pass. Require each expected trace exactly
# once, in tick order, along with full/reference and residual diagnostics.
for lane in synthetic-six quadruped-12dof; do
  count="$(awk -v lane="$lane" '
    index($0, "allocation lane=" lane " ") {
      if (!index($0, " step=" n+0 " tick=" n+0 " ") || !index($0," key=") ||
          !index($0, " full=") || !index($0," actual=") ||
          !index($0, " full_work_j=") || !index($0," relative_residual=")) {
        invalid=1
      }
      n++
    }
    END { if (invalid) print "invalid"; else print n+0 }
  ' "${E2E_LAST_STDOUT}")"
  if [ "$lane" = synthetic-six ]; then expected=12; else expected=16; fi
  e2e_assert_eq "ticks_$lane" "$count" "$expected"
  for field in diff work_diff relative_residual; do
    worst="$(awk -v lane="$lane" -v field="$field" '
      index($0, "allocation lane=" lane " ") {
        seen=0
        for (i=1;i<=NF;i++) {
          if (index($i, field "=") != 1) continue
          v=substr($i,length(field)+2)
          if (v !~ /^[0-9]+([.][0-9]+)?([eE][-+]?[0-9]+)?$/) invalid=1
          if (v+0>maximum) maximum=v+0
          seen++
        }
        if (seen!=1) invalid=1
      }
      END { if (invalid) print "invalid"; else printf "%.17g",maximum+0 }
    ' "${E2E_LAST_STDOUT}")"
    case "$field" in
      diff) unit="N.m" ;;
      work_diff) unit="J" ;;
      relative_residual) unit="ratio" ;;
    esac
    e2e_metric "${lane}_max_${field}" "$worst" "$unit" '<=' 1e-12 --n "$expected"
  done
done
for cause in Revalidated Reduced Identity RotationOnly; do
  seen="$(awk -v cause="$cause" 'index($0," cause=" cause " "){found=1} END{print found+0}' "${E2E_LAST_STDOUT}")"
  e2e_assert_eq "execution_$cause" "$seen" 1
done
