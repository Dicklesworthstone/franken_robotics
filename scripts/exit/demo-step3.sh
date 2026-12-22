#!/usr/bin/env bash
# Attached exit-review check `demo-step3` (`N40-05` §3 step 3 / AC3).
# Verifies every recorded milestone demonstration passed CLI and, whenever
# `registries/verbs.toml` exposes the invoked verb to agents on MCP, is also
# reachable through `frob-mcp`. Exits non-zero (3) when the demonstration run
# record is absent or unreadable so the exit runner records `not-run`, never a pass.
# Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

if [ $# -lt 1 ]; then
  printf 'usage: scripts/exit/demo-step3.sh <M0..M8> [--root <dir>] [--runs <path>] [--json]\n' >&2
  exit 2
fi

if [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  exec "${FROB_EXIT_REVIEW_BIN}" check-demo-step3 "$@"
fi

if [ "${FROB_DEMO_STEP3_FAST_CHECK:-0}" = "1" ]; then
  exec python3 -B - "$@" <<'PY'
import json
import os
import sys
import tomllib
from pathlib import Path

args = sys.argv[1:]
if not args:
    sys.stderr.write("demo-step3: missing milestone\n")
    sys.exit(2)
milestone = args[0]
root = Path(".")
runs_path = None
i = 1
while i < len(args):
    tok = args[i]
    if tok == "--root" and i + 1 < len(args):
        root = Path(args[i + 1])
        i += 2
    elif tok == "--runs" and i + 1 < len(args):
        runs_path = Path(args[i + 1])
        i += 2
    elif tok == "--json":
        i += 1
    else:
        sys.stderr.write(f"demo-step3: unknown argument {tok}\n")
        sys.exit(2)

if runs_path is None:
    env_runs = os.environ.get("FROB_DEMO_STEP3_RUNS", "").strip()
    runs_path = Path(env_runs) if env_runs else root / "target/exit" / milestone / "demo_runs.json"

if not runs_path.is_file():
    sys.stderr.write(f"check-demo-step3: missing demonstration run record `{runs_path}`; reporting not-run\n")
    sys.exit(3)

try:
    raw_runs = json.loads(runs_path.read_text(encoding="utf-8"))
except Exception as exc:
    sys.stderr.write(f"check-demo-step3: invalid JSON in `{runs_path}`: {exc}\n")
    sys.exit(3)

items = raw_runs if isinstance(raw_runs, list) else raw_runs.get("runs") if isinstance(raw_runs, dict) else None
if not isinstance(items, list) or not items:
    sys.stderr.write("check-demo-step3: demonstration run record must list at least one command\n")
    sys.exit(3)

verbs_path = root / "registries/verbs.toml"
if not verbs_path.is_file():
    sys.stderr.write(f"check-demo-step3: missing `{verbs_path}`\n")
    sys.exit(3)

verbs_doc = tomllib.loads(verbs_path.read_text(encoding="utf-8"))
verbs = {v["name"] for v in verbs_doc.get("verb", []) if isinstance(v, dict) and "name" in v}

def extract_verb(command: str):
    toks = command.split()
    if not toks or not (toks[0] == "frob" or toks[0].endswith("/frob")):
        return None
    pos = []
    for t in toks[1:]:
        if t.startswith("-"):
            break
        pos.append(t)
        if len(pos) == 3:
            break
    for n in range(len(pos), 0, -1):
        cand = ".".join(pos[:n])
        if cand in verbs:
            return cand
    return None

blocks = []
lines = [f"Step-3 demonstrations at {milestone}: {len(items)} command(s) checked."]
for idx, item in enumerate(items):
    if not isinstance(item, dict):
        sys.stderr.write(f"check-demo-step3: runs[{idx}] must be an object\n")
        sys.exit(3)
    demo_id = str(item.get("demo_id", "")).strip()
    command = str(item.get("command", "")).strip()
    cli_passed = item.get("cli_passed")
    mcp_reachable = item.get("mcp_reachable")
    if not demo_id or not command or not isinstance(cli_passed, bool) or not isinstance(mcp_reachable, bool):
        sys.stderr.write(f"check-demo-step3: runs[{idx}] missing required fields\n")
        sys.exit(3)
    verb = extract_verb(command)
    mcp_tool = verb.replace(".", "_").replace("-", "_") if verb else ""
    if not cli_passed:
        reason = f"demo-cli-failed: demonstration `{demo_id}` command `{command}` failed on CLI"
        item_id = f"{demo_id}:{verb}" if verb else demo_id
        blocks.append({"id": item_id, "reason": reason})
        lines.append(f"- BLOCK `{item_id}`: {reason}")
    elif verb and not mcp_reachable:
        err_txt = str(item.get("mcp_error") or "").strip()
        suffix = f" ({err_txt})" if err_txt else ""
        reason = (
            f"demo-mcp-unreachable: demonstration `{demo_id}` command `{command}` passed CLI "
            f"but MCP tool `{mcp_tool}` for registry-exposed verb `{verb}` is unreachable{suffix}"
        )
        item_id = f"{demo_id}:{verb}"
        blocks.append({"id": item_id, "reason": reason})
        lines.append(f"- BLOCK `{item_id}`: {reason}")

payload = {
    "blocks": blocks,
    "check": "demo-step3",
    "milestone": milestone,
    "section": "\n".join(lines),
    "warnings": [],
}
print(json.dumps(payload, separators=(",", ":"), sort_keys=True))
PY
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"
exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example exit_review -- check-demo-step3 "$@"
