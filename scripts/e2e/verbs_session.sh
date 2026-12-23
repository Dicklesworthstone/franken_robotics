#!/usr/bin/env bash
# e2e: bead=VERBS-session milestone=M0 labels=tether,verbs,verb:session.* gates=GATE-TETHER-02 seed=1 timeout_s=120 needs=cpu,mcp,frobd plants=alias,missing-row,renamed-field
# Cluster `session` (session.focus, session.open, session.show, session.close) conformance + CLI/MCP parity.
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
# shellcheck source=scripts/e2e/verbs_lib.sh
source "${SCRIPT_DIR}/verbs_lib.sh"

FAST_OFFLINE=0
FILTERED_ARGS=()
for arg in "$@"; do
  if [ "${arg}" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    FILTERED_ARGS+=("${arg}")
  fi
done

if [ "${#FILTERED_ARGS[@]}" -gt 0 ]; then
  e2e_init verbs_session VERBS-session "${FILTERED_ARGS[@]}"
else
  e2e_init verbs_session VERBS-session
fi

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "dry-run requested"
  exit 77
fi

e2e_step session_registry "Check session cluster registry rows, schemas, and negative-control plants"
PLANT_MODE="none"
if e2e_plant alias; then PLANT_MODE="alias"; fi
if e2e_plant missing-row; then PLANT_MODE="missing-row"; fi
if e2e_plant renamed-field; then PLANT_MODE="renamed-field"; fi

AUDIT_PY="${E2E_WORK_DIR}/session_registry_audit.py"
cat > "${AUDIT_PY}" <<'PY'
import json
import pathlib
import sys
import tomllib

repo = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

verbs_doc = tomllib.loads((repo / "registries/verbs.toml").read_text(encoding="utf-8"))
rows = [v for v in verbs_doc.get("verb", []) if v.get("cluster") == "session"]

if plant == "alias":
    rows.append(dict(rows[0], name="session.list"))
elif plant == "missing-row":
    rows = rows[:-1]

names = sorted(r["name"] for r in rows)
expected = ["session.close", "session.focus", "session.open", "session.show"]
expected_set = set(expected)
names_set = set(names)
other_errors = []
no_alias = len(names) == len(names_set) and names_set.issubset(expected_set)
no_missing_row = expected_set.issubset(names_set)
no_renamed_field = True

expected_kinds = {
    "session.close": ("mutate", False),
    "session.focus": ("mutate", True),
    "session.open": ("mutate", False),
    "session.show": ("read", False),
}

for r in rows:
    if r["name"] in expected_kinds:
        wk, wko = expected_kinds[r["name"]]
        if r.get("kind") != wk or bool(r.get("key_optional", False)) != wko:
            other_errors.append(f"{r['name']}: kind/key_optional mismatch")
    if r.get("capabilities") or not r.get("public"):
        other_errors.append(f"{r['name']}: session rows must be public with empty capabilities")
    out_id = r["output_schema"]
    fname = out_id.replace("/", ".") + ".json"
    schema_path = repo / "schemas/verbs" / fname
    if not schema_path.is_file():
        other_errors.append(f"missing output schema {schema_path}")
    else:
        sdoc = json.loads(schema_path.read_text(encoding="utf-8"))
        if plant == "renamed-field" and r["name"] == "session.show":
            sdoc["$id"] = "frob.session.show.out/1-renamed-breaking"
        if sdoc.get("$id") != out_id:
            no_renamed_field = False

errors = list(other_errors)
if not no_alias:
    errors.append(f"alias violation: extra/duplicate session rows in {names}")
if not no_missing_row:
    errors.append(f"missing-row violation: session rows {names} missing {sorted(expected_set - names_set)}")
if not no_renamed_field:
    errors.append("renamed-field violation: breaking schema $id mismatch")

out = {
    "cluster": "session",
    "registry_verbs": len(rows),
    "no_alias": no_alias,
    "no_missing_row": no_missing_row,
    "no_renamed_field": no_renamed_field,
    "other_errors": len(other_errors),
    "errors": errors,
}
print(json.dumps(out))
if errors:
    for e in errors:
        print(f"ERROR: {e}", file=sys.stderr)
    sys.exit(1)
PY
e2e_cmd --expect-exit 0,1 --name session_registry_audit -- python3 "${AUDIT_PY}" "${E2E_REPO_ROOT}" "${PLANT_MODE}"
e2e_assert_json "session_no_alias" "/no_alias" "true"
e2e_assert_json "session_no_missing-row" "/no_missing_row" "true"
e2e_assert_json "session_no_renamed-field" "/no_renamed_field" "true"
e2e_assert_json "session_other_errors" "/other_errors" "0"
e2e_metric "registry_verbs" "4" "count"

if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

if [ "${FAST_OFFLINE}" = "1" ] || [ ! -x "${FROB_BIN:-}" ]; then
  if [ "${FAST_OFFLINE}" = "1" ]; then
    e2e_skip "fast-offline mode requested; live CLI/MCP surface stages skipped"
    exit 0
  fi
  e2e_skip "A built frob binary is required for live session CLI/MCP conformance"
  exit 77
fi

session_linked=true
for verb in focus open show close; do
  name="session.${verb}"
  case "${verb}" in
    show) kind="read" ;;
    *) kind="mutate" ;;
  esac
  e2e_step "sess_${verb}" "Check ${name} capabilities, help, M0/M1 dispatch, and 802 refusal"
  e2e_cmd --name "${verb}_cap" -- "${FROB_BIN}" capabilities --verb "${name}" --json
  e2e_assert_json "${verb}_cap_name" /result/capabilities/0/verb "${name}"
  e2e_assert_json "${verb}_cap_kind" /result/capabilities/0/kind "${kind}"
  e2e_assert_json "${verb}_cap_milestone" /result/capabilities/0/first_milestone "M0"
  linked="$(e2e_get /result/capabilities/0/linked)"

  e2e_cmd --name "${verb}_help" -- "${FROB_BIN}" session "${verb}" --help --json
  e2e_assert_json "${verb}_help_entry" /result/entry/name "${name}"
  example="$(e2e_get /result/examples/0)"
  IFS=' ' read -r -a argv <<< "${example}"
  e2e_assert_eq "${verb}_example_path" "${argv[0]} ${argv[1]} ${argv[2]}" "frob session ${verb}"
  if [ "${linked}" = "true" ]; then
    e2e_cmd --name "${verb}_example" --expect-exit 0,2 -- "${FROB_BIN}" "${argv[@]:1}"
    e2e_assert_json "${verb}_example_ok" /ok true
  else
    session_linked=false
    e2e_expect_refusal FROB-REF-724 5 -- "${FROB_BIN}" "${argv[@]:1}"
  fi
  e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" "${argv[@]:1}" --misspelt-parameter
done

if [ "${session_linked}" = true ]; then
  e2e_step local_target "An explicit local session never falls back to the active session"
  local_env=(env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/local.db" "FROB_SESSION_STATE=${E2E_WORK_DIR}/local.sessions.json")
  cli=("${FROB_BIN}" --no-daemon --json session)
  e2e_expect_refusal FROB-REF-805 3 -- "${local_env[@]}" "${cli[@]}" open --namespace alpha
  e2e_assert_json open_requires_key /refusal/pointer /idempotency_key
  e2e_cmd --name unkeyed_open_created_no_state -- test ! -e "${E2E_WORK_DIR}/local.sessions.json"
  e2e_cmd --name default_tools -- "${local_env[@]}" "${cli[@]}" show
  e2e_assert_json initial_focus /result/focus orient
  e2e_assert_eq initial_base_tool "$(jq -r '.result.tools | index("session_focus") != null' "${E2E_LAST_STDOUT}")" true
  open_alpha=(open --namespace alpha --key open-alpha
    --scopes "sim:run,design:write,sim:run" --budget "gpu_s=2,episodes=3")
  expected_scopes='["design:write","sim:run"]'
  e2e_cmd --name open_alpha -- "${local_env[@]}" "${cli[@]}" "${open_alpha[@]}"
  alpha="$(e2e_get /result/session)"
  e2e_assert_eq opened_scopes "$(jq -c '.result.scopes' "${E2E_LAST_STDOUT}")" "${expected_scopes}"
  e2e_cmd --name open_beta -- "${local_env[@]}" "${cli[@]}" open --namespace beta --key open-beta
  beta="$(e2e_get /result/session)"
  e2e_expect_refusal FROB-REF-805 3 -- "${local_env[@]}" "${cli[@]}" close
  e2e_assert_json close_requires_key /refusal/pointer /idempotency_key
  e2e_cmd --name still_active -- "${local_env[@]}" "${cli[@]}" show
  e2e_assert_json unkeyed_close_preserves_active /result/namespace beta
  e2e_cmd --name focus_alpha -- "${local_env[@]}" "${cli[@]}" focus mission --session "${alpha}"
  focused="$(jq -c '[.result.tools[].name]' "${E2E_LAST_STDOUT}")"
  e2e_assert_eq mission_and_base "$(jq -r 'index("mission_check") != null and index("session_focus") != null' <<<"${focused}")" true
  for invalid in wm weights base; do
    e2e_expect_refusal FROB-REF-802 3 -- "${local_env[@]}" "${cli[@]}" focus "${invalid}" --session "${alpha}"
    e2e_assert_json "reject_${invalid}" /refusal/pointer /cluster
  done
  e2e_cmd --name retry_open_alpha -- "${local_env[@]}" "${cli[@]}" "${open_alpha[@]}"
  e2e_assert_json open_replayed /idempotent_replay true
  e2e_assert_json opening_focus /result/focus orient
  e2e_assert_json opening_identifier /result/session "${alpha}"
  e2e_assert_eq replayed_scopes "$(jq -c '.result.scopes' "${E2E_LAST_STDOUT}")" "${expected_scopes}"
  e2e_cmd --name show_alpha -- "${local_env[@]}" "FROB_SESSION=${alpha}" "${cli[@]}" show
  e2e_assert_json current_focus /result/focus mission
  e2e_assert_eq saved_scopes "$(jq -c '.result.scopes' "${E2E_LAST_STDOUT}")" "${expected_scopes}"
  e2e_assert_json saved_episodes /result/budgets_left/episodes 3
  e2e_assert_json saved_gpu_budget /result/budgets_left/gpu_s 2
  e2e_assert_eq same_tools "$(jq -c '.result.tools' "${E2E_LAST_STDOUT}")" "${focused}"

  missing=s:ffffffffffffffff
  e2e_expect_refusal FROB-REF-802 3 -- "${local_env[@]}" "FROB_SESSION=${missing}" "${cli[@]}" show
  e2e_assert_json unknown_show /refusal/pointer /session
  e2e_expect_refusal FROB-REF-802 3 -- "${local_env[@]}" "${cli[@]}" focus mission --session "${missing}"
  e2e_assert_json unknown_focus /refusal/pointer /session
  e2e_expect_refusal FROB-REF-802 3 -- "${local_env[@]}" "${cli[@]}" close --session "${missing}" --key close-alpha
  e2e_assert_json unknown_close /refusal/pointer /session

  e2e_cmd --name close_alpha -- "${local_env[@]}" "FROB_SESSION=${alpha}" "${cli[@]}" close --key close-alpha
  e2e_assert_json released_alpha /result/released/0 "${alpha}"
  e2e_cmd --name retry_alpha -- "${local_env[@]}" "${cli[@]}" close --session "${alpha}" --key close-alpha
  e2e_assert_json close_replayed /idempotent_replay true
  e2e_assert_json replayed_alpha /result/released/0 "${alpha}"
  e2e_expect_refusal FROB-REF-803 7 -- "${local_env[@]}" "${cli[@]}" close --session "${beta}" --key close-alpha
  e2e_assert_json other_close_key /refusal/pointer /idempotency_key
  e2e_expect_refusal FROB-REF-802 3 -- "${local_env[@]}" "FROB_SESSION=${alpha}" "${cli[@]}" close --key stale
  e2e_assert_json closed_session /refusal/pointer /session
  e2e_cmd --name still_active -- "${local_env[@]}" "${cli[@]}" show
  e2e_assert_json beta_still_active /result/namespace beta
  e2e_assert_json beta_still_oriented /result/focus orient

  e2e_step store_only "Separate CLI invocations preserve a session beside its configured ledger"
  store_env=(env -u FROB_SESSION -u FROB_SESSION_STATE -u FROB_STATE "FROB_STORE=${E2E_WORK_DIR}/standalone.db")
  e2e_cmd --name store_open -- "${store_env[@]}" "${cli[@]}" open --namespace standalone --key store-open
  standalone="$(e2e_get /result/session)"
  e2e_cmd --name store_focus -- "${store_env[@]}" "${cli[@]}" focus mission --session "${standalone}"
  e2e_cmd --name store_retry -- "${store_env[@]}" "${cli[@]}" open --namespace standalone --key store-open
  e2e_assert_json store_open_replayed /idempotent_replay true
  e2e_assert_json store_replayed_identifier /result/session "${standalone}"
  e2e_cmd --name store_show -- "${store_env[@]}" "${cli[@]}" show
  e2e_assert_json store_namespace /result/namespace standalone
  e2e_assert_json store_preserved_focus /result/focus mission
  e2e_cmd --name other_store -- "${store_env[@]}" "FROB_STORE=${E2E_WORK_DIR}/local.db" "${cli[@]}" show
  e2e_assert_json independent_store /result/namespace beta
  e2e_cmd --name explicit_state -- "${store_env[@]}" "FROB_SESSION_STATE=${E2E_WORK_DIR}/local.sessions.json" "${cli[@]}" show
  e2e_assert_json explicit_state_wins /result/namespace beta
  e2e_cmd --name store_close -- "${store_env[@]}" "${cli[@]}" close --key store-close
  e2e_assert_json store_released /result/released/0 "${standalone}"
  e2e_cmd --name store_close_retry -- "${store_env[@]}" "${cli[@]}" close --key store-close
  e2e_assert_json store_close_replayed /idempotent_replay true
  e2e_assert_json store_release_replayed /result/released/0 "${standalone}"
  e2e_cmd --name separate_sidecar -- jq -e '.schema == "frob.session.state/1"' "${E2E_WORK_DIR}/standalone.sessions.json"

  e2e_step concurrent_open "Separate CLI processes retain every acknowledged session"
  e2e_cmd --name concurrent_open -- "${local_env[@]}" python3 -c '
from concurrent.futures import ThreadPoolExecutor
import json, subprocess, sys

def call(*args):
    command = [sys.argv[1], "--no-daemon", "--json", "session", *args]
    return json.loads(subprocess.check_output(command, timeout=30))["result"]

def start(i):
    name = f"parallel-{i}"
    result = call("open", "--namespace", name, "--key", name)
    return result["session"], name

def retained(pair):
    sid, name = pair
    return call("show", "--session", sid)["namespace"] == name

with ThreadPoolExecutor(max_workers=4) as pool:
    opened = list(pool.map(start, range(12)))
    resolved = sum(pool.map(retained, opened))
print(json.dumps({"distinct": len({sid for sid, _ in opened}), "retained": resolved}))
' "${FROB_BIN}"
  e2e_assert_json distinct_sessions /distinct 12
  e2e_assert_json retained_sessions /retained 12

  e2e_step damaged_state "A broken receipt cannot release a key or overwrite the saved sessions"
  damaged="${E2E_WORK_DIR}/damaged.sessions.json"
  damaged_env=(env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/damaged.db" "FROB_SESSION_STATE=${damaged}")
  jq -ce 'del(.open_receipts["open-alpha"].digest)' "${E2E_WORK_DIR}/local.sessions.json" > "${damaged}"
  cp "${damaged}" "${damaged}.before"
  e2e_expect_refusal FROB-REF-802 3 -- "${damaged_env[@]}" "${cli[@]}" show
  e2e_assert_json damaged_receipt_read /refusal/pointer /open_receipts/open-alpha/digest
  e2e_expect_refusal FROB-REF-802 3 -- "${damaged_env[@]}" "${cli[@]}" open --namespace other --key open-alpha
  e2e_assert_json damaged_receipt_write /refusal/pointer /open_receipts/open-alpha/digest
  e2e_cmd --name preserved_state -- cmp "${damaged}.before" "${damaged}"
fi

verbs_cluster_conformance "session" "${FROB_MILESTONE:-M0}"
