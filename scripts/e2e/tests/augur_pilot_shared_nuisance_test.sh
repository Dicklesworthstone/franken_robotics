#!/usr/bin/env bash
# Build-free checks of the N25e-40 entry point and the evidence it references.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
script="${root}/scripts/e2e/augur_pilot_shared_nuisance.sh"
test -x "${script}"
bash -n "${script}"

rc=0
out="$(bash "${script}" --dry-run)" || rc=$?
if [ "${rc}" -ne 77 ] || [ "${out}" != "[dry-run] augur_pilot_shared_nuisance.sh" ]; then
  printf 'unexpected dry run (exit %s) %s\n' "${rc}" "${out}" >&2
  exit 1
fi

python3 -B - "${root}" "${script}" <<'PY'
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tomllib

root, script = map(Path, sys.argv[1:])
header = script.read_text().splitlines()[1]
if not header.startswith("# e2e: "):
    raise SystemExit("missing STD-E2E header")
fields = dict(pair.split("=", 1) for pair in header.split()[2:])
if (fields["bead"], fields["gates"], fields["plants"]) != (
    "N25e-40", "GATE-AUGUR-34", "d-as-p,tau-shared-q-indep"
):
    raise SystemExit("script no longer selects the registered gate and both controls")

def digest(path):
    binary = os.environ.get("FROB_PILOTS_BIN")
    cmd = [binary, "hash"] if binary else ["b3sum", "--no-names"]
    return "blake3:" + subprocess.check_output([*cmd, path], text=True).strip()

reg = root / "crates/frob-conformance/registry/pilots.toml"
row, = [p for p in tomllib.loads(reg.read_text())["pilot"] if p["id"] == "PILOT-NUISANCE-01"]
protocol = row["protocol"]
pin = digest(root / "docs/pilots/PILOT-NUISANCE-01.md")
if pin != protocol["blake3"] or protocol["ledger_seq"] != "0001":
    raise SystemExit("frozen protocol changed")
if row["gated_beads"] != ["N25e-38", "N25e-39", "N25e-41"]:
    raise SystemExit("wrong gated beads")
if row["status"] == "registered":
    if row.get("result"):
        raise SystemExit("unexpected result before measurement")
else:
    result, = row["result"]
    if (result["ledger_seq"], result["protocol_blake3"], result["verdict"]) != (
        "0002", pin, row["status"]
    ):
        raise SystemExit("result and registration disagree")
    path = root / "receipts/pilots" / (result["receipt"].removeprefix("blake3:") + ".json")
    receipt = json.loads(path.read_bytes())
    truth = root / "fixtures/augur/pad-relaxation/truth.json"
    if digest(path) != result["receipt"] or digest(truth) != receipt["truth_blake3"]:
        raise SystemExit("pinned receipt or truth changed")
    sha = "sha256:" + hashlib.sha256(truth.read_bytes()).hexdigest() + "\n"
    if truth.with_suffix(".sha256").read_text() != sha:
        raise SystemExit("wrong truth SHA-256")
    if receipt["protocol_blake3"] != pin or receipt["verdict"] != result["verdict"]:
        raise SystemExit("receipt and result disagree")
print("N25e-40 dry run, header and", row["status"], "evidence OK", pin)
PY
