#!/usr/bin/env bash
# Shared fresh-context milestone exit review runner (`N40-05`, §43.2).
#
# Usage:
#   scripts/exit/review.sh <M0..M8> [--root <dir>] [--reviewer <session>] \
#     [--implementers <csv>] [--checks <path>] [--out-dir <dir>] [--json] [--fast-check]
#
# Performs identity refusal (step 1), executes all attached checks due at `<Mn>` from
# `scripts/exit/checks.toml` (`frob.exitchecks/1`) in `(step, after, id)` order, writes
# transcripts and exit skeleton under `target/exit/<Mn>/<utc>/` (or `--out-dir`), and prints
# the exit record (`EXIT.md` or canonical `frob.exitrecord/1` with `--json`).
# Exits 0 iff verdict is `exited`; exits 3 while any check or requirement blocks (`not exited`).
# Never writes `registries/gates.toml`; never deletes files or directories (AGENTS.md Rule 6).
# Compatible with bash 3.2 (macOS) and Linux.

set -euo pipefail

if [ $# -lt 1 ]; then
  printf 'usage: scripts/exit/review.sh <M0..M8> [--root <dir>] [--reviewer <session>] [--implementers <csv>] [--checks <path>] [--out-dir <dir>] [--json] [--fast-check]\n' >&2
  exit 2
fi

MILESTONE="$1"
shift

case "${MILESTONE}" in
  M0|M1|M2|M3|M4|M5|M6|M7|M8) ;;
  *)
    printf 'review.sh: invalid milestone %s (expected M0..M8)\n' "${MILESTONE}" >&2
    exit 2
    ;;
esac

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../.." && pwd -P)"

ROOT="${REPO_ROOT}"
REVIEWER="${FROB_SESSION:-fresh-reviewer}"
IMPLEMENTERS=""
CHECKS_PATH=""
OUT_DIR=""
REALITY="reality: no-claim"
JSON_MODE=0
FAST_CHECK=0

while [ $# -gt 0 ]; do
  case "$1" in
    --root)
      [ $# -ge 2 ] || { printf 'review.sh: --root requires a path\n' >&2; exit 2; }
      ROOT="$2"
      shift 2
      ;;
    --reviewer)
      [ $# -ge 2 ] || { printf 'review.sh: --reviewer requires a session id\n' >&2; exit 2; }
      REVIEWER="$2"
      shift 2
      ;;
    --implementers)
      [ $# -ge 2 ] || { printf 'review.sh: --implementers requires a comma-separated list\n' >&2; exit 2; }
      IMPLEMENTERS="$2"
      shift 2
      ;;
    --checks)
      [ $# -ge 2 ] || { printf 'review.sh: --checks requires a path\n' >&2; exit 2; }
      CHECKS_PATH="$2"
      shift 2
      ;;
    --out-dir)
      [ $# -ge 2 ] || { printf 'review.sh: --out-dir requires a directory\n' >&2; exit 2; }
      OUT_DIR="$2"
      shift 2
      ;;
    --reality)
      [ $# -ge 2 ] || { printf 'review.sh: --reality requires a value\n' >&2; exit 2; }
      REALITY="$2"
      shift 2
      ;;
    --json)
      JSON_MODE=1
      shift
      ;;
    --fast-check)
      FAST_CHECK=1
      shift
      ;;
    -h|--help)
      printf 'usage: scripts/exit/review.sh <M0..M8> [--root <dir>] [--reviewer <session>] [--implementers <csv>] [--checks <path>] [--out-dir <dir>] [--json] [--fast-check]\n'
      exit 0
      ;;
    *)
      printf 'review.sh: unknown option %s\n' "$1" >&2
      exit 2
      ;;
  esac
done

if [ -z "${CHECKS_PATH}" ]; then
  CHECKS_PATH="${ROOT}/scripts/exit/checks.toml"
fi

if [ -z "${OUT_DIR}" ]; then
  UTC_STAMP="$(date -u +%Y%m%dT%H%M%SZ)"
  OUT_DIR="${ROOT}/target/exit/${MILESTONE}/${UTC_STAMP}"
fi
mkdir -p "${OUT_DIR}"

# Step 1: Fresh-context reviewer refusal (RC-03, INV-GAUNT-05).
if [ -n "${IMPLEMENTERS}" ]; then
  OLD_IFS="${IFS}"
  IFS=','
  for imp in ${IMPLEMENTERS}; do
    trimmed="$(printf '%s' "${imp}" | sed 's/^[[:space:]]*//;s/[[:space:]]*$//')"
    if [ -n "${trimmed}" ] && [ "${trimmed}" = "${REVIEWER}" ]; then
      IFS="${OLD_IFS}"
      printf 'review.sh: self-certified: reviewer session %s appears in implementers (RC-03)\n' "${REVIEWER}" >&2
      exit 3
    fi
  done
  IFS="${OLD_IFS}"
fi

# Direct Python evaluator for `--fast-check` (build-free execution of attached check table).
if [ "${FAST_CHECK}" = "1" ]; then
  python3 - "${MILESTONE}" "${ROOT}" "${REVIEWER}" "${CHECKS_PATH}" "${OUT_DIR}" "${JSON_MODE}" "${REALITY}" <<'PY'
import json
import shlex
import subprocess
import sys
import tomllib
from pathlib import Path

milestone, root_s, reviewer, checks_s, out_s, json_mode_s, reality_line = sys.argv[1:8]
root = Path(root_s)
checks_path = Path(checks_s)
out_dir = Path(out_s)
json_mode = json_mode_s == "1"

def ms_num(m: str) -> int:
    if not m.startswith("M") or not m[1:].isdigit():
        raise ValueError(f"invalid milestone `{m}`")
    return int(m[1:])

target_m = ms_num(milestone)
raw_doc = tomllib.loads(checks_path.read_text(encoding="utf-8"))
if raw_doc.get("schema") != "frob.exitchecks/1":
    sys.stderr.write(f"review.sh: unexpected checks.toml schema {raw_doc.get('schema')!r}\n")
    sys.exit(3)

raw_checks = raw_doc.get("check", [])
by_id = {}
for c in raw_checks:
    cid = c["id"]
    if cid in by_id:
        sys.stderr.write(f"review.sh: duplicate check id `{cid}`\n")
        sys.exit(3)
    by_id[cid] = c

for cid, c in by_id.items():
    after = (c.get("after") or "").strip()
    if after:
        if after == cid or after not in by_id or by_id[after]["step"] != c["step"]:
            sys.stderr.write(f"review.sh: invalid `after = {after!r}` on check `{cid}`\n")
            sys.exit(3)

# Deterministic topological order: step asc, after constraint, id asc.
ordered = []
for step in sorted({int(c["step"]) for c in by_id.values()}):
    step_items = {cid: c for cid, c in by_id.items() if int(c["step"]) == step}
    indeg = {cid: (1 if (c.get("after") or "").strip() else 0) for cid, c in step_items.items()}
    deps = {cid: [] for cid in step_items}
    for cid, c in step_items.items():
        after = (c.get("after") or "").strip()
        if after:
            deps[after].append(cid)
    ready = sorted(cid for cid, d in indeg.items() if d == 0)
    step_out = []
    while ready:
        cur = ready.pop(0)
        step_out.append(step_items[cur])
        for ch in deps[cur]:
            indeg[ch] -= 1
            if indeg[ch] == 0:
                ready.append(ch)
                ready.sort()
    if len(step_out) != len(step_items):
        sys.stderr.write(f"review.sh: cycle in `after` at step {step}\n")
        sys.exit(3)
    ordered.extend(step_out)

due_checks = [c for c in ordered if ms_num(c["since"]) <= target_m]
present_ids = {c["id"] for c in due_checks}

REQUIRED = [
    ("firewall", "N40-07", 5),
    ("risk-review", "N41-01", 9),
    ("owner-calendar", "N40-35", 10),
    ("moonshot-cap", "N10a-02", 11),
]

blocks = []
warnings = []
checks_run = []
sections = []

for c in due_checks:
    cid = c["id"]
    owner = c["owner"]
    cmd_parts = shlex.split(c["command"])
    checks_run.append(cid)
    if not cmd_parts:
        blocks.append({"check": cid, "owner": owner, "id": cid, "reason": "attached-check-not-run: empty command"})
        sections.append((cid, owner, c["step"], "NOT RUN (`attached-check-not-run`): empty command"))
        continue
    prog = Path(cmd_parts[0])
    if "/" in cmd_parts[0] and not prog.is_absolute():
        prog = root / prog
    if "/" in cmd_parts[0] and not prog.is_file():
        msg = f"attached-check-not-run: missing command `{prog}`"
        blocks.append({"check": cid, "owner": owner, "id": cid, "reason": msg})
        sections.append((cid, owner, c["step"], f"NOT RUN: {msg}"))
        continue
    argv = [str(prog)] + cmd_parts[1:] + [milestone, "--root", str(root), "--json"]
    try:
        proc = subprocess.run(argv, cwd=str(root), capture_output=True, text=True)
    except OSError as exc:
        msg = f"attached-check-not-run: spawn failed ({exc})"
        (out_dir / f"{cid}.stdout").write_text("", encoding="utf-8")
        (out_dir / f"{cid}.stderr").write_text(f"{exc}\n", encoding="utf-8")
        blocks.append({"check": cid, "owner": owner, "id": cid, "reason": msg})
        sections.append((cid, owner, c["step"], f"NOT RUN: {msg}"))
        continue
    (out_dir / f"{cid}.stdout").write_text(proc.stdout, encoding="utf-8")
    (out_dir / f"{cid}.stderr").write_text(proc.stderr, encoding="utf-8")
    if proc.returncode != 0:
        msg = f"attached-check-not-run: exited {proc.returncode}"
        blocks.append({"check": cid, "owner": owner, "id": cid, "reason": msg})
        sections.append((cid, owner, c["step"], f"NOT RUN: {msg}"))
        continue
    try:
        payload = json.loads(proc.stdout)
        if not isinstance(payload, dict) or not isinstance(payload.get("blocks"), list):
            raise ValueError("missing `blocks` array")
    except Exception as exc:
        msg = f"attached-check-not-run: invalid JSON ({exc})"
        blocks.append({"check": cid, "owner": owner, "id": cid, "reason": msg})
        sections.append((cid, owner, c["step"], f"NOT RUN: {msg}"))
        continue
    sections.append((cid, owner, c["step"], str(payload.get("section", ""))))
    for i, b in enumerate(payload.get("blocks", [])):
        if isinstance(b, dict):
            blocks.append({
                "check": cid,
                "owner": owner,
                "id": str(b.get("id", f"{cid}-{i}")),
                "reason": str(b.get("reason", b.get("detail", "blocked"))),
            })
        else:
            blocks.append({"check": cid, "owner": owner, "id": f"{cid}-{i}", "reason": str(b)})
    for i, w in enumerate(payload.get("warnings", [])):
        if isinstance(w, dict):
            warnings.append({
                "check": cid,
                "id": str(w.get("id", f"{cid}-w{i}")),
                "text": str(w.get("text", w.get("detail", ""))),
            })
        else:
            warnings.append({"check": cid, "id": f"{cid}-w{i}", "text": str(w)})

for req_id, req_owner, req_step in REQUIRED:
    if req_id not in present_ids:
        checks_run.append(req_id)
        msg = f"required-check-missing: `{req_id}` absent from checks.toml"
        blocks.append({"check": req_id, "owner": req_owner, "id": req_id, "reason": msg})
        sections.append((req_id, req_owner, req_step, f"NOT RUN: {msg}"))

if not reality_line.strip():
    blocks.append({
        "check": "exit-record",
        "owner": "N40-05",
        "id": "record-0",
        "reason": "missing `reality:` line (GATE-GROUND-01 / RC-18)",
    })

verdict = "exited" if not blocks else "not exited: " + "; ".join(
    f"{b['check']}[{b['owner']}]/{b['id']}: {b['reason']}" for b in blocks
)

record = {
    "schema": "frob.exitrecord/1",
    "milestone": milestone,
    "reviewer_session": reviewer,
    "reality": reality_line,
    "checks_run": checks_run,
    "blocks": blocks,
    "warnings": warnings,
    "verdict": verdict,
}
canon_json = json.dumps(record, separators=(",", ":"), sort_keys=True)
(out_dir / "exit_record.json").write_text(canon_json + "\n", encoding="utf-8")

md_lines = [
    f"# Milestone {milestone} Exit Record",
    "",
    f"- Reviewer: `{reviewer}`",
    f"- Reality: `{reality_line}`",
    f"- Checks run: {', '.join(checks_run)}",
    "",
]
for cid, owner, step, sec in sections:
    md_lines.append(f"## `{cid}` (owner `{owner}`, step {step})")
    md_lines.append("")
    md_lines.append(sec)
    md_lines.append("")
md_lines.append(f"## Verdict: `{verdict}`")
md_text = "\n".join(md_lines) + "\n"
(out_dir / "EXIT.md").write_text(md_text, encoding="utf-8")

if json_mode:
    print(canon_json)
else:
    sys.stdout.write(md_text)

sys.exit(0 if not blocks else 3)
PY
  exit $?
fi

RUN_ARGS=(run "${MILESTONE}" --root "${ROOT}" --reviewer "${REVIEWER}" --checks "${CHECKS_PATH}" --out-dir "${OUT_DIR}" --reality "${REALITY}")
if [ -n "${IMPLEMENTERS}" ]; then
  RUN_ARGS+=(--implementers "${IMPLEMENTERS}")
fi
if [ "${JSON_MODE}" = "1" ]; then
  RUN_ARGS+=(--json)
fi

if [ -n "${FROB_EXIT_REVIEW_BIN:-}" ] && [ -x "${FROB_EXIT_REVIEW_BIN}" ]; then
  exec "${FROB_EXIT_REVIEW_BIN}" "${RUN_ARGS[@]}"
fi

exec cargo run --manifest-path "${REPO_ROOT}/Cargo.toml" --quiet --offline \
  -p frob-conformance --example exit_review -- "${RUN_ARGS[@]}"
