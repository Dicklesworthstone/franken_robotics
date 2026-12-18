#!/usr/bin/env bash
# Zero-sorry, zero-admit, standard-axioms-only Lean 4 empty-environment verifier
# for FrankenRobotics proof capsules (RCB-09B, GATE-LEMMA-02 / GATE-LEMMA-05).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 compatible.

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
CAPSULES_DIR="${1:-${REPO_ROOT}/lean/capsules}"

if ! command -v lean >/dev/null 2>&1; then
  printf 'ERROR: lean binary not found in PATH\n' >&2
  exit 2
fi

CAPSULES=(
  "${CAPSULES_DIR}/lie_invariants.lean"
  "${CAPSULES_DIR}/inertia_cone.lean"
  "${CAPSULES_DIR}/farkas_exact_rat.lean"
  "${CAPSULES_DIR}/galois_shield.lean"
)

python3 - "${CAPSULES[@]}" <<'PY'
import json
import re
import subprocess
import sys
from pathlib import Path

files = [Path(p) for p in sys.argv[1:]]
ALLOWED_AXIOMS = {"propext", "Classical.choice", "Quot.sound"}
FORBIDDEN_TOKENS = re.compile(r"\b(sorry|admit|axiom)\b")

results = []
for fp in files:
    if not fp.is_file():
        print(json.dumps({"ok": False, "error": "missing-capsule", "path": str(fp)}))
        sys.exit(1)
    raw = fp.read_text(encoding="utf-8")
    # Strip block comments /- ... -/ and line comments -- ... before lexical scan
    stripped = re.sub(r"/-.*?-/", "", raw, flags=re.S)
    stripped = re.sub(r"--[^\n]*", "", stripped)
    m_forb = FORBIDDEN_TOKENS.search(stripped)
    if m_forb:
        print(json.dumps({"ok": False, "error": "forbidden-proof-token", "token": m_forb.group(1), "path": str(fp)}))
        sys.exit(1)
    proc = subprocess.run(["lean", str(fp)], capture_output=True, text=True, timeout=60)
    if proc.returncode != 0:
        print(json.dumps({"ok": False, "error": "lean-kernel-rejected", "path": str(fp), "stderr": proc.stderr[:500], "stdout": proc.stdout[:500]}))
        sys.exit(1)
    # Audit `#print axioms` output strictly
    theorems_checked = 0
    out_flat = re.sub(r"\s+", " ", proc.stdout)
    for m in re.finditer(r"'([^']+)' depends on axioms: \[([^\]]*)\]", out_flat):
        thm = m.group(1)
        axs = {a.strip() for a in m.group(2).split(",") if a.strip()}
        bad = sorted(axs - ALLOWED_AXIOMS)
        if bad:
            print(json.dumps({"ok": False, "error": "unapproved-axiom", "theorem": thm, "bad_axioms": bad, "path": str(fp)}))
            sys.exit(1)
        theorems_checked += 1
    for m in re.finditer(r"'([^']+)' does not depend on any axioms", out_flat):
        theorems_checked += 1
    if theorems_checked == 0:
        print(json.dumps({"ok": False, "error": "no-audited-theorems", "path": str(fp)}))
        sys.exit(1)
    results.append({"capsule": fp.name, "theorems_checked": theorems_checked, "zero_sorry": True})

print(json.dumps({"ok": True, "capsules": len(results), "total_theorems": sum(r["theorems_checked"] for r in results), "details": results}))
PY
