#!/usr/bin/env bash
# e2e: bead=VERBS-operator milestone=M0 labels=tether,verbs,verb:operator.* gates=GATE-TETHER-02 seed=1 timeout_s=120 needs=cpu,mcp,frobd plants=alias,missing-row,renamed-field,interim-dropped
# Cluster `operator` (doctor, capabilities, robot-docs, schema) conformance + live CLI/MCP parity.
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
  e2e_init verbs_operator VERBS-operator "${FILTERED_ARGS[@]}"
else
  e2e_init verbs_operator VERBS-operator
fi

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "dry-run requested"
  exit 77
fi

e2e_step operator_registry "Check operator cluster registry rows, schemas, and negative-control plants"
PLANT_MODE="none"
if e2e_plant alias; then PLANT_MODE="alias"; fi
if e2e_plant missing-row; then PLANT_MODE="missing-row"; fi
if e2e_plant renamed-field; then PLANT_MODE="renamed-field"; fi
if e2e_plant interim-dropped; then PLANT_MODE="interim-dropped"; fi

AUDIT_PY="${E2E_WORK_DIR}/operator_registry_audit.py"
cat > "${AUDIT_PY}" <<'PY'
import json
import pathlib
import sys
import tomllib

repo = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

verbs_doc = tomllib.loads((repo / "registries/verbs.toml").read_text(encoding="utf-8"))
refusals_doc = tomllib.loads((repo / "registries/refusals.toml").read_text(encoding="utf-8"))
alloc_doc = tomllib.loads((repo / "registries/refusal_allocations.toml").read_text(encoding="utf-8"))
rows = [v for v in verbs_doc.get("verb", []) if v.get("cluster") == "operator"]

if plant == "alias":
    rows.append(dict(rows[0], name="doc"))
elif plant == "missing-row":
    rows = rows[:-1]

names = sorted(r["name"] for r in rows)
expected = ["capabilities", "doctor", "robot-docs", "schema"]
expected_set = set(expected)
names_set = set(names)
other_errors = []
no_alias = len(names) == len(names_set) and names_set.issubset(expected_set)
no_missing_row = expected_set.issubset(names_set)
no_renamed_field = True

tools = [n.replace(".", "_").replace("-", "_") for n in names]
if len(set(tools)) != len(tools):
    other_errors.append(f"duplicate MCP tool names: {tools}")

for r in rows:
    if r.get("kind") != "read" or r.get("first_milestone") != "M0" or not r.get("public"):
        other_errors.append(f"{r['name']}: unexpected kind/milestone/public")
    if r.get("capabilities"):
        other_errors.append(f"{r['name']}: operator rows must have empty capabilities")
    out_id = r["output_schema"]
    fname = out_id.replace("/", ".") + ".json"
    schema_path = repo / "schemas/verbs" / fname
    if not schema_path.is_file():
        other_errors.append(f"missing output schema {schema_path}")
    else:
        sdoc = json.loads(schema_path.read_text(encoding="utf-8"))
        if plant == "renamed-field" and r["name"] == "doctor":
            sdoc["$id"] = "frob.doctor.out/1-renamed-breaking"
        if sdoc.get("$id") != out_id:
            no_renamed_field = False

unsettled = [q for q in alloc_doc.get("request", []) if q.get("status") in ("requested", "held")]
served_unsettled = unsettled[:-1] if (plant == "interim-dropped" and unsettled) else unsettled
no_interim_dropped = len(served_unsettled) == len(unsettled)

errors = list(other_errors)
if not no_alias:
    errors.append(f"alias violation: extra/duplicate operator rows in {names}")
if not no_missing_row:
    errors.append(f"missing-row violation: operator rows {names} missing {sorted(expected_set - names_set)}")
if not no_renamed_field:
    errors.append("renamed-field violation: breaking schema $id mismatch")
if not no_interim_dropped:
    errors.append(f"interim-dropped: served {len(served_unsettled)} != ledger {len(unsettled)}")

out = {
    "cluster": "operator",
    "registry_verbs": len(rows),
    "registry_refusals": len(refusals_doc["refusal"]),
    "unsettled_interims": len(served_unsettled),
    "no_alias": no_alias,
    "no_missing_row": no_missing_row,
    "no_renamed_field": no_renamed_field,
    "no_interim_dropped": no_interim_dropped,
    "other_errors": len(other_errors),
    "errors": errors,
}
print(json.dumps(out))
if errors:
    for e in errors:
        print(f"ERROR: {e}", file=sys.stderr)
    sys.exit(1)
PY
e2e_cmd --expect-exit 0,1 --name operator_registry_audit -- python3 "${AUDIT_PY}" "${E2E_REPO_ROOT}" "${PLANT_MODE}"
e2e_assert_json "operator_no_alias" "/no_alias" "true"
e2e_assert_json "operator_no_missing-row" "/no_missing_row" "true"
e2e_assert_json "operator_no_renamed-field" "/no_renamed_field" "true"
e2e_assert_json "operator_no_interim-dropped" "/no_interim_dropped" "true"
e2e_assert_json "operator_other_errors" "/other_errors" "0"
e2e_metric "registry_verbs" "4" "count"

if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi
EXPECTED_REFUSALS="$(e2e_get /registry_refusals)"
EXPECTED_INTERIMS="$(e2e_get /unsettled_interims)"

if [ "${FAST_OFFLINE}" = "1" ] || [ ! -x "${FROB_BIN:-}" ]; then
  if [ "${FAST_OFFLINE}" = "1" ]; then
    e2e_skip "fast-offline mode requested; live CLI/MCP surface stages skipped"
    exit 0
  fi
  e2e_skip "A built frob binary is required for live operator CLI/MCP conformance"
  exit 77
fi

for verb in capabilities doctor robot-docs schema; do
  e2e_step "op_${verb}" "Exercise ${verb} capabilities, help, example, and 802 refusal"
  e2e_cmd --name "${verb}_cap" -- "${FROB_BIN}" capabilities --verb "${verb}" --json
  e2e_assert_json "${verb}_cap_name" /result/capabilities/0/verb "${verb}"
  e2e_assert_json "${verb}_cap_kind" /result/capabilities/0/kind "read"
  e2e_assert_json "${verb}_cap_milestone" /result/capabilities/0/first_milestone "M0"
  e2e_cmd --name "${verb}_help" -- "${FROB_BIN}" "${verb}" --help --json
  e2e_assert_json "${verb}_help_entry" /result/entry/name "${verb}"
  e2e_cmd --name "${verb}_run" --expect-exit 0,2 -- "${FROB_BIN}" "${verb}" --json
  e2e_assert_json "${verb}_run_ok" /ok true
  e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" "${verb}" --misspelt-parameter --json
done

e2e_step task_guide "A task guide includes the focus tool and refuses an unknown task"
e2e_cmd --name author_example -- "${FROB_BIN}" robot-docs --cluster author --json
e2e_assert_eq author_base_once "$(jq -r '[.result.verbs[].entry.name | select(. == "session.focus")] | length' "${E2E_LAST_STDOUT}")" 1
e2e_cmd --name mission_guide -- "${FROB_BIN}" robot-docs --cluster mission --json
e2e_assert_eq guide_mission "$(jq -r '[.result.verbs[].entry.name] | index("mission.check") != null' "${E2E_LAST_STDOUT}")" true
e2e_assert_eq guide_base_once "$(jq -r '[.result.verbs[].entry.name | select(. == "session.focus")] | length' "${E2E_LAST_STDOUT}")" 1
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" robot-docs --cluster misssion --json
e2e_assert_json guide_bad_cluster /refusal/pointer /cluster

e2e_step operator_contract "Verify doctor unknown section and schema byte-identical forms"
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" doctor --section kernelz --json
# E2E_LAST_STDOUT is the path of the captured bytes for that invocation.
assert_matching_schema() {
  local observed="diff"
  if [ ! -s "$2" ] || [ ! -s "${E2E_LAST_STDOUT}" ]; then
    observed="missing or empty"
  elif cmp -s "$2" "${E2E_LAST_STDOUT}"; then
    observed="same"
  fi
  e2e_assert_eq "$1" "${observed}" "same"
}

e2e_cmd --name schema_pos -- "${FROB_BIN}" schema doctor --out --json
POS_OUT="${E2E_LAST_STDOUT}"
e2e_assert_json "doctor_schema_id" "/result/schema/\$id" "frob.doctor.out/1"
e2e_cmd --name schema_flag -- "${FROB_BIN}" schema --verb doctor --out --json
assert_matching_schema "schema_pos_eq_flag" "${POS_OUT}"

e2e_cmd --name schema_bare -- "${FROB_BIN}" --json schema
BARE_OUT="${E2E_LAST_STDOUT}"
e2e_cmd --name schema_refusals -- "${FROB_BIN}" schema --refusals --json
assert_matching_schema "schema_bare_eq_refusals" "${BARE_OUT}"
e2e_assert_eq "schema_refusal_count" "$(jq -er '.result.refusals | arrays | length' "${E2E_LAST_STDOUT}")" "${EXPECTED_REFUSALS}"
e2e_assert_eq "schema_interim_count" "$(jq -er '.result.interims | arrays | length' "${E2E_LAST_STDOUT}")" "${EXPECTED_INTERIMS}"
e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" schema --refusals --verbs --json

verbs_cluster_conformance "operator" "${FROB_MILESTONE:-M0}"
