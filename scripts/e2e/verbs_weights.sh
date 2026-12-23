#!/usr/bin/env bash
# e2e: bead=VERBS-weights milestone=M0 labels=tether,verbs,wsp gates=GATE-TETHER-02,GATE-WSP-01 seed=1 timeout_s=120 needs=cpu plants=alias,missing-row,renamed-field
# Cluster `weights` (9 WSP verbs) conformance, FROB-REF-832 audit, and live CLI/MCP parity.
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
  e2e_init verbs_weights VERBS-weights "${FILTERED_ARGS[@]}"
else
  e2e_init verbs_weights VERBS-weights
fi

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "dry-run requested"
  exit 77
fi

e2e_step weights_registry "Check all 9 weights.* rows, NWSP-REF + FROB-REF-816/832 refusals, and plants"
PLANT_MODE="none"
if e2e_plant alias; then PLANT_MODE="alias"; fi
if e2e_plant missing-row; then PLANT_MODE="missing-row"; fi
if e2e_plant renamed-field; then PLANT_MODE="renamed-field"; fi

AUDIT_PY="${E2E_WORK_DIR}/weights_registry_audit.py"
cat > "${AUDIT_PY}" <<'PY'
import json
import pathlib
import sys
import tomllib

repo = pathlib.Path(sys.argv[1])
plant = sys.argv[2]

verbs_doc = tomllib.loads((repo / "registries/verbs.toml").read_text(encoding="utf-8"))
ref_doc = tomllib.loads((repo / "registries/refusals.toml").read_text(encoding="utf-8"))
known_codes = {r["code"] for r in ref_doc.get("refusal", [])}
rows = [v for v in verbs_doc.get("verb", []) if v.get("cluster") == "weights"]

if plant == "alias":
    rows.append(dict(rows[0], name="weights.show"))
elif plant == "missing-row":
    rows = rows[:-1]

expected_chapter = {
    "weights.inspect": {"FROB-REF-503", "FROB-REF-816", "FROB-REF-832"},
    "weights.diff": {"FROB-REF-503", "FROB-REF-816", "FROB-REF-832"},
    "weights.xray": {"FROB-REF-503", "FROB-REF-816", "FROB-REF-832"},
    "weights.dormant": {"FROB-REF-503", "FROB-REF-507", "FROB-REF-816", "FROB-REF-832"},
    "weights.patch": {
        "FROB-REF-503", "FROB-REF-504", "FROB-REF-505", "FROB-REF-507",
        "FROB-REF-508", "FROB-REF-509", "FROB-REF-510", "FROB-REF-816", "FROB-REF-832",
    },
    "weights.compose": {"FROB-REF-503", "FROB-REF-504", "FROB-REF-505", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"},
    "weights.bisect": {"FROB-REF-503", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"},
    "weights.eval": {"FROB-REF-503", "FROB-REF-505", "FROB-REF-816", "FROB-REF-832"},
    "weights.promote": {"FROB-REF-503", "FROB-REF-505", "FROB-REF-506", "FROB-REF-816", "FROB-REF-832"},
}

names = sorted(r["name"] for r in rows)
expected_set = set(expected_chapter.keys())
names_set = set(names)
other_errors = []
no_alias = len(names) == len(names_set) and names_set.issubset(expected_set)
no_missing_row = expected_set.issubset(names_set)
no_renamed_field = True

for r in rows:
    name = r["name"]
    refs = set(r.get("refusals", []))
    if name in expected_chapter and refs != expected_chapter[name]:
        other_errors.append(f"{name}: refusals {sorted(refs)} != {sorted(expected_chapter[name])}")
    for code in refs:
        if code not in known_codes:
            other_errors.append(f"{name}: unknown refusal {code}")
    out_id = r["output_schema"]
    fname = out_id.replace("/", ".") + ".json"
    schema_path = repo / "schemas/verbs" / fname
    if not schema_path.is_file():
        other_errors.append(f"missing output schema {schema_path}")
    else:
        sdoc = json.loads(schema_path.read_text(encoding="utf-8"))
        if plant == "renamed-field" and name == "weights.inspect":
            sdoc["$id"] = "frob.weights.inspect.out/1-renamed-breaking"
        if sdoc.get("$id") != out_id:
            no_renamed_field = False

errors = list(other_errors)
if not no_alias:
    errors.append(f"alias violation: extra/duplicate weights rows in {names}")
if not no_missing_row:
    errors.append(f"missing-row violation: weights rows {names} missing {sorted(expected_set - names_set)}")
if not no_renamed_field:
    errors.append("renamed-field violation: breaking schema $id mismatch")

out = {
    "cluster": "weights",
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
e2e_cmd --expect-exit 0,1 --name weights_registry_audit -- python3 "${AUDIT_PY}" "${E2E_REPO_ROOT}" "${PLANT_MODE}"
e2e_assert_json "weights_no_alias" "/no_alias" "true"
e2e_assert_json "weights_no_missing-row" "/no_missing_row" "true"
e2e_assert_json "weights_no_renamed-field" "/no_renamed_field" "true"
e2e_assert_json "weights_other_errors" "/other_errors" "0"
e2e_metric "registry_verbs" "9" "count"

if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

if [ "${FAST_OFFLINE}" = "1" ] || [ ! -x "${FROB_BIN:-}" ]; then
  if [ "${FAST_OFFLINE}" = "1" ]; then
    e2e_skip "fast-offline mode requested; live CLI/MCP surface stages skipped"
    exit 0
  fi
  e2e_skip "A built frob binary is required for live weights CLI/MCP conformance"
  exit 77
fi

for verb in inspect diff xray dormant patch compose bisect eval promote; do
  name="weights.${verb}"
  case "${verb}" in
    inspect|diff) kind="read"; milestone="M0" ;;
    xray|dormant|bisect) kind="run"; milestone="M0" ;;
    patch|compose) kind="mutate"; milestone="M0" ;;
    eval) kind="run"; milestone="M1" ;;
    promote) kind="mutate"; milestone="M1" ;;
  esac
  e2e_step "w_${verb}" "Check ${name} capabilities, help, and 802 refusal"
  e2e_cmd --name "${verb}_cap" -- "${FROB_BIN}" capabilities --verb "${name}" --json
  e2e_assert_json "${verb}_cap_name" /result/capabilities/0/verb "${name}"
  e2e_assert_json "${verb}_cap_kind" /result/capabilities/0/kind "${kind}"
  e2e_assert_json "${verb}_cap_milestone" /result/capabilities/0/first_milestone "${milestone}"
  if [ "${verb}" = xray ]; then xray_linked="$(e2e_get /result/capabilities/0/linked)"; fi
  e2e_cmd --name "${verb}_help" -- "${FROB_BIN}" weights "${verb}" --help --json
  e2e_assert_json "${verb}_help_entry" /result/entry/name "${name}"
  e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" weights "${verb}" --misspelt-parameter --json
done

if [ "${xray_linked}" = true ]; then
  e2e_step cosmetic_twins "Average four appearance variants of one failure before computing its spectrum"
  fixture="${E2E_REPO_ROOT}/crates/frob-verbs/tests/fixtures"
  cache="${E2E_WORK_DIR}/variants.safetensors"
  xray=(env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/xr.db" "${FROB_BIN}" --no-daemon --json
    weights xray "${fixture}/tug-100011-tied-8.safetensors" --spec "${fixture}/tug-xray.json")
  e2e_expect_refusal FROB-REF-802 3 -- "${xray[@]}" --key repaired --cosmetic-twins "${cache}"
  e2e_assert_json missing_twin_path /refusal/pointer /cosmetic_twins
  e2e_cmd --name twin_activations -- python3 -c '
import json, struct, sys
data = [1., 0.2, 0., 0.4] * 4
data[-1] += 1.
header = json.dumps({"activations":{"dtype":"F64","shape":[4,2,2],"data_offsets":[0,128]}}).encode()
header += b" " * (-len(header) % 8)
with open(sys.argv[1], "xb") as cache:
    cache.write(struct.pack("<Q", len(header)) + header + struct.pack("<16d", *data))
' "${cache}"
  e2e_cmd --name repaired_twin_run -- "${xray[@]}" --key repaired --cosmetic-twins "${cache}"
  e2e_assert_json twins_completed /ok true
  e2e_assert_json twins_offline /result/execution_authorized false
  e2e_assert_eq twin_spectrum "$(jq -r '
    def close($target): (. - $target) | (if . < 0 then -. else . end) < 1e-12;
    .result.top_singular_values | length == 2 and (.[0] | close(1)) and (.[1] | close(0.25))
  ' "${E2E_LAST_STDOUT}")" true
  e2e_assert_eq twin_brief "$(jq -r '
    .result as $r | ($r.agent_brief_json | fromjson) as $b |
    ($r.agent_brief_bytes <= 4096) and ($r.agent_brief_bytes == ($r.agent_brief_json | utf8bytelength))
    and ($b.cosmetic_twin_count == 4) and ($b.cosmetic_twins_returned == 4)
    and ($b.cosmetic_twin_spread[0] == 0) and ($b.cosmetic_twin_spread[1] > 0.43)
    and ($b.cosmetic_twin_spread[1] < 0.44)
  ' "${E2E_LAST_STDOUT}")" true
fi

verbs_cluster_conformance "weights" "${FROB_MILESTONE:-M0}"
