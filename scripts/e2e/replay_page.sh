#!/usr/bin/env bash
# e2e: bead=RC2-27 milestone=M1 labels=m1,referee,viewer,telemetry,solid gates= seed=0 timeout_s=1700 needs=cpu plants=swapped-poses,changed-trace
# A prebuilt referee CLI and MCP server, the pinned launcher and a private ledger.
# --verify-plants exercises two data corruptions without a product mutation.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
  printf '%s\n' 'sim run: cart, cart at rest, quadruped-12 for ten seconds' \
    'design: import, identical-XML edit refusal, typed cart with default ground' \
    'telemetry export-html: CLI, MCP, comparison, byte repeat, two viewports offline' \
    'controls: swapped-poses, changed-trace'
  exit 77
fi
: "${FROB_BIN:?set FROB_BIN to the optimized referee CLI}"
FROB_E2E_TOOL="${FROB_E2E_TOOL:-$(dirname "$FROB_BIN")/frob-e2e}"
FROB_MCP_BIN="${FROB_MCP_BIN:-$(dirname "$FROB_BIN")/frob-mcp}"
for bin in "$FROB_BIN" "$FROB_E2E_TOOL" "$FROB_MCP_BIN"; do
  if [[ ! -x "$bin" || "$bin" != /* ]]; then
    printf 'Missing prebuilt binary or non-absolute executable path: %s\n' "$bin" >&2
    exit 2
  fi
done
export FROB_E2E_TOOL FROB_MCP_BIN FROB_BIN PYTHONDONTWRITEBYTECODE=1
if [[ ${1:-} == --verify-plants ]]; then
  exec bash "$here/run-all.sh" --script replay_page --verify-plants
fi
if [[ ${1:-} != --bounded ]]; then
  frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
  # Chromium reserves more address space than the guard's Linux backstop allows and
  # dies at its start. The guard still ends the run above 8 GiB of memory in use.
  export FROB_ENVELOPE_NO_RLIMIT_AS=1
  frob_envelope_run --class E0 --mem-gib 8 --cores 4 --wall-s 1650 -- \
    bash "$here/replay_page.sh" --bounded "$@"
  exit 0
fi
shift
E2E_SCRATCH_ROOT="${E2E_SCRATCH_ROOT:-$(frob_scratch_dir e2e-replay)}"
export E2E_SCRATCH_ROOT
e2e_init replay_page RC2-27 "$@"
cd "$E2E_WORK_DIR" || exit 2
export FROB_STORE="$E2E_WORK_DIR/replay.db"
export FROB_REPLAY_BROWSER="${FROB_REPLAY_BROWSER:-chromium}"
case "$(uname -s)-$(uname -m)" in
  Darwin-arm64) platform=macos-arm64; dist=darwin-arm64 ;;
  Linux-x86_64) platform=linux-x86_64; dist=linux-x64 ;;
  *) e2e_skip "No locked browser for this host"; exit 77 ;;
esac
node="$E2E_REPO_ROOT/target/browsers/node-v26.15.0-$platform/node-v26.15.0-$dist/bin/node"
probe="$E2E_REPO_ROOT/viewer/build/replay_probe.mjs"
if [[ ! -x "$node" ]]; then
  e2e_skip "The pinned browser and Node runtime are required"
  exit 77
fi
load_average() {
  e2e_metric "$1_load" "$(python3 -c 'import os;print(os.getloadavg()[0])')" load --observe
}
simulate() {
  local key="$1"
  shift
  load_average "$key"
  e2e_cmd --name "$key" -- "$FROB_BIN" sim run "$@" --tier referee \
    --key "$key" --no-daemon --json
  e2e_assert_json "${key}_completed" /result/outcome completed
  e2e_assert_json "${key}_profile" /result/scene/contact_profile/name round-newton
  e2e_assert_json "${key}_estimated" /evidence/class Estimated
  e2e_assert_json "${key}_no_authorization" /result/execution_authorized false
}
page() {
  local label="$1" run="$2" size
  shift 2
  load_average "export_$label"
  e2e_cmd --name "export_$label" -- "$FROB_BIN" telemetry export-html \
    "$run" --out "$label.html" "$@" --no-daemon --json
  e2e_assert_json "${label}_exported" /ok true
  e2e_assert_json "${label}_run" /result/runs/0/run "$run"
  e2e_assert_json "${label}_class" /result/runs/0/evidence_class Estimated
  e2e_assert_json "${label}_authorization" /authorization/execution_authorized false
  e2e_assert_json "${label}_safety" /authorization/hardware_safety_signoff false
  e2e_assert_json "${label}_reality" /authorization/sim_to_real_certified false
  e2e_assert_file "${label}_page" "exports/$label.html"
  size="$(wc -c < "exports/$label.html" | tr -d '[:space:]')"
  e2e_assert_json "${label}_reported_size" /result/bytes "$size"
  e2e_assert_num "${label}_cap" "$size" '<=' "$(e2e_get /result/cap_bytes)" bytes
  e2e_assert_num "${label}_hard_cap" "$size" '<=' 15000000 bytes
  e2e_assert_num "${label}_page_budget" "$(e2e_get /result/sizes/page_bytes)" '<=' 600000 bytes
  e2e_assert_json "${label}_digest" /result/blake3 "$(b3sum --no-names "exports/$label.html")"
  cp "$E2E_LAST_STDOUT" "exports/$label.json"
}
browser_checks() {
  local plant="$1" label view prefix
  shift
  load_average browser
  e2e_cmd --name offline -- "$node" "$probe" "$E2E_WORK_DIR/exports" "$plant" "$@"
  for label in "$@"; do
    e2e_assert_json "${label}_no_network" "/$label/requests" 0
    e2e_assert_json "${label}_no_console_errors" "/$label/console_errors" 0
    for view in 0 1; do
      prefix="/$label/views/$view"
      e2e_metric "${label}_first_frame_$view" "$(e2e_get "$prefix/first_ms")" ms --observe
      e2e_assert_num "${label}_view_${view}_samples" "$(e2e_get "$prefix/frames")" '>=' 20 frames
      e2e_assert_num "${label}_view_${view}_position:swapped-poses" \
        "$(e2e_get "$prefix/max_mm")" '<=' 0.1 mm
      e2e_assert_num "${label}_view_${view}_rotation:swapped-poses" \
        "$(e2e_get "$prefix/max_deg")" '<=' 0.1 deg
      e2e_assert_file "${label}_shot_$view" "exports/$(e2e_get "$prefix/screenshot")"
    done
    if [[ "$label" == quad ]]; then
      e2e_assert_num upward_support "$(e2e_get /quad/vertical_n)" '>' 0 N
      e2e_assert_num arrow_sum_error "$(e2e_get /quad/support_error)" '<=' 0.02 fraction
    fi
  done
}

e2e_step cart "Two driven wheels on a level floor"
e2e_cmd --name cart_fixture -- python3 "$here/replay_inputs.py" cart "$E2E_REPO_ROOT/fixtures/flagship/cart-60.xml"
e2e_assert_file cart_fixture cart.xml
simulate cart_driven cart.xml --scene flat --hold home --seconds 2
cart="$(e2e_get /result/run)"
cart_design="$(e2e_get /result/scene/design_document/design_id)"
e2e_assert_num cart_moved "$(e2e_get /result/scene/base/displacement_xy_m)" '>' 0.1 m
page cart "$cart"
cart_digest="$(e2e_get /result/blake3)"
if e2e_plant changed-trace; then
  e2e_step mutation "A single altered episode byte must invalidate the export"
  e2e_cmd --name alter_copy -- python3 "$here/replay_inputs.py" changed-trace "$cart"
  e2e_assert_json one_byte /bytes_changed 1
  e2e_cmd --name replay_copy --expect-exit 0,3 -- env "FROB_STORE=$E2E_WORK_DIR/altered.db" \
    "$FROB_BIN" telemetry export-html "$cart" --out altered.html --no-daemon --json
  if [[ "$E2E_LAST_EXIT" == 3 ]]; then
    e2e_assert_json exact_refusal /refusal/code FROB-REF-802
    e2e_assert_json rejected_episode /refusal/observed "unreadable row"
    e2e_assert_json episode_key /refusal/required "$cart/0/0"
    e2e_assert_eq no_partial_page "$(test ! -e exports/altered.html && echo absent || echo present)" absent
  fi
  e2e_assert_eq "clean_trace_reproduces:changed-trace" "$E2E_LAST_EXIT" 0
  exit 0
fi
if e2e_plant swapped-poses; then
  e2e_step mutation "Interchange two packed bodies in a separate copy of the page"
  browser_checks swapped-poses cart
  exit 0
fi
e2e_step retained_design "Import the source and distinguish a control edit with identical robot XML"
e2e_cmd --name import_cart -- "$FROB_BIN" design import cart.xml --out original.fbot --no-daemon --json
e2e_assert_json imported_identity /result/design_id "$cart_design"
page source_document "$cart" --source original.fbot
e2e_assert_json supplied_same_page /result/blake3 "$cart_digest"
e2e_cmd --name supplied_bytes -- cmp exports/cart.html exports/source_document.html
e2e_cmd --name changed_design -- "$FROB_BIN" design edit original.fbot \
  --set control_period=15ms --out changed.fbot --no-daemon --json
e2e_assert_json control_change /result/changes/0/field control_period
e2e_expect_refusal FROB-REF-802 3 -- "$FROB_BIN" telemetry export-html \
  "$cart" --source changed.fbot --out substituted.html --json --no-daemon
e2e_assert_json wrong_document /refusal/code FROB-REF-802
e2e_assert_json wrong_input /refusal/pointer /source
e2e_assert_eq no_substitution "$(test ! -e exports/substituted.html && echo absent || echo present)" absent
e2e_step generated_design "Recompile the canonical cart on its implicit ground"
e2e_cmd --name template_cart -- "$FROB_BIN" design new cart --out template.fbot --json --no-daemon
template_id="$(e2e_get /result/design_id)"
simulate template_motion template.fbot --seconds 0.2
template_run="$(e2e_get /result/run)"
template_digest="$(e2e_get /result/final_state_digest)"
e2e_assert_json template_identity /result/scene/design_document/design_id "$template_id"
e2e_assert_json template_floor /result/scene/ground/friction 0.8
page template "$template_run"
e2e_assert_json template_replayed /result/runs/0/final_state_digest "$template_digest"
e2e_cmd --name replay_template -- "$FROB_BIN" sim replay --run "$template_run" --world 0 \
  --key replay-template --no-daemon --json
e2e_assert_json template_bitwise /result/result Bitwise
e2e_assert_json template_steps /result/to 100
e2e_step comparison "Run the same cart without drive on the same floor"
simulate cart_idle cart.xml --scene flat --seconds 1
other="$(e2e_get /result/run)"
page compare "$cart" --compare "$other"
e2e_assert_json other_run /result/runs/1/run "$other"
e2e_assert_json same_world /result/runs/1/world_id "$(e2e_get /result/runs/0/world_id)"
e2e_step standing "Ten seconds of quadruped contact and a byte-identical second export"
simulate stand quadruped-12 --hold home --seconds 10
quad="$(e2e_get /result/run)"
profile="$(e2e_get /result/scene/contact_profile)"
final_state="$(e2e_get /result/final_state_digest)"
page quad "$quad"
e2e_assert_json ten_seconds /result/runs/0/frame_count 601
e2e_assert_json profile_includes_limits /result/runs/0/contact_profile "$profile"
e2e_assert_json recorded_end_state /result/runs/0/final_state_digest "$final_state"
e2e_metric ten_second_size "$(e2e_get /result/bytes)" bytes --observe
page again "$quad"
e2e_assert_digest_eq repeat_bytes "$(b3sum --no-names exports/quad.html)" "$(b3sum --no-names exports/again.html)"
e2e_cmd --name repeat_identical -- cmp exports/quad.html exports/again.html
e2e_step mcp "The stdio tool exports the same recorded run and page bytes"
request="$(python3 -c 'import json,sys;print(json.dumps({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":"telemetry_export_html","arguments":{"run":sys.argv[1],"out":"mcp.html"}}}))' "$cart")"
e2e_cmd --name mcp_export -- "$FROB_MCP_BIN" --stdio-once "$request"
e2e_assert_json mcp_success /result/isError false
e2e_assert_json mcp_verb /result/structuredContent/verb telemetry.export-html
e2e_assert_json mcp_digest /result/structuredContent/result/blake3 "$cart_digest"
e2e_assert_digest_eq cli_and_mcp "$cart_digest" "$(b3sum --no-names exports/mcp.html)"
e2e_cmd --name surface_bytes -- cmp exports/cart.html exports/mcp.html
e2e_step offline "Desktop and narrow file views with no network permission"
browser_checks none cart quad compare
