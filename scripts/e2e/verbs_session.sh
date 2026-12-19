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
    e2e_expect_refusal FROB-REF-724 5 -- "${FROB_BIN}" "${argv[@]:1}"
  fi
  e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" "${argv[@]:1}" --misspelt-parameter
done

verbs_cluster_conformance "session" "${FROB_MILESTONE:-M0}"
