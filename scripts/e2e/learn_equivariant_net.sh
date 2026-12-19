#!/usr/bin/env bash
# e2e: bead=frob-n23a-31-4cg47 milestone=M4 labels=learn,geometry,symmetry gates=GATE-CORTEX-03 seed=171 timeout_s=3300 needs=cpu plants=
# The CLI must link frontier-equivariant. Each dry run has a key and
# uses the native admission path. No policy is trained by this script.
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 4
e2e_init learn_equivariant_net frob-n23a-31-4cg47 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  printf '[dry-run] learn_equivariant_net.sh\n'
  exit 77
fi
cd "${E2E_REPO_ROOT}" || exit 1
export FROB_STORE="${E2E_SCRATCH_DIR}/equivariant/ledger.db"
receipt="sr:$(tr -d '[:space:]' < receipts/HEAD)"
base=(--task flat-velocity --tying equivariant --network "mlp:64,64,32" --dry-run --no-daemon)

check_origin() {
  local name="$1"
  e2e_assert_json "${name}_synthetic" /evidence/origin/0 synthetic
  e2e_assert_json "${name}_reality" /evidence/reality no-claim
  e2e_assert_json "${name}_receipt" /evidence/stack_receipt "$receipt"
}

check_cpu() {
  local tag="$1" outcome="$2"
  e2e_assert_eq "${tag}_in_process" "$(jq -r 'any(.warnings[]; .code=="executor-in-process") and
    (.delta.compute.run_demand != null)' "$E2E_LAST_STDOUT")" true
  # When a launcher owns the meter, the parent settles the shared row.
  if [ -z "${FROB_ENVELOPE_TOKEN:-}" ]; then
    e2e_assert_json "${tag}_settled" /delta/envelope_meter/outcome "$outcome"
  fi
}

check_layout() {
  local tag="$1" design="$2" group="$3" order="$4" weights="$5" parameters="$6"
  e2e_cmd --name "inspect_$tag" -- "$FROB_BIN" analyze symmetry "$design" --task flat-velocity --no-daemon --json
  check_origin "inspect_$tag"
  e2e_assert_json "${tag}_design" /result/design "$design"
  e2e_assert_json "${tag}_mech_name" /result/mech/name C2xC2
  e2e_assert_json "${tag}_obs_name" /result/obs/name "$group"
  e2e_metric "${tag}_mechanical_order" "$(e2e_get /result/mech/order)" count '==' 4
  e2e_metric "${tag}_observed_order" "$(e2e_get /result/obs/order)" count '==' "$order"
  e2e_assert_eq "${tag}_maps" "$(jq -r '(.result.representations|length)==.result.obs.order and
    all(.result.representations[]; (.observations.signs|length)==15 and (.actions.signs|length)==8)' "$E2E_LAST_STDOUT")" true
  if [ "$tag" = lidar ]; then
    e2e_assert_json lidar_moved /result/breakers/0/element m_fa
    e2e_assert_json lidar_changed /result/breakers/0/edits/0/path /calibration/4
    e2e_assert_json lidar_repaired_order /result/breakers/0/predicted_obs/order 4
  fi
  e2e_cmd --name "count_$tag" -- "$FROB_BIN" train start "$design" "${base[@]}" --key "eqn-dry-$tag" --json
  check_origin "count_$tag"
  check_cpu "count_$tag" completed
  e2e_assert_json "${tag}_admitted" /result/obs/name "$group"
  e2e_assert_json "${tag}_group" /result/group obs
  e2e_assert_json "${tag}_preview_only" /result/job_created false
  e2e_assert_json "${tag}_no_empirical_claim" /result/empirical_check pending-physical-collection
  e2e_metric "${tag}_hidden_weights" "$(e2e_get /result/hidden_weights/0)" count '==' "$weights"
  e2e_metric "${tag}_readout_hidden_weights" "$(e2e_get /result/hidden_weights/1)" count '==' "$((weights / 2))"
  e2e_metric "${tag}_parameters" "$(e2e_get /result/free_parameters)" count '==' "$parameters"
}

e2e_step layouts "Read discovered actions and count actual actor and critic parameters"
check_layout quad velocity-quad-sym C2xC2 4 16384 51683
check_layout lidar velocity-quad-front-lidar C2 2 8192 27109

e2e_step reject "Refuse an excluded generator and a trivial action before training"
e2e_expect_refusal FROB-REF-161 3 -- "$FROB_BIN" train start velocity-quad-front-lidar \
  "${base[@]}" --group mech --key eqn-dry-mech --json
check_cpu mechanical failed
e2e_assert_json mechanical_requested /refusal/observed 4
e2e_assert_json mechanical_available /refusal/required 2
e2e_assert_json mechanical_pointer /refusal/pointer group
e2e_assert_eq mechanical_breaker "$(jq -r '.refusal.message|contains("m_fa") and contains("front lidar")' "$E2E_LAST_STDOUT")" true
e2e_assert_eq mechanical_repairs "$(jq -r '.refusal.repairs |
    length == 2 and .[0].action == "Use --group obs" and
    (.[1].action | contains("assert-symmetry") and contains("metamorphic"))' "$E2E_LAST_STDOUT")" true
e2e_expect_refusal FROB-REF-598 3 -- "$FROB_BIN" train start velocity-quad-loaded \
  "${base[@]}" --key eqn-dry-triv --json
check_cpu trivial failed
e2e_assert_json trivial_pointer /refusal/pointer tying
e2e_assert_eq trivial_wording "$(jq -r '.refusal.message|contains("tying-group-trivial")' "$E2E_LAST_STDOUT")" true
e2e_assert_eq trivial_repairs "$(jq -r '.refusal.repairs |
    length == 2 and (.[0].action | endswith("--tying none")) and
    (.[1].action | startswith("frob analyze symmetry velocity-quad-loaded "))' "$E2E_LAST_STDOUT")" true
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" train start velocity-quad-sym \
  --task flat-velocity --tying none --group obs --dry-run --no-daemon --key eqn-dry-group --json
e2e_assert_eq malformed_request_unmetered "$(jq -r '
  .cost.cpu_core_s == 0 and .cost.gpu_s == 0 and .cost.wall_ms == 0 and
  .delta.compute.run_demand == null and .delta.envelope_meter == null' "$E2E_LAST_STDOUT")" true
