#!/usr/bin/env bash
# e2e: bead=frob-residual-subgroup-4s5lw milestone=M4 labels=control,geometry,symmetry gates= seed=0 timeout_s=3000 needs=cpu plants=
#
# Native controller lane. FROB_BIN must include the referee feature.
# The synthetic six-module replay and the supported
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

export FROB_STORE="${E2E_SCRATCH_DIR}/symmetry/ledger.db"
e2e_step static_contexts "Compare actual mechanical, observation and controller groups"
inspect_context() {
  local tag="$1" expected="$2" design="$3"
  shift 3
  e2e_cmd --name "$tag" -- "$FROB_BIN" control symmetry "$design" --task stand "$@" --json
  e2e_assert_eq "${tag}_mech" "$(jq -c '.result.mech.elements' "$E2E_LAST_STDOUT")" '["e","m_lr","m_fa","r"]'
  e2e_assert_eq "${tag}_use" "$(jq -c '.result.use.elements' "$E2E_LAST_STDOUT")" "$expected"
  e2e_assert_json "${tag}_synthetic" /evidence/origin/0 synthetic
}
inspect_context level '["e","m_lr","m_fa","r"]' quad-sym
inspect_context tilt '["e","m_fa"]' quad-sym --scene tilt-10deg
inspect_context strip '["e","m_fa"]' quad-sym --scene strip-left
inspect_context payload '["e","m_fa"]' quad-payload-left
e2e_assert_json payload_witness /result/obs/breakers/0/breaker payload
inspect_context lidar '["e","m_lr"]' quad-front-lidar
e2e_assert_json lidar_witness /result/obs/breakers/0/breaker lidar
inspect_context forward '["e","m_lr"]' quad-sym --twist-linear "0.5 0 0"
inspect_context yaw '["e","r"]' quad-sym --twist-angular "0 0 0.3"
inspect_context trot '["e","r"]' quad-sym --mode "FL RR"
inspect_context trot_forward '["e"]' quad-sym --mode "FL RR" --twist-linear "0.5 0 0"

e2e_step event_oracles "Check individual impact laws and simultaneous contact"
e2e_cmd --name event_tests -- cargo test --config profile.test.debug=0 -j 1 -p frob-control \
  --test symmetry_event -- --test-threads=1
for test in saltation_bouncing_ball two_feet_exchange perturbation_routes_agree grazing_flagged \
  four_foot_landing parity_error_caught coupled_step_counter_stops_before_the_denied_step; do
  # four_foot_landing prints its table, so its `ok` stands on a line of its own.
  e2e_assert_eq "event_$test" "$(awk -v t="$test" '$1=="test"{own=($2==t)} own && $NF=="ok" &&
    ($1=="test" || NF==1){n++; own=0} END{print n+0}' "$E2E_LAST_STDOUT")" 1
done
e2e_cmd --name no_trajectory_reduction -- cargo test --config profile.test.debug=0 -j 1 -p frob-control \
  --doc symmetry::event -- --test-threads=1
e2e_assert_eq event_scope "$(awk '/symmetry::event/ && /compile[ _]fail/ && /ok$/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 1

e2e_step landing "Check transported laws on both generators and every touchdown role"
landing=("$FROB_BIN" control symmetry quad-odd-soles --events landing --json)
e2e_expect_caught landing-budget -- "${landing[@]}" --task drop-landing --budget steps=255
e2e_assert_eq admission_exit "$E2E_LAST_EXIT" 4
e2e_assert_json admission_code /refusal/code FROB-REF-701
for event in drop graze; do
  e2e_cmd --name "${event}_landing" -- "${landing[@]}" --task "${event}-landing"
  e2e_assert_json "${event}_method" /result/method coupled-compliant-richardson
  e2e_assert_json "${event}_strict" /result/strict/status not-run
  e2e_assert_json "${event}_synthetic" /evidence/origin/0 synthetic
  e2e_assert_eq "${event}_pairs" "$(jq -r '.result.events | length' "$E2E_LAST_STDOUT")" 8
  if [ "$event" = drop ]; then
    e2e_assert_json coupled_steps /result/steps 256
  else
    e2e_assert_json no_grazing_derivatives /result/steps 0
    e2e_assert_eq no_grazing_residual "$(jq -r 'all(.result.events[]; (has("residual") or has("tolerance"))|not)' "$E2E_LAST_STDOUT")" true
  fi
  i=0
  for g in m_lr m_fa; do
    for foot in fl fr rl rr; do
      tag="${event}_${g}_${foot}"
      e2e_assert_json "${tag}_generator" "/result/events/$i/generator" "$g"
      e2e_assert_json "${tag}_role" "/result/events/$i/source" "$foot"
      e2e_assert_json "${tag}_law" "/result/events/$i/image_law" "$(e2e_get "/result/events/$i/source_law")"
      if [ "$event" = drop ]; then
        e2e_assert_json "${tag}_pass" "/result/events/$i/status" pass
        tolerance="$(e2e_get "/result/events/$i/tolerance")"
        e2e_metric "${tag}_richardson" "$tolerance" ratio '<' 1e-8
        for field in residual predicted realized; do
          e2e_metric "${tag}_$field" "$(e2e_get "/result/events/$i/$field")" ratio '<=' "$tolerance"
        done
      else
        e2e_assert_json "${tag}_flag" "/result/events/$i/status" flagged
        e2e_assert_json "${tag}_reason" "/result/events/$i/reason" grazing
        e2e_metric "${tag}_transversality" "$(e2e_get "/result/events/$i/transversality_norm")" ratio '<' 1e-2
      fi
      i=$((i + 1))
    done
  done
done
