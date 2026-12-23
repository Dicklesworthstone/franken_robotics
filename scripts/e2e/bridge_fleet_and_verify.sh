#!/usr/bin/env bash
# e2e: bead=UBR-04 milestone=M0 labels=m0,bridge,rch,beads,ops,solid seed=0 timeout_s=2400 needs=cpu
#
# Verifies rch fleet status, policy allow_bypass=false, zero bead dependency cycles,
# Rule 1 absolute-cargo refusal negative control, and isolated remote cargo check.
# Never deletes any file or directory (AGENTS.md Rule 6).
# Requires Bash 3.2+, jq and Mike Farah's yq v4.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

# Parse the effective top-level value. A comment or a quoted string is not
# a boolean. The scratch control must produce false, not a YAML parse error.
policy_check='(.allow_bypass | tag) == "!!bool" and .allow_bypass == false'

bridge_capacity() {
  jq -er '
    def count: type=="number" and .>=0 and floor==.;
    [.capacity[] | select(.kind=="group" and .name=="verification_debt" and .scope=="repository")]
    | select(length==1) | .[0]
    | select((.counted | count) and (.soft_limit | count))
    | select((has("hard_limit") | not) or ((.hard_limit | count) and .hard_limit>=.soft_limit))
    | [.counted, .soft_limit, (.hard_limit // "advisory")] | @tsv
  ' "$1"
}

bridge_export_matches() {
  jq -er --slurpfile rows "$2" '
    .has_more==false and .offset==0 and .total>0 and
    .total==(.issues|length) and .total==($rows|length) and
    .total==([.issues[].id]|unique|length) and
    (.issues | map([.id,.status]) | sort)==($rows | map([.id,.status]) | sort)
  ' "$1"
}

bridge_triage_matches() {
  jq -er --slurpfile list "$2" '
    .triage.project_health.counts as $counts
    | $counts.total==$list[0].total and
      $counts.by_status==(reduce $list[0].issues[] as $issue
        ({}; .[$issue.status] += 1))
  ' "$1"
}

bridge_workers() {
  jq -er '
    [.data.daemon.workers[] | select(.id=="trj" or .id=="ovh-b")]
    | (map(.id) | sort)==["ovh-b","trj"] and
      all(.[]; .status=="healthy" and .circuit_state=="closed" and .pressure_telemetry_fresh==true and
          (.pressure_state=="healthy" or .pressure_state=="warning") and
          ((.last_error // "") | contains("RCH-E330") | not))
  ' "$1"
}

bridge_remote_pass() {
  # rch writes the terminal execution record after any compiler output.
  # Require the selected worker to acknowledge the completed check.
  [[ -s $1 && -r $2 ]] || return 1
  if grep -Fq '[RCH] local' "$1" "$2"; then return 1; fi
  tail -n 1 "$1" | jq -er '
    .outcome=="completed" and .location=="remote" and .worker_id=="trj" and
    .remote_exit_code==0 and .admission.worker_id==.worker_id and
    .admission.strict_remote==true and .admission.terminal_acknowledged==true and
    (.admission.remote_build_id | type=="string" and length>0)
  '
}

if [[ ${BASH_SOURCE[0]} != "$0" ]]; then return 0; fi
export RCH_REQUIRE_REMOTE=1 RCH_QUEUE_WHEN_BUSY=1 CARGO_BUILD_JOBS=1
if [[ ${E2E_DRY_RUN:-0} == 1 ]]; then set -- --dry-run "$@"; fi
e2e_init "bridge_fleet_and_verify" "UBR-04" "$@"
# e2e_init moves to its scratch directory. Both br and rch need this checkout.
cd "$E2E_REPO_ROOT" || exit 2
TARGET_DIR="$(frob_target_dir "frob-ubr04-$E2E_RUN_ID")"
mkdir -p "$TARGET_DIR"
frob_disk_preflight "$TARGET_DIR" 6
frob_disk_preflight "$E2E_WORK_DIR" 1

e2e_step "stage1_policy_and_cycles" "Verify the effective closure policy and active dependency graph"
e2e_cmd --name policy -- yq eval -e "$policy_check" .beads/policy.yaml
e2e_assert_eq policy_exit "$E2E_LAST_EXIT" 0
e2e_assert_eq bypass_disabled "$(cat "$E2E_LAST_STDOUT")" true
printf 'allow_bypass: true\n' >"$E2E_WORK_DIR/unsafe-policy.yaml"
e2e_cmd --name bypass_enabled --expect-exit 1 -- yq eval -e "$policy_check" "$E2E_WORK_DIR/unsafe-policy.yaml"
e2e_assert_eq unsafe_policy_exit "$E2E_LAST_EXIT" 1
e2e_assert_eq unsafe_policy_rejected "$(cat "$E2E_LAST_STDOUT")" false

# Only the orchestrator flushes a wave. Read both surfaces without making
# one replace the other before the comparison.
ro=(--json --no-auto-flush --no-auto-import)
e2e_cmd --name br_dep_cycles -- br dep cycles "${ro[@]}"
e2e_assert_eq br_dep_cycles_exit "$E2E_LAST_EXIT" 0
e2e_assert_json active_cycles /active_count 0
e2e_cmd --name br_stats -- br stats "${ro[@]}"
e2e_assert_eq br_stats_exit "$E2E_LAST_EXIT" 0
stats=$E2E_LAST_STDOUT
capacity="$(bridge_capacity "$stats")" || { e2e_assert_eq capacity missing verification_debt; exit 1; }
IFS=$'\t' read -r counted soft hard <<<"$capacity"
e2e_metric review_soft_limit "$soft" issues --observe
if [[ $hard == advisory ]]; then
  # The owner made review debt advisory in 5a1585cf.
  e2e_metric verification_debt "$counted" issues --observe
else
  e2e_metric verification_debt "$counted" issues '<' "$hard"
fi
e2e_cmd --name br_ready -- br ready --limit 0 "${ro[@]}"
e2e_assert_eq br_ready_exit "$E2E_LAST_EXIT" 0
# br ready also includes the project's rework status. br stats counts open only.
e2e_assert_eq ready_open "$(jq '[.[] | select(.status=="open")] | length' "$E2E_LAST_STDOUT")" "$(jq -er '.summary.ready_issues' "$stats")"
e2e_metric ready_implementation "$(jq '[.[] | select(.issue_type=="task" or .issue_type=="bug" or .issue_type=="feature")] | length' "$E2E_LAST_STDOUT")" issues '>' 0

# Reduce the full list before logging it. Compare identifiers and states as
# well as counts so that equal-sized stale exports cannot pass.
e2e_cmd --name br_list -- br list --all --deferred --limit 0 --fields id,status "${ro[@]}"
e2e_assert_eq br_list_exit "$E2E_LAST_EXIT" 0
list=$E2E_LAST_STDOUT
e2e_metric list_count "$(jq -er '.total' "$list")" issues --observe
e2e_metric export_count "$(awk 'NF {n++} END {print n+0}' .beads/issues.jsonl)" issues --observe
parity=false
if bridge_export_matches "$list" .beads/issues.jsonl >/dev/null; then parity=true; fi
e2e_assert_eq jsonl_parity "$parity" true

e2e_cmd --name triage -- env GOMAXPROCS=2 bv --robot-triage
e2e_assert_eq triage_exit "$E2E_LAST_EXIT" 0
for key in total open closed; do
  e2e_assert_json "triage_$key" "/triage/project_health/counts/$key" "$(jq -er --arg key "${key}_issues" '.summary[$key]' "$stats")"
done
parity=false
if bridge_triage_matches "$E2E_LAST_STDOUT" "$list" >/dev/null; then parity=true; fi
e2e_assert_eq triage_statuses "$parity" true
# bv includes actionable work already in progress. Show both counts so
# that a disagreement with the tracker's ready filter is visible.
e2e_metric br_ready "$(jq -er '.summary.ready_issues' "$stats")" issues --observe
e2e_metric bv_actionable "$(jq -er '.triage.project_health.counts.actionable' "$E2E_LAST_STDOUT")" issues --observe

e2e_step "stage2_rule1_negative_control" "Verify absolute /cargo path is refused by envelope.sh"
guard="$E2E_REPO_ROOT/scripts/lib/envelope.sh"
refusal="$E2E_WORK_DIR/absolute-path.ndjson"
e2e_cmd --name abs_cargo_refused --expect-exit 4 -- \
  env "FROB_ENVELOPE_LOG_FILE=$refusal" bash "$guard" run -- "$E2E_WORK_DIR/absent/cargo" --version
e2e_assert_eq abs_cargo_refused_exit "$E2E_LAST_EXIT" 4
e2e_assert_eq absolute_path_guard "$(jq -r '.name' "$refusal")" envelope:absolute_cargo

e2e_step "stage3_rch_check" "Check rch status and isolated remote cargo check"
# On macOS /dp can name a different physical root on trj. Scope the
# documented no-alias mapping to this invocation, leaving the fleet alone.
if [[ $OSTYPE == darwin* && ${E2E_REPO_ROOT%/*} == "$HOME/projects" ]]; then
  export RCH_CANONICAL_PROJECT_ROOT="$HOME/projects" RCH_ALIAS_PROJECT_ROOT="$HOME/projects"
fi
e2e_cmd --name rch_status -- rch --json status
e2e_assert_eq rch_status_exit "$E2E_LAST_EXIT" 0
healthy=false
if bridge_workers "$E2E_LAST_STDOUT" >/dev/null; then healthy=true; fi
e2e_assert_eq worker_health "$healthy" true

e2e_cmd --name remote_cargo_check_frob_core -- \
  env "CARGO_TARGET_DIR=$TARGET_DIR" "FROB_ENVELOPE_LOG_FILE=$E2E_META_DIR/rch.ndjson" \
  bash "$guard" run --class E0 --cores 1 --mem-gib 8 --wall-s 900 -- \
  rch --json exec --worker trj --require-remote --source-content-receipt -- \
  cargo check --locked -j 1 -p frob-core --all-targets
e2e_assert_eq remote_cargo_check_frob_core_exit "$E2E_LAST_EXIT" 0
verified=false
if bridge_remote_pass "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" >/dev/null; then verified=true; fi
e2e_assert_eq acknowledged_on_trj "$verified" true
