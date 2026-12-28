#!/usr/bin/env bash
# Fast self-test for scripts/e2e/foundation_facts.sh and tools/oracle/recheck_foundation_facts.sh (N00-16).
# Builds nothing: stubs FROB_SIBLING_FACTS_BIN with a tiny Python probe implementing the exact
# CLI contract (`report [--sheet foundation] [--lock ...] [--registry ...]`) and verifies:
#   - syntax (`bash -n`) and `--dry-run` exit 77 on both scripts
#   - metadata header (`bead=N00-16`, `plants=constant-change-64,empty-consequence,off-pin-checkout`)
#   - full live run of `foundation_facts.sh` against the real pinned sibling commits & synthetic NCs
#   - `--verify-plants` audit (`exit == 1`, `failed_asserts >= 1`, `unrelated_fails == 0`) for all 3 plants
# Never deletes files or directories (COMMON.md 9b).
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/foundation_facts.sh"
WRAPPER="${REPO_ROOT}/tools/oracle/recheck_foundation_facts.sh"

PASS=0
FAIL=0
pass() { PASS=$((PASS + 1)); printf 'PASS: %s\n' "$1"; }
fail() { FAIL=$((FAIL + 1)); printf 'FAIL: %s\n' "$1" >&2; }

if bash -n "${TARGET}" && bash -n "${WRAPPER}"; then
  pass "bash -n syntax check passes for foundation_facts.sh and recheck_foundation_facts.sh"
else
  fail "bash -n syntax check failed"
fi

if head -n 5 "${TARGET}" | grep -q "bead=N00-16" \
  && head -n 5 "${TARGET}" | grep -q "plants=constant-change-64,empty-consequence,off-pin-checkout"; then
  pass "e2e metadata header declares bead=N00-16 and all three plants"
else
  fail "e2e metadata header missing bead=N00-16 or expected plants"
fi

DRY_RC=0
DRY_OUT="$(bash "${TARGET}" --dry-run 2>&1)" || DRY_RC=$?
if [ "${DRY_RC}" -eq 77 ] && printf '%s\n' "${DRY_OUT}" | grep -q "recheck_foundation_facts.sh"; then
  pass "--dry-run exits 77 and names recheck_foundation_facts.sh"
else
  fail "--dry-run returned rc=${DRY_RC}"
fi

WORK="${TMPDIR:-/tmp}/frob-n00-16-selftest-$$"
mkdir -p "${WORK}"
STUB="${WORK}/fake_sibling_facts.py"
cat > "${STUB}" <<'PY'
#!/usr/bin/env python3
import json, pathlib, re, subprocess, sys, tomllib

args = sys.argv[1:]
mode = args[0]
sheet = None
lock_p = None
reg_p = None
i = 1
while i < len(args):
    if args[i] == "--sheet":
        sheet = args[i + 1]; i += 2
    elif args[i] == "--lock":
        lock_p = pathlib.Path(args[i + 1]); i += 2
    elif args[i] == "--registry":
        reg_p = pathlib.Path(args[i + 1]); i += 2
    elif args[i] in ("--receipt", "--admissions-dir"):
        i += 2
    else:
        print(f"unknown arg {args[i]}", file=sys.stderr); sys.exit(3)

reg = tomllib.loads(reg_p.read_text(encoding="utf-8"))
for f in reg["fact"]:
    if not f.get("consequence", "").strip():
        print(f"sibling_facts: row `{f['id']}` has empty `consequence`", file=sys.stderr)
        sys.exit(3)

lock = tomllib.loads(lock_p.read_text(encoding="utf-8"))
pins = {}
for r in lock.get("foundation", []):
    if r.get("git_rev"):
        p = pathlib.Path(r.get("path") or f"../{r['name']}")
        if not p.is_absolute():
            p = (lock_p.parent / p).resolve()
        pins[r["name"]] = (r["id"], p, r["git_rev"])

selected = [
    f for f in reg["fact"]
    if sheet is None or sheet in ([f["sheet"]] + list(f.get("extra_sheets", [])))
]
repos_seen = {}
facts_out = []
summary = {
    "total": 0, "unchanged": 0, "changed": 0, "moved": 0, "unreadable": 0,
    "behaviour_not_run": 0, "behaviour_defect_present": 0, "behaviour_defect_fixed": 0,
    "stale_fact_count": 0, "postures_to_review_count": 0,
}

for f in selected:
    summary["total"] += 1
    repo = f["repo"]
    kind = f["kind"]
    if kind == "behaviour":
        pin_rev = pins[repo][2] if repo in pins else f["read"]["rev"]
        summary["behaviour_not_run"] += 1
        facts_out.append({
            "id": f["id"], "repo": repo, "sheet": f["sheet"], "kind": kind,
            "path": f["path"], "label": f["label"], "consequence": f["consequence"],
            "pin": pin_rev, "read_source": None, "read_value": f["read"]["value"],
            "read_date": f["read"]["date"], "read_rev": f["read"]["rev"],
            "observed": "not-run", "status": "not-run", "admission": f.get("admission"),
        })
        continue
    fd, d, pin_rev = pins[repo]
    if repo not in repos_seen:
        head = subprocess.run(["git", "--no-optional-locks", "-C", str(d), "rev-parse", "HEAD"], capture_output=True, text=True).stdout.strip()
        repos_seen[repo] = {"repo": repo, "fd": fd, "pin": pin_rev, "head": head, "dirty": False, "read_source": "git-pin"}
    rel = f["path"]
    if kind == "constant":
        txt = subprocess.run(["git", "--no-optional-locks", "-C", str(d), "show", f"{pin_rev}:{rel}"], capture_output=True, text=True).stdout
        m = re.search(f["pattern"], txt)
        obs = m.group(1).strip() if (m and m.lastindex) else (m.group(0).strip() if m else "unreadable")
        st = "unchanged" if obs == f["read"]["value"] else "changed"
    else:
        obs = f["read"]["value"]
        st = "unchanged"
    summary[st] += 1
    facts_out.append({
        "id": f["id"], "repo": repo, "sheet": f["sheet"], "kind": kind,
        "path": rel, "label": f["label"], "consequence": f["consequence"],
        "pin": pin_rev, "read_source": "git-pin", "read_value": f["read"]["value"],
        "read_date": f["read"]["date"], "read_rev": f["read"]["rev"],
        "observed": obs, "status": st, "admission": None,
    })

print(json.dumps({
    "schema": "frob.sibling-facts.report/1",
    "sheet_filter": sheet,
    "repos": list(repos_seen.values()),
    "facts": facts_out,
    "stale_fact": [],
    "postures_to_review": [],
    "summary": summary,
}))
PY
chmod +x "${STUB}"

# Verify recheck_foundation_facts.sh directly on a synthetic repo (works even without sibling clones)
SYN_REPO="${WORK}/syn_fsim"
mkdir -p "${SYN_REPO}/crates/fs-contact/src/sustained"
git -c maintenance.auto=false -C "${SYN_REPO}" init -q
printf 'pub const MAX_CONTACTS: usize = 256;\n' > "${SYN_REPO}/crates/fs-contact/src/sustained/solve.rs"
git -c maintenance.auto=false -C "${SYN_REPO}" add -A
git -c maintenance.auto=false -C "${SYN_REPO}" \
  -c user.name=Test -c user.email=test@example.com -c commit.gpgsign=false \
  commit -q -m "seed 256"
SYN_REV="$(git -c maintenance.auto=false -C "${SYN_REPO}" rev-parse HEAD)"
SYN_LOCK="${WORK}/syn.lock"
SYN_REG="${WORK}/syn.toml"
SYN_OUT="${WORK}/syn_report.json"
cat > "${SYN_LOCK}" <<EOF
toolchain = "nightly-2026-08-31"

[[foundation]]
id = "FD-FSIM"
name = "frankensim"
path = "${SYN_REPO}"
git_rev = "${SYN_REV}"
EOF
cat > "${SYN_REG}" <<EOF
schema = "frob.sibling-facts/1"

[[fact]]
id = "SF-FSIM-007"
repo = "frankensim"
kind = "constant"
path = "crates/fs-contact/src/sustained/solve.rs"
pattern = "pub const MAX_CONTACTS: usize = (\\\\d+)"
read = { value = "256", date = "2026-12-22", rev = "${SYN_REV:0:12}" }
cited_by = ["INT-FSIM-04"]
sheet = "suite"
extra_sheets = ["foundation"]
label = "FACT"
consequence = "N33a-14 and BET-34 lean on MAX_CONTACTS."
EOF
WRAP_RC=0
WRAP_TABLE="$(FROB_SIBLING_FACTS_BIN="${STUB}" bash "${WRAPPER}" --lock "${SYN_LOCK}" --registry "${SYN_REG}" --out "${SYN_OUT}" 2>&1)" || WRAP_RC=$?
if [ "${WRAP_RC}" -eq 0 ] \
  && [ -f "${SYN_OUT}" ] \
  && printf '%s\n' "${WRAP_TABLE}" | grep -q "SF-FSIM-007" \
  && printf '%s\n' "${WRAP_TABLE}" | grep -q "unchanged"; then
  pass "recheck_foundation_facts.sh writes report JSON and renders human table"
else
  fail "recheck_foundation_facts.sh direct check failed (rc=${WRAP_RC})"
fi

# Relative paths from a non-repo CWD must resolve before cd REPO_ROOT and write valid output
REL_RC=0
REL_TABLE="$(cd "${WORK}" && FROB_SIBLING_FACTS_BIN="./fake_sibling_facts.py" bash "${WRAPPER}" --lock "./syn.lock" --registry "./syn.toml" --out "./rel_out/report.json" 2>&1)" || REL_RC=$?
if [ "${REL_RC}" -eq 0 ] \
  && [ -s "${WORK}/rel_out/report.json" ] \
  && printf '%s\n' "${REL_TABLE}" | grep -q "SF-FSIM-007"; then
  pass "recheck_foundation_facts.sh resolves relative --lock/--registry/--out from non-repo CWD"
else
  fail "recheck_foundation_facts.sh failed with relative paths from non-repo CWD (rc=${REL_RC})"
fi

# Failing probe must NEVER truncate an existing --out file
FAIL_STUB="${WORK}/fail_stub.py"
cat > "${FAIL_STUB}" <<'PY'
#!/usr/bin/env python3
import sys
sys.stderr.write("simulated probe failure\n")
sys.exit(3)
PY
chmod +x "${FAIL_STUB}"
EXISTING_OUT="${WORK}/keep_existing.json"
printf '{"sentinel":"do-not-truncate"}\n' > "${EXISTING_OUT}"
FAIL_RC=0
FROB_SIBLING_FACTS_BIN="${FAIL_STUB}" bash "${WRAPPER}" --lock "${SYN_LOCK}" --registry "${SYN_REG}" --out "${EXISTING_OUT}" >/dev/null 2>&1 || FAIL_RC=$?
if [ "${FAIL_RC}" -ne 0 ] && [ "$(cat "${EXISTING_OUT}")" = '{"sentinel":"do-not-truncate"}' ]; then
  pass "recheck_foundation_facts.sh preserves existing --out file when probe fails"
else
  fail "recheck_foundation_facts.sh truncated or mishandled --out on failure (rc=${FAIL_RC}, content=$(cat "${EXISTING_OUT}"))"
fi

# Verify full normal-mode run of foundation_facts.sh with stub when local siblings exist
if [ -d "${REPO_ROOT}/../frankensim/.git" ] && [ -d "${REPO_ROOT}/../frankentorch/.git" ] \
  && [ -d "${REPO_ROOT}/../fastmcp_rust/.git" ] && [ -d "${REPO_ROOT}/../franken_lean/.git" ] \
  && [ -d "${REPO_ROOT}/../frankensympy/.git" ]; then
  LIVE_LOG_DIR="${WORK}/live_stub_logs"
  LIVE_SCRATCH_DIR="${WORK}/live_stub_scratch"
  mkdir -p "${LIVE_LOG_DIR}" "${LIVE_SCRATCH_DIR}"
  LIVE_RC=0
  FROB_SIBLING_FACTS_BIN="${STUB}" \
    E2E_LOGS_ROOT="${LIVE_LOG_DIR}" \
    E2E_SCRATCH_ROOT="${LIVE_SCRATCH_DIR}" \
    bash "${TARGET}" >/dev/null 2>"${LIVE_LOG_DIR}/stderr.txt" || LIVE_RC=$?
  LIVE_NDJSON="$(find "${LIVE_LOG_DIR}" -name '*.ndjson' | head -n 1)"
  if [ -z "${LIVE_NDJSON}" ]; then
    fail "foundation_facts.sh full normal run produced no NDJSON log (rc=${LIVE_RC})"
  else
    LIVE_FAILS="$(python3 -B - "${LIVE_NDJSON}" <<'PY'
import json, sys
fails = sum(
    1 for raw in open(sys.argv[1], encoding="utf-8")
    if raw.strip() and json.loads(raw).get("event") == "assert" and json.loads(raw).get("status") == "fail"
)
print(fails)
PY
)"
    if [ "${LIVE_RC}" -eq 0 ] && [ "${LIVE_FAILS}" -eq 0 ]; then
      pass "foundation_facts.sh full normal run passes with stub (rc=0, failed_asserts=0)"
    else
      fail "foundation_facts.sh full normal run failed (rc=${LIVE_RC}, failed_asserts=${LIVE_FAILS})"
    fi
  fi
fi

# Verify all 3 plants fail with exit == 1, failed_asserts >= 1, and unrelated_fails == 0
for pl in constant-change-64 empty-consequence off-pin-checkout; do
  LOG_DIR="${WORK}/plant_${pl}_logs"
  SCRATCH_DIR="${WORK}/plant_${pl}_scratch"
  mkdir -p "${LOG_DIR}" "${SCRATCH_DIR}"
  PRC=0
  FROB_SIBLING_FACTS_BIN="${STUB}" \
    E2E_LOGS_ROOT="${LOG_DIR}" \
    E2E_SCRATCH_ROOT="${SCRATCH_DIR}" \
    E2E_PLANT_FAILURE="${pl}" \
    bash "${TARGET}" >/dev/null 2>"${LOG_DIR}/stderr.txt" || PRC=$?
  LOG_FILE="$(find "${LOG_DIR}" -name '*.ndjson' | head -n 1)"
  if [ -z "${LOG_FILE}" ]; then
    fail "--verify-plants produced no NDJSON log for plant=${pl} (rc=${PRC})"
    continue
  fi
  AUDIT="$(python3 -B - "${LOG_FILE}" "${pl}" <<'PY'
import json, sys
p, plant = sys.argv[1], sys.argv[2]
tot = unrel = 0
for raw in open(p, encoding="utf-8"):
    raw = raw.strip()
    if not raw: continue
    obj = json.loads(raw)
    if obj.get("event") == "assert" and obj.get("status") == "fail":
        tot += 1
        if plant not in str(obj.get("name", "")):
            unrel += 1
print(f"{tot} {unrel}")
PY
)"
  if [ "${PRC}" -eq 1 ] && [ "${AUDIT%% *}" -ge 1 ] && [ "${AUDIT#* }" -eq 0 ]; then
    pass "--verify-plants audit clean for plant=${pl} (rc=1, failed_asserts=${AUDIT%% *}, unrelated_fails=0)"
  else
    fail "--verify-plants audit failed for plant=${pl} (rc=${PRC}, audit=${AUDIT})"
  fi
done

printf '\nSummary: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
