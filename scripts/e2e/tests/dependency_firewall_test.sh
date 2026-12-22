#!/usr/bin/env bash
# Fast zero-build self-test for scripts/e2e/dependency_firewall.sh (N40-07).
# Builds nothing: stubs FROB_XTASK_BIN and FROB_EXIT_REVIEW_BIN with tiny Python scripts matching
# the exact JSON contracts of `xtask` and `exit_review firewall-report`, and verifies:
#   - syntax (`bash -n`) and `--dry-run` exit 77
#   - metadata header (`bead=N40-07`, `gates=INT-TOOLCHAIN-01,INT-ASUP-01`, all 4 `plants`)
#   - full live run of `dependency_firewall.sh` (exit 0, NDJSON log, U/A metrics, evidence artifact)
#   - `--verify-plants` (`exit == 1`, `failed_asserts >= 1`, `unrelated_fails == 0`) on all 4 plants
# Never deletes files or directories (AGENTS.md Rule 6).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/dependency_firewall.sh"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); printf 'PASS: %s\n' "$1"; }
fail() { FAIL=$((FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }

if bash -n "${TARGET}"; then
  pass "bash -n syntax check passes for dependency_firewall.sh"
else
  fail "bash -n syntax check failed"
fi

if head -n 5 "${TARGET}" | grep -q "bead=N40-07" \
  && head -n 5 "${TARGET}" | grep -q "gates=INT-TOOLCHAIN-01,INT-ASUP-01" \
  && head -n 5 "${TARGET}" | grep -q "plants=outside-firewall,admission-inherited,missing-route-m2,pin-moved-during-freeze"; then
  pass "e2e metadata header declares bead=N40-07, gates, and all four plants"
else
  fail "e2e metadata header missing expected bead, gates, or plants"
fi

DRY_RC=0
DRY_OUT="$(bash "${TARGET}" --dry-run 2>&1)" || DRY_RC=$?
if [ "${DRY_RC}" -eq 77 ] && printf '%s\n' "${DRY_OUT}" | grep -q "dependency_firewall.sh"; then
  pass "--dry-run exits 77"
else
  fail "--dry-run returned rc=${DRY_RC}"
fi

WORK="${TMPDIR:-/tmp}/frob-n40-07-selftest-$$"
mkdir -p "${WORK}"

XTASK_STUB="${WORK}/stub_xtask.py"
cat > "${XTASK_STUB}" <<'PY'
#!/usr/bin/env python3
import hashlib, json, pathlib, sys

args = sys.argv[1:]
cmd = args[0] if args else ""
root = pathlib.Path(".")
write_receipt = False
for i, a in enumerate(args):
    if a == "--root" and i + 1 < len(args):
        root = pathlib.Path(args[i + 1])
    elif a == "--write-receipt":
        write_receipt = True

if cmd == "check-stack" and write_receipt:
    rdir = root / "receipts"
    rdir.mkdir(parents=True, exist_ok=True)
    h = hashlib.sha256(b"stub-receipt").hexdigest()
    (rdir / f"{h}.json").write_text('{"schema":"frob.stack-receipt/1"}\n', encoding="utf-8")
    (rdir / "HEAD").write_text(h + "\n", encoding="utf-8")
    (rdir / "LOCK_DIGEST").write_text(h + "\n", encoding="utf-8")
    print(json.dumps({"ok": True, "findings": [], "facts": {"wrote_receipt": h}}))
    sys.exit(0)

print(json.dumps({"ok": True, "findings": [], "facts": {"schema": "frob.check-stack/1"}}))
PY
chmod +x "${XTASK_STUB}"

REVIEW_STUB="${WORK}/stub_exit_review.py"
cat > "${REVIEW_STUB}" <<'PY'
#!/usr/bin/env python3
import hashlib, json, pathlib, subprocess, sys, tomllib

args = sys.argv[1:]
sub = args[0]
if sub == "hash-blake3":
    print(hashlib.sha256(pathlib.Path(args[1]).read_bytes()).hexdigest())
    sys.exit(0)
ms = args[1]
root = pathlib.Path(".")
meta_path = None
runs_path = None
skip_missing = False
i = 2
while i < len(args):
    if args[i] == "--root":
        root = pathlib.Path(args[i + 1]); i += 2
    elif args[i] == "--metadata":
        meta_path = pathlib.Path(args[i + 1]); i += 2
    elif args[i] == "--campaign-runs":
        runs_path = pathlib.Path(args[i + 1]); i += 2
    elif args[i] == "--skip-missing-route":
        skip_missing = True; i += 1
    elif args[i] in ("--skip-delegate", "--json"):
        i += 1
    else:
        i += 1

lock_raw = (root / "franken-stack.lock").read_bytes()
lock = tomllib.loads(lock_raw.decode("utf-8"))
digest = hashlib.sha256(lock_raw).hexdigest()
ms_ord = int(ms[1:])

a_fds = set()
for f in lock.get("foundation", []):
    req = f.get("required_at", [])
    opt = f.get("optional_at", [])
    cells = f.get("firewall_cells", {})
    if any(int(m[1:]) <= ms_ord for m in req + opt):
        a_fds.add(f["id"])
    if ms == "M0" and cells.get("M0") and not cells["M0"].startswith("("):
        a_fds.add(f["id"])

u_pkgs = []
u_groups = []
findings = []

# Detect outside-firewall cudarc in crates/*/Cargo.toml
crates_dir = root / "crates"
if crates_dir.is_dir():
    for cdir in sorted(crates_dir.iterdir()):
        mp = cdir / "Cargo.toml"
        if not mp.is_file():
            continue
        ctbl = tomllib.loads(mp.read_text(encoding="utf-8"))
        cname = ctbl.get("package", {}).get("name", cdir.name)
        for dep_name in ctbl.get("dependencies", {}):
            if dep_name == "cudarc":
                u_pkgs.append("cudarc")
                if "FD-CUDA" not in a_fds:
                    findings.append({
                        "kind": "foundation-outside-firewall",
                        "subject": f"{cname}->cudarc",
                        "package": "cudarc",
                        "pulling_crate": cname,
                        "manifest_path": f"crates/{cdir.name}/Cargo.toml",
                        "message": f"crate {cname} links cudarc outside {ms}",
                        "voided_runs": [],
                        "blocking": True,
                    })

# Detect admission-inherited when metadata exposes stats and M3 started > M0 record
if meta_path and meta_path.is_file():
    mdoc = json.loads(meta_path.read_text(encoding="utf-8"))
    for node in mdoc.get("resolve", {}).get("nodes", []):
        for feat in node.get("features", []):
            if feat == "stats":
                u_groups.append("stats")
                adm_dir = root / "receipts/admissions/INT-FSIM-14"
                if adm_dir.is_dir() and list(adm_dir.glob("*.json")):
                    findings.append({
                        "kind": "admission-inherited",
                        "subject": "FD-FSIM:stats",
                        "package": "stats",
                        "pulling_crate": "frob-fsim",
                        "manifest_path": "crates/frob-fsim/Cargo.toml",
                        "message": "M0 record cannot cover M3 first-use group stats",
                        "voided_runs": [],
                        "blocking": True,
                    })

# Detect missing-foundation-without-route at M2 for FD-CUDA
if not skip_missing and ms == "M2":
    gates = tomllib.loads((root / "registries/gates.toml").read_text(encoding="utf-8"))
    cuda_fail = any(
        g.get("id") == "INT-CUDA-01" and any(p.get("status") != "pass" for p in g.get("part", []))
        for g in gates.get("gate", [])
    )
    has_variant = (root / "registries/variants/m2-no-gpu.toml").is_file()
    if cuda_fail and not has_variant:
        findings.append({
            "kind": "missing-foundation-without-route",
            "subject": "FD-CUDA",
            "package": "cudarc",
            "pulling_crate": None,
            "manifest_path": "registries/gates.toml",
            "message": "FD-CUDA failed at M2 with no recorded variant:no-gpu",
            "voided_runs": [],
            "blocking": True,
        })

# Detect pin-moved-during-freeze at M7
if ms == "M7" and "freeze" in lock:
    fr = lock["freeze"]
    opened = fr.get("opened", "")
    closed = fr.get("closed", "")
    if opened and closed:
        l_open = subprocess.run(["git", "-C", str(root), "show", f"{opened}:franken-stack.lock"], capture_output=True, text=True).stdout
        l_close = subprocess.run(["git", "-C", str(root), "show", f"{closed}:franken-stack.lock"], capture_output=True, text=True).stdout
        d_open = tomllib.loads(l_open)["foundation"][0].get("git_rev")
        d_close = tomllib.loads(l_close)["foundation"][0].get("git_rev")
        if d_open != d_close:
            runs = json.loads(runs_path.read_text(encoding="utf-8")) if runs_path else []
            voided = sorted(r["run_id"] for r in runs)
            findings.append({
                "kind": "pin-moved-during-freeze",
                "subject": f"freeze:{fr.get('campaign', '')}",
                "package": None,
                "pulling_crate": None,
                "manifest_path": "franken-stack.lock",
                "message": f"pin moved between {opened} and {closed}",
                "voided_runs": voided,
                "blocking": True,
            })

passed = not any(f["blocking"] for f in findings)
out = {
    "schema": "frob.exit-firewall/1",
    "milestone": ms,
    "lock_digest": digest,
    "passed": passed,
    "u_packages": sorted(set(u_pkgs)),
    "u_groups": sorted(set(u_groups)),
    "a_foundations": sorted(a_fds),
    "routes_taken": [],
    "optional_routes_noted": [],
    "findings": findings,
    "foundations_section": "## Foundations\n",
}
print(json.dumps(out, sort_keys=True))
sys.exit(0 if passed else 3)
PY
chmod +x "${REVIEW_STUB}"

# Full normal-mode run using stubs and isolated log/scratch roots
LIVE_LOGS="${WORK}/logs"
LIVE_SCRATCH="${WORK}/scratch"
mkdir -p "${LIVE_LOGS}" "${LIVE_SCRATCH}"
LIVE_RC=0
E2E_LOGS_ROOT="${LIVE_LOGS}" \
E2E_SCRATCH_ROOT="${LIVE_SCRATCH}" \
FROB_XTASK_BIN="${XTASK_STUB}" \
FROB_EXIT_REVIEW_BIN="${REVIEW_STUB}" \
  bash "${TARGET}" >"${WORK}/live.out" 2>"${WORK}/live.err" || LIVE_RC=$?
if [ "${LIVE_RC}" -eq 0 ]; then
  pass "normal-mode dependency_firewall.sh passes cleanly with stubs (exit 0)"
else
  fail "normal-mode dependency_firewall.sh failed (rc=${LIVE_RC}): $(cat "${WORK}/live.err")"
fi

LATEST_STAMP="$(cat "${LIVE_LOGS}/dependency_firewall/LATEST" 2>/dev/null || true)"
NDJSON="${LIVE_LOGS}/dependency_firewall/${LATEST_STAMP}.ndjson"
EVIDENCE="${LIVE_LOGS}/dependency_firewall/${LATEST_STAMP}.artifacts/dependency_firewall_evidence.json"

if [ -f "${NDJSON}" ] \
  && grep -q '"event":"summary"' "${NDJSON}" \
  && grep -q 'INT-TOOLCHAIN-01' "${NDJSON}" \
  && grep -q 'INT-ASUP-01' "${NDJSON}" \
  && grep -q 'u_packages_count' "${NDJSON}" \
  && grep -q 'a_foundations_count' "${NDJSON}"; then
  pass "NDJSON log records summary, INT-TOOLCHAIN-01, INT-ASUP-01, and U/A metrics"
else
  fail "NDJSON log missing expected summary/gates/metrics (${NDJSON})"
fi

F_E2E="${FROB_E2E_TOOL:-$(command -v frob-e2e 2>/dev/null || ls "${REPO_ROOT}"/target/debug/frob-e2e "${REPO_ROOT}"/target/release/frob-e2e "${TMPDIR:-/tmp}"/frob-e2e/debug/frob-e2e 2>/dev/null | head -n1 || true)}"
if [ -n "${F_E2E}" ] && [ -x "${F_E2E}" ]; then
  if "${F_E2E}" lint "${NDJSON}"; then
    pass "frob-e2e lint passes with zero diagnostics on NDJSON log"
  else
    fail "frob-e2e lint failed on ${NDJSON}"
  fi
fi

if [ -f "${EVIDENCE}" ] && python3 -B - "${EVIDENCE}" <<'PY'
import json, sys
doc = json.load(open(sys.argv[1], encoding="utf-8"))
ev = doc["evidence"]
assert ev == {"claim": "known-answer", "class": "Tested", "tier": "G0:host", "determinism": "D0", "seed": 0}, ev
assert doc["first_offending_package"] == "cudarc"
assert doc["first_offending_manifest"] == "crates/frob-sim/Cargo.toml"
assert doc["voided_runs"] == ["run-01-open", "run-02-mid", "run-03-close"]
PY
then
  pass "evidence artifact contains exact known-answer/Tested/G0:host/D0/seed=0 block and offending details"
else
  fail "evidence artifact validation failed (${EVIDENCE})"
fi

# Verify all 4 declared plants fail with rc=1, failed_asserts >= 1, and unrelated_fails == 0
for plant in outside-firewall admission-inherited missing-route-m2 pin-moved-during-freeze; do
  PLOGS="${WORK}/plant_logs_${plant}"
  PSCRATCH="${WORK}/plant_scratch_${plant}"
  mkdir -p "${PLOGS}" "${PSCRATCH}"
  PRC=0
  E2E_LOGS_ROOT="${PLOGS}" \
  E2E_SCRATCH_ROOT="${PSCRATCH}" \
  E2E_PLANT_FAILURE="${plant}" \
  FROB_XTASK_BIN="${XTASK_STUB}" \
  FROB_EXIT_REVIEW_BIN="${REVIEW_STUB}" \
    bash "${TARGET}" >"${WORK}/plant_${plant}.out" 2>"${WORK}/plant_${plant}.err" || PRC=$?
  PSTAMP="$(cat "${PLOGS}/dependency_firewall/LATEST" 2>/dev/null || true)"
  PNDJSON="${PLOGS}/dependency_firewall/${PSTAMP}.ndjson"
  if [ "${PRC}" -eq 1 ] && [ -f "${PNDJSON}" ] && python3 -B - "${PNDJSON}" "${plant}" <<'PY'
import json, sys
lines = [json.loads(l) for l in open(sys.argv[1], encoding="utf-8") if l.strip()]
plant = sys.argv[2]
failed = [l for l in lines if l.get("event") == "assert" and l.get("status") == "fail"]
unrelated = [l for l in failed if plant not in (l.get("name") or "")]
assert len(failed) >= 1, f"expected >= 1 failed assert for {plant}, got 0"
assert len(unrelated) == 0, f"unexpected unrelated fails for {plant}: {unrelated}"
PY
  then
    pass "plant '${plant}' caught (rc=1, failed_asserts>=1, unrelated_fails=0)"
  else
    fail "plant '${plant}' audit failed (rc=${PRC})"
  fi
done

printf '\nResults: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
