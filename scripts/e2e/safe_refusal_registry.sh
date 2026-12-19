#!/usr/bin/env bash
# e2e: bead=N37-REF milestone=M0 labels=safety,registry,tether,refusals gates=GATE-SAFE-01 seed=0 timeout_s=120 needs=cpu plants=wrong-exit-734,reintroduce-730
# Safety chapter refusal registry E2E check (N37-REF, §37.12).
# Compatible with bash 3.2 (macOS) and Linux. Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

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
  e2e_init safe_refusal_registry N37-REF "${FILTERED_ARGS[@]}"
else
  e2e_init safe_refusal_registry N37-REF
fi

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  e2e_skip "dry-run requested"
  exit 77
fi

REFUSALS_FILE="${E2E_REPO_ROOT}/registries/refusals.toml"
ALLOC_FILE="${E2E_REPO_ROOT}/registries/refusal_allocations.toml"
VERBS_FILE="${E2E_REPO_ROOT}/registries/verbs.toml"

if e2e_plant wrong-exit-734; then
  REFUSALS_FILE="${E2E_WORK_DIR}/planted_wrong_exit_734.toml"
  python3 - "${E2E_REPO_ROOT}/registries/refusals.toml" "${REFUSALS_FILE}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
idx = src.find('code = "FROB-REF-734"')
assert idx != -1, "FROB-REF-734 missing"
mut = src[:idx] + src[idx:].replace("exit = 5", "exit = 3", 1)
pathlib.Path(sys.argv[2]).write_text(mut, encoding="utf-8")
PY
fi

if e2e_plant reintroduce-730; then
  REFUSALS_FILE="${E2E_WORK_DIR}/planted_reintroduce_730.toml"
  python3 - "${E2E_REPO_ROOT}/registries/refusals.toml" "${REFUSALS_FILE}" <<'PY'
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
mut = src + '\n[[refusal]]\ncode = "FROB-REF-730"\nmeaning = "planted retired"\ndefined_in = "§37.12"\nexit = 5\nretry = "after-change"\nrepairs = ["none"]\nraised_by = ["N37-REF"]\n'
pathlib.Path(sys.argv[2]).write_text(mut, encoding="utf-8")
PY
fi

e2e_step safe_rows "Verify all 8 N37-REF rows, exit codes, retired 730, and clean templates"
AUDIT_JSON="${E2E_WORK_DIR}/n37_ref_audit.json"
AUDIT_PY="${E2E_WORK_DIR}/n37_ref_audit.py"
cat > "${AUDIT_PY}" <<'PY'
import json
import pathlib
import sys
import tomllib

ref_path, alloc_path, verbs_path, out_path = [pathlib.Path(p) for p in sys.argv[1:5]]
reg = tomllib.loads(ref_path.read_text(encoding="utf-8"))
alloc = tomllib.loads(alloc_path.read_text(encoding="utf-8"))
verbs = tomllib.loads(verbs_path.read_text(encoding="utf-8"))

expected_safe = {
    "FROB-REF-731": (5, "after-change", "M3", "BD-305"),
    "FROB-REF-733": (5, "after-change", "M3", "N37-18"),
    "FROB-REF-734": (5, "never", "M1", "N37-11"),
    "FROB-REF-816": (3, "never", "M0", "BD-005"),
    "FROB-REF-819": (3, "after-change", "M0", "N00-25"),
    "FROB-REF-825": (3, "after-change", "M3", "N37-28"),
    "FROB-REF-828": (3, "never", "M1", "N37-03"),
    "FROB-REF-832": (3, "after-change", "M1", "N37-05"),
}

rows_by_code = {}
other_errors = []
wrong_exit_734_clean = True
reintroduce_730_clean = True
for row in reg.get("refusal", []):
    code = row["code"]
    if code in rows_by_code:
        other_errors.append(f"duplicate code {code}")
    rows_by_code[code] = row

if "FROB-REF-730" in rows_by_code:
    reintroduce_730_clean = False

retired_730 = any(
    r.get("code") == "FROB-REF-730" and r.get("replaced_by") == "FROB-REF-840"
    for r in alloc.get("retired", [])
)
if not retired_730:
    other_errors.append("FROB-REF-730 missing from retired table pointing to FROB-REF-840")

rows_present = 0
forbidden = ["/Users/", "/home/", "/tmp/", "C:\\", "file://", "%s"]
for code, (want_exit, want_retry, due_m, owner_bead) in expected_safe.items():
    row = rows_by_code.get(code)
    if row is None:
        other_errors.append(f"missing safety refusal row {code}")
        continue
    rows_present += 1
    if row.get("exit") != want_exit:
        if code == "FROB-REF-734":
            wrong_exit_734_clean = False
        else:
            other_errors.append(f"{code}: exit={row.get('exit')} expected {want_exit}")
    if row.get("retry") != want_retry:
        other_errors.append(f"{code}: retry={row.get('retry')} expected {want_retry}")
    if row.get("defined_in") != "§37.12":
        other_errors.append(f"{code}: defined_in={row.get('defined_in')} expected §37.12")
    if not row.get("repairs") or not row.get("raised_by"):
        other_errors.append(f"{code}: repairs and raised_by must be non-empty")
    for text in [row.get("meaning", ""), *row.get("repairs", [])]:
        for bad in forbidden:
            if bad in text:
                other_errors.append(f"{code}: forbidden host/template fragment {bad!r}")

list_violations = []
for v in verbs.get("verb", []):
    name = v["name"]
    refs = set(v.get("refusals", []))
    if "FROB-REF-832" in refs and not name.startswith("weights."):
        list_violations.append(f"non-importer {name} lists FROB-REF-832")
    if v.get("exports", False):
        for req in ("FROB-REF-731", "FROB-REF-733", "FROB-REF-816"):
            if req not in refs:
                list_violations.append(f"exporter {name} missing {req}")

reach = []
for code, (_, _, due_m, owner_bead) in expected_safe.items():
    status = "checked (M0)" if due_m == "M0" else f"pending: {owner_bead} ({due_m})"
    reach.append({"code": code, "status": status})

errors = list(other_errors) + list(list_violations)
if not wrong_exit_734_clean:
    errors.append("FROB-REF-734 exit code mismatch (wrong-exit-734)")
if not reintroduce_730_clean:
    errors.append("retired code FROB-REF-730 must not appear in registries/refusals.toml (reintroduce-730)")

payload = {
    "rows_present": rows_present,
    "wrong_exit_734_clean": wrong_exit_734_clean,
    "reintroduce_730_clean": reintroduce_730_clean and retired_730,
    "retired_730_reserved": retired_730 and reintroduce_730_clean,
    "list_violations": len(list_violations),
    "other_errors": len(other_errors),
    "errors": errors,
    "reach": reach,
}
out_path.write_text(json.dumps(payload, indent=2) + "\n", encoding="utf-8")
print(json.dumps(payload))
if payload["errors"]:
    for err in payload["errors"]:
        print(f"ERROR: {err}", file=sys.stderr)
    sys.exit(1)
PY
e2e_cmd --expect-exit 0,1 --name n37_ref_registry_audit -- python3 "${AUDIT_PY}" "${REFUSALS_FILE}" "${ALLOC_FILE}" "${VERBS_FILE}" "${AUDIT_JSON}"

e2e_assert_json "n37_ref_rows_present" "/rows_present" "8"
e2e_assert_json "n37_ref_wrong-exit-734" "/wrong_exit_734_clean" "true"
e2e_assert_json "n37_ref_reintroduce-730" "/reintroduce_730_clean" "true"
e2e_assert_json "n37_ref_list_violations" "/list_violations" "0"
e2e_assert_json "n37_ref_other_errors" "/other_errors" "0"
e2e_metric "rows_present" "8" "count"
e2e_metric "list_violations" "0" "count"

if [ "${E2E_LAST_EXIT}" != "0" ]; then
  exit 1
fi

e2e_step live_surface "Verify served refusal and verb lists through frob binary when built"
if [ "${FAST_OFFLINE}" = "0" ] && [ -x "${FROB_BIN:-}" ]; then
  e2e_cmd --name frob_schema_refusals -- "${FROB_BIN}" schema --refusals --json
  e2e_assert_eq "schema_refusals_exit" "${E2E_LAST_EXIT}" "0"
  e2e_cmd --name frob_schema_verbs -- "${FROB_BIN}" schema --verbs --json
  e2e_assert_eq "schema_verbs_exit" "${E2E_LAST_EXIT}" "0"
  e2e_cmd --name frob_schema_path_args -- "${FROB_BIN}" schema --path-args --json
  e2e_assert_eq "schema_path_args_exit" "${E2E_LAST_EXIT}" "0"
else
  e2e_skip "frob binary absent or --fast-offline set; live schema surface comparison skipped"
fi
