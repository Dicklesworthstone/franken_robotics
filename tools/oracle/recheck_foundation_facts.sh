#!/usr/bin/env bash
# Thin wrapper for the N00-16 foundation fact sheet (§1.7, §0.1 rule 2, §0.6).
# Delegates all probing to N33a-09's `sibling_facts` example with `--sheet foundation`
# against `franken-stack.lock`, saves the canonical `frob.sibling-facts.report/1` JSON
# to `target/foundation_facts/<commit>.json` (or `--out <path>`), and prints a human
# table to stdout. Never modifies any sibling checkout; never deletes files or directories.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

LOCK_PATH="${REPO_ROOT}/franken-stack.lock"
REGISTRY_PATH=""
RECEIPT_PATH=""
ADMISSIONS_DIR=""
OUT_PATH=""
SHEET="foundation"
JSON_ONLY=0

usage() {
  cat >&2 <<'EOF'
Usage: recheck_foundation_facts.sh [--lock <path>] [--registry <path>] [--receipt <path>]
                                   [--admissions-dir <path>] [--sheet <name>]
                                   [--out <path>] [--json-only]
EOF
}

while [ "$#" -gt 0 ]; do
  case "$1" in
    --lock)
      LOCK_PATH="${2:?--lock requires a path}"
      shift 2
      ;;
    --registry)
      REGISTRY_PATH="${2:?--registry requires a path}"
      shift 2
      ;;
    --receipt)
      RECEIPT_PATH="${2:?--receipt requires a path}"
      shift 2
      ;;
    --admissions-dir)
      ADMISSIONS_DIR="${2:?--admissions-dir requires a path}"
      shift 2
      ;;
    --sheet)
      SHEET="${2:?--sheet requires a name}"
      shift 2
      ;;
    --out)
      OUT_PATH="${2:?--out requires a path}"
      shift 2
      ;;
    --json-only)
      JSON_ONLY=1
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'recheck_foundation_facts.sh: unknown argument: %s\n' "$1" >&2
      usage
      exit 2
      ;;
  esac
done

COMMIT_TAG="$(git --no-optional-locks -C "${REPO_ROOT}" rev-parse --short=12 HEAD 2>/dev/null || printf 'unknown')"
if [ -z "${OUT_PATH}" ]; then
  OUT_PATH="${REPO_ROOT}/target/foundation_facts/${COMMIT_TAG}.json"
fi
mkdir -p "$(dirname "${OUT_PATH}")"

PROBE_ARGS=(report --sheet "${SHEET}" --lock "${LOCK_PATH}")
if [ -n "${REGISTRY_PATH}" ]; then
  PROBE_ARGS=("${PROBE_ARGS[@]}" --registry "${REGISTRY_PATH}")
fi
if [ -n "${RECEIPT_PATH}" ]; then
  PROBE_ARGS=("${PROBE_ARGS[@]}" --receipt "${RECEIPT_PATH}")
fi
if [ -n "${ADMISSIONS_DIR}" ]; then
  PROBE_ARGS=("${PROBE_ARGS[@]}" --admissions-dir "${ADMISSIONS_DIR}")
fi

if [ -n "${FROB_SIBLING_FACTS_BIN:-}" ]; then
  "${FROB_SIBLING_FACTS_BIN}" "${PROBE_ARGS[@]}" > "${OUT_PATH}"
else
  (cd "${REPO_ROOT}" && cargo run -q -p frob-conformance --example sibling_facts -- "${PROBE_ARGS[@]}") > "${OUT_PATH}"
fi

if [ "${JSON_ONLY}" = "1" ]; then
  cat "${OUT_PATH}"
  exit 0
fi

python3 -B - "${OUT_PATH}" <<'PY'
import json, sys

report_path = sys.argv[1]
with open(report_path, "r", encoding="utf-8") as fh:
    doc = json.load(fh)

schema = doc.get("schema", "")
sheet = doc.get("sheet_filter") or "all"
summary = doc.get("summary", {})
facts = doc.get("facts", [])

print(f"Foundation Fact Sheet Report ({schema}, sheet={sheet})")
print(f"Report written: {report_path}")
print(
    f"Summary: total={summary.get('total', 0)} unchanged={summary.get('unchanged', 0)} "
    f"changed={summary.get('changed', 0)} moved={summary.get('moved', 0)} "
    f"unreadable={summary.get('unreadable', 0)} "
    f"behaviour(not-run={summary.get('behaviour_not_run', 0)}, "
    f"defect-present={summary.get('behaviour_defect_present', 0)}, "
    f"defect-fixed={summary.get('behaviour_defect_fixed', 0)})"
)
print()
print(f"{'ID':<13} {'REPO':<15} {'PIN':<12} {'KIND':<14} {'STATUS':<15} {'OBSERVED'}")
print("-" * 100)
for f in facts:
    fid = f.get("id", "")
    repo = f.get("repo", "")
    pin = (f.get("pin") or "")[:12]
    kind = f.get("kind", "")
    status = f.get("status", "")
    obs = f.get("observed", "")
    if kind == "behaviour" and f.get("admission"):
        obs = f"{obs} ({f['admission']})"
    print(f"{fid:<13} {repo:<15} {pin:<12} {kind:<14} {status:<15} {obs}")
PY
