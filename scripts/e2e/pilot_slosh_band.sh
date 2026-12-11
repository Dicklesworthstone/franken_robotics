#!/usr/bin/env bash
# e2e: bead=N19b-12 milestone=M6 labels=frob-scene,frontier,habitat,m6,pilot gates=KILL-SLOSH seed=0 timeout_s=600 needs=cpu
# A negative measurement is valid. An unverified registry is not a full pass.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT" || exit 2
e2e_init "pilot_slosh_band" "N19b-12" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
frob_disk_preflight "$E2E_WORK_DIR" 1
e2e_gate "KILL-SLOSH"
pilot="$E2E_REPO_ROOT/tools/pilots/slosh_band/slosh_band.py"

e2e_step "grid" "Assumed 229 and 289 mm pan spans, 93 mm height from service mesh, §19.8 fill 30 to 80 percent, assumed 1 to 2.5 Hz"
e2e_cmd --name unit -- python3 -B -m unittest discover -s "${pilot%/*}" -v
e2e_assert_eq unit_exit "$E2E_LAST_EXIT" 0
e2e_cmd --name registered -- python3 -B "$pilot"
e2e_assert_eq measurement_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_assert_json worked_point /worked_point_hz 1.4253 --ka KA-446
e2e_assert_json cells /samples 102
e2e_metric f1_min_hz "$(e2e_get /f1_min_hz)" Hz
e2e_metric f1_max_hz "$(e2e_get /f1_max_hz)" Hz
e2e_metric share_in_band "$(e2e_get /share_in_band)" fraction
decision="$(e2e_get /verdict)"
case "$decision" in
  falsifier-holds) fundable=false ;;
  falsifier-rejected) fundable=true ;;
  *) printf 'Unexpected verdict %s\n' "$decision" >&2; exit 1 ;;
esac

e2e_step controls "Check both out-of-band boxes and the worked-point box"
for box in short-deep long worked; do
  expected=falsifier-holds
  if [ "$box" = worked ]; then expected=falsifier-rejected; fi
  e2e_cmd --name "box_$box" -- python3 -B "$pilot" --plant "$box"
  e2e_assert_eq "${box}_exit" "$E2E_LAST_EXIT" 0
  e2e_assert_json "${box}_caught" /verdict "$expected"
done

e2e_step receipt "Check commit order, both BLAKE3 digests and recomputed decision $decision"
e2e_cmd --name verify -- python3 -B "$pilot" --verify
e2e_assert_eq verify_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi
e2e_assert_json recorded_decision /verdict "$decision"

# Run the registered experiment on an author host without starting a Cargo
# build. The orchestrator runs the default lane, including the actual queries.
if [ "${1:-}" = --measure-only ]; then
  e2e_skip "Native register and funding queries require the central lane"
  exit 77
fi
e2e_step funding "Verify register, delivery printout and both scoped decisions for $decision"
target="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-slosh-${E2E_RUN_ID}"
pilots=(env "CARGO_TARGET_DIR=$target" "CARGO_BUILD_BUILD_DIR=$target"
  cargo run --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 2 -p frob-conformance --example pilots --)
e2e_cmd --name register -- "${pilots[@]}" check --root "$E2E_REPO_ROOT" --json
e2e_assert_eq register_exit "$E2E_LAST_EXIT" 0
e2e_cmd --name printout -- "${pilots[@]}" printout --root "$E2E_REPO_ROOT" --check
e2e_assert_eq printout_exit "$E2E_LAST_EXIT" 0
for key in N19b-13 N19b-14; do
  e2e_cmd --name "funding_$key" -- "${pilots[@]}" fundable --root "$E2E_REPO_ROOT" --bead "$key" --json
  e2e_assert_eq "${key}_exit" "$E2E_LAST_EXIT" 0
  e2e_assert_json "${key}_bead" /bead "$key"
  e2e_assert_json "${key}_pilot" /mechanisms/0/pilot_ids/0 PILOT-HAB-01
  e2e_assert_json "${key}_funded" /fundable "$fundable"
  if [ "$fundable" = false ]; then
    e2e_assert_json "${key}_reason" /reason falsifier-holds
  fi
done
