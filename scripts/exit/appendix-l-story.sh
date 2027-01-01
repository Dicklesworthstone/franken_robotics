#!/usr/bin/env bash
# Attached exit-review check `appendix-l-story` (`NJL-07`, step 4, since M1).
#
# Contract: scripts/exit/appendix-l-story.sh <Mn> [--root <dir>] [--json]
#
# Runs scripts/e2e/appendix_l_story.sh for the exit of <Mn> and reads its log. Prints one JSON object
# when given `--json`: the table of artifact scripts and facts, and one block for each that failed.
# Exits 0 whenever the story ran, whatever it found, and 3 when it left no complete log, so that the
# exit runner records `not-run` and never a pass.
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

usage() {
  printf 'usage: scripts/exit/appendix-l-story.sh <M0..M8> [--root <dir>] [--json]\n' >&2
  exit 2
}

case "${1:-}" in
  M[0-8]) MILESTONE="$1" ;;
  *) usage ;;
esac
shift
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
JSON=0
while [ $# -gt 0 ]; do
  case "$1" in
    --root)
      [ $# -ge 2 ] || usage
      ROOT="$(cd "$2" && pwd -P)"
      shift 2
      ;;
    --json)
      JSON=1
      shift
      ;;
    *) usage ;;
  esac
done

LOGS="${ROOT}/target/e2e-logs/appendix_l_story"
BEFORE="$(cat "${LOGS}/LATEST" 2>/dev/null || true)"
RC=0
E2E_LOGS_ROOT="${ROOT}/target/e2e-logs" E2E_SCRATCH_ROOT="${ROOT}/target/e2e-scratch" \
  FROB_STORY_EXIT="${MILESTONE}" bash "${ROOT}/scripts/e2e/appendix_l_story.sh" >&2 || RC=$?
LATEST="$(cat "${LOGS}/LATEST" 2>/dev/null || true)"
if [ -z "${LATEST}" ] || [ "${LATEST}" = "${BEFORE}" ] || { [ "${RC}" -ne 0 ] && [ "${RC}" -ne 1 ]; }; then
  printf 'appendix-l-story: the story did not run to its end (exit %s); reporting not-run\n' "${RC}" >&2
  exit 3
fi

exec python3 -B - "${LOGS}/${LATEST}.ndjson" "${MILESTONE}" "${JSON}" <<'PY'
import json
import sys

path, milestone, as_json = sys.argv[1], sys.argv[2], sys.argv[3] == "1"
events = [json.loads(line) for line in open(path, encoding="utf-8") if line.strip()]
if not events or events[-1].get("event") != "summary":
    sys.stderr.write("appendix-l-story: %s has no summary; reporting not-run\n" % path)
    sys.exit(3)

rows, blocks = [], []
for start in (e for e in events[1:] if e["event"] == "start"):
    step = start["step"]
    asserts = [e for e in events if e["event"] == "assert" and e["step"] == step]
    failed = ["%s: %s, expected %s" % (e["name"], e["observed"], e["expected"]) for e in asserts if e["status"] == "fail"]
    skipped = [e["reason"] for e in asserts if e["status"] == "skip"]
    passed = sum(e["status"] == "pass" for e in asserts)
    name = step.replace("_", "-")
    if failed:
        rows.append((name, start["title"], "failed", "; ".join(failed)))
        blocks.append({"id": name, "reason": "; ".join(failed)})
    elif passed:
        rows.append((name, start["title"], "passed", "; ".join(["%d comparisons" % passed, *skipped])))
    else:
        rows.append((name, start["title"], "skipped", "; ".join(skipped) or "nothing was compared"))
# A run that failed outside every comparison must not look clean.
if events[-1]["exit"] != 0 and not blocks:
    blocks.append({"id": "story", "reason": "the story ended with exit %s" % events[-1]["exit"]})

cell = lambda text: text.replace("|", "\\|")
section = "| Step | What | Outcome | Detail |\n|---|---|---|---|\n"
section += "".join("| %s |\n" % " | ".join(map(cell, row)) for row in rows)
answer = {"blocks": blocks, "check": "appendix-l-story", "milestone": milestone, "section": section, "warnings": []}
if as_json:
    print(json.dumps(answer, sort_keys=True, separators=(",", ":"), ensure_ascii=False))
else:
    print(section + "".join("blocked by %(id)s: %(reason)s\n" % b for b in blocks), end="")
PY
