#!/usr/bin/env bash
# Build-free tests of the admission and parity checks. Example records here
# exercise only the readers and never go through the E2E evidence writer.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
# shellcheck source=scripts/e2e/bridge_fleet_and_verify.sh
source scripts/e2e/bridge_fleet_and_verify.sh

reject() {
  if "$@" >/dev/null; then
    printf 'unexpected success: %s\n' "$*" >&2
    exit 1
  fi
}

scratch=$(mktemp -d "${TMPDIR:-/tmp}/frob-ubr04.XXXXXXXX")
preview() {
  local rc=0 output
  output=$(FROB_E2E_SEED=invalid "$BASH" scripts/e2e/bridge_fleet_and_verify.sh "$@") || rc=$?
  [[ $rc == 77 && $output == '[dry-run] bridge_fleet_and_verify.sh' ]]
}
preview --dry-run
E2E_DRY_RUN=1 preview

: "${policy_check:?missing top-level policy check}"
yq eval -e "$policy_check" .beads/policy.yaml
for value in true '"false"' null; do
  printf '# allow_bypass: false\nallow_bypass: %s\n' "$value" >"$scratch/policy.yaml"
  reject yq eval -e "$policy_check" "$scratch/policy.yaml"
done

debt='{"name":"verification_debt","kind":"group","scope":"repository","counted":47,"soft_limit":12}'
[[ $(bridge_capacity - <<<"{\"capacity\":[$debt]}") == $'47\t12\tadvisory' ]]
hard=$(jq -c '.hard_limit=16' <<<"$debt")
[[ $(bridge_capacity - <<<"{\"capacity\":[$hard]}") == $'47\t12\t16' ]]
reject bridge_capacity - <<<"{\"capacity\":[$debt,$debt]}"
reject bridge_capacity - <<<"{\"capacity\":[${debt/47/false}]}"
reject bridge_capacity - <<<"{\"capacity\":[${hard/16/0}]}"

live='{"issues":[{"id":"a","status":"open"},{"id":"b","status":"closed"}],"offset":0,"total":2,"has_more":false}'
printf '%s\n' '{"id":"b","status":"closed"}' '{"id":"a","status":"open"}' >"$scratch/export.jsonl"
bridge_export_matches - "$scratch/export.jsonl" <<<"$live"
reject bridge_export_matches - "$scratch/export.jsonl" <<<"${live/open/closed}"
reject bridge_export_matches - "$scratch/export.jsonl" <<<"${live/b/c}"
reject bridge_export_matches - "$scratch/export.jsonl" <<<"${live/false/true}"
reject bridge_export_matches - "$scratch/export.jsonl" <<<"${live/2/3}"

printf '%s\n' "$live" >"$scratch/list.json"
counts='{"triage":{"project_health":{"counts":{"total":2,"by_status":{"open":1,"closed":1}}}}}'
bridge_triage_matches - "$scratch/list.json" <<<"$counts"
reject bridge_triage_matches - "$scratch/list.json" <<<"${counts/open/in_progress}"
reject bridge_triage_matches - "$scratch/list.json" <<<"${counts/2/3}"

workers='{"data":{"daemon":{"workers":[
  {"id":"trj","status":"healthy","circuit_state":"closed","pressure_telemetry_fresh":true,"pressure_state":"healthy"},
  {"id":"ovh-b","status":"healthy","circuit_state":"closed","pressure_telemetry_fresh":true,"pressure_state":"warning"}
]}}}'
bridge_workers - <<<"$workers"
reject bridge_workers - <<<"${workers/trj/other}"
reject bridge_workers - <<<"${workers/closed/open}"
reject bridge_workers - <<<"${workers/true/false}"
reject bridge_workers - <<<"${workers/warning/critical}"
reject bridge_workers - < <(jq '.data.daemon.workers[1].last_error="RCH-E330"' <<<"$workers")

receipt='{"outcome":"completed","location":"remote","worker_id":"trj","remote_exit_code":0,"admission":{"worker_id":"trj","remote_build_id":"432","terminal_acknowledged":true,"strict_remote":true}}'
out="$scratch/receipt"
printf 'compiler output\n%s\n' "$receipt" >"$out"
bridge_remote_pass "$out" /dev/null
reject bridge_remote_pass "$out" <(printf '[RCH] local\n')
for bad in "${receipt/remote/local}" "${receipt/trj/other}" "${receipt/completed/synced}" \
           "${receipt/true/false}" "${receipt/:0/:101}" "${receipt/432/}" \
           "${receipt/strict_remote/unrelated}" '{}'; do
  printf '%s\n' "$bad" >"$out"
  reject bridge_remote_pass "$out" /dev/null
done

# No binary exists at this absolute path. The envelope itself must refuse it.
rc=0
FROB_ENVELOPE_LOG_FILE="$scratch/refusal.ndjson" bash scripts/lib/envelope.sh \
  run -- "$scratch/absent/cargo" --version || rc=$?
[[ $rc == 4 ]]
jq -e '.name=="envelope:absolute_cargo" and .status=="fail"' "$scratch/refusal.ndjson"
printf 'PASS fleet checks, export parity, policy controls and absolute cargo refusal\n'
