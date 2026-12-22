#!/usr/bin/env bash
# Build-free self-test for N40-05 (`scripts/exit/review.sh`, `scripts/exit/checks.toml`,
# `scripts/e2e/exit_protocol.sh`) and N40-09 (`register-agreement` step 5 since M1).
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"

PASS=0
FAIL=0

ok() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

# 1. Bash syntax check on all exit scripts + E2E script.
for rel in \
  scripts/exit/review.sh \
  scripts/exit/demo-step3.sh \
  scripts/exit/firewall.sh \
  scripts/exit/risks-complete.sh \
  scripts/exit/owner-calendar.sh \
  scripts/exit/open-complete.sh \
  scripts/exit/moonshot-cap.sh \
  scripts/e2e/exit_protocol.sh; do
  if bash -n "${REPO_ROOT}/${rel}"; then
    ok "bash -n ${rel}"
  else
    fail "bash -n ${rel}"
  fi
done

# 2. Verify scripts/exit/checks.toml schema, 4 required checks, demo-step3 (AC3), and register-agreement (N40-09, step 5, M1).
if python3 - "${REPO_ROOT}/scripts/exit/checks.toml" <<'PY'
import sys, tomllib
from pathlib import Path
doc = tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert doc.get("schema") == "frob.exitchecks/1", doc.get("schema")
by_id = {c["id"]: c for c in doc.get("check", [])}
for req in ("firewall", "risk-review", "owner-calendar", "moonshot-cap"):
    assert req in by_id, f"missing required check {req}"
ds = by_id["demo-step3"]
assert ds["owner"] == "N40-05" and ds["step"] == 3 and ds["since"] == "M0", ds
assert ds["command"] == "scripts/exit/demo-step3.sh", ds
ra = by_id["register-agreement"]
assert ra["owner"] == "N40-09" and ra["step"] == 5 and ra["since"] == "M1", ra
assert ra["command"] == "scripts/exit/register-agreement.sh", ra
PY
then
  ok "scripts/exit/checks.toml schema + 4 required checks + demo-step3 (AC3) + N40-09 M1 step 5 valid"
else
  fail "scripts/exit/checks.toml validation failed"
fi

# 3. Verify --dry-run exits 77.
set +e
E2E_DRY_RUN=1 bash "${REPO_ROOT}/scripts/e2e/exit_protocol.sh" >/dev/null 2>&1
DRC=$?
set -e
if [ "${DRC}" -eq 77 ]; then
  ok "exit_protocol.sh --dry-run exited 77"
else
  fail "exit_protocol.sh --dry-run exited ${DRC} (expected 77)"
fi

# 4. Run full build-free positive + negative controls lane (--fast-offline).
if bash "${REPO_ROOT}/scripts/e2e/exit_protocol.sh" --fast-offline >/dev/null 2>&1; then
  ok "exit_protocol.sh --fast-offline passed (M0/M1 clean + 7 controls caught incl. RC-18 GATE-GROUND-01)"
else
  fail "exit_protocol.sh --fast-offline failed"
fi

# 5. Verify all 5 planted negative controls fail closed (exit 1), isolating plant logs from clean log lint.
PLANT_LOGS_DIR="$(mktemp -d "${TMPDIR:-/tmp}/frob-exit-plant-logs.XXXXXX")"
for plant in self-cert nonzero-check-as-pass missing-required-check register-agreement-rc31 demo-mcp-unreachable; do
  set +e
  E2E_LOGS_ROOT="${PLANT_LOGS_DIR}" E2E_PLANT_FAILURE="${plant}" bash "${REPO_ROOT}/scripts/e2e/exit_protocol.sh" --fast-offline >/dev/null 2>&1
  PRC=$?
  set -e
  if [ "${PRC}" -eq 1 ]; then
    ok "plant ${plant} caught (exit 1)"
  else
    fail "plant ${plant} not caught (exit ${PRC}, expected 1)"
  fi
done

# 6. Verify RC-62: non-executable attached check fails closed with exit 3 and attached-check-not-run.
RC62_DIR="$(mktemp -d "${TMPDIR:-/tmp}/frob-exit-rc62.XXXXXX")"
mkdir -p "${RC62_DIR}/scripts/exit"
cat > "${RC62_DIR}/scripts/exit/nonexec.sh" <<'SH'
#!/usr/bin/env bash
printf '{"blocks":[],"warnings":[],"section":"should never execute"}\n'
SH
chmod 0644 "${RC62_DIR}/scripts/exit/nonexec.sh"
cat > "${RC62_DIR}/scripts/exit/checks.toml" <<'TOML'
schema = "frob.exitchecks/1"

[[check]]
id = "firewall"
owner = "N40-07"
step = 5
since = "M0"
command = "scripts/exit/nonexec.sh"
TOML
set +e
bash "${REPO_ROOT}/scripts/exit/review.sh" M0 \
  --root "${RC62_DIR}" \
  --reviewer "rc62-reviewer" \
  --checks "${RC62_DIR}/scripts/exit/checks.toml" \
  --out-dir "${RC62_DIR}/out" \
  --json --fast-check > "${RC62_DIR}/stdout.json" 2> "${RC62_DIR}/stderr.log"
RC62_EXIT=$?
set -e
if [ "${RC62_EXIT}" -eq 3 ] && python3 - "${RC62_DIR}/out/exit_record.json" <<'PY'
import json, sys
from pathlib import Path
rec = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert rec["verdict"].startswith("not exited:"), rec["verdict"]
reasons = [b["reason"] for b in rec["blocks"] if b["check"] == "firewall"]
assert any("attached-check-not-run" in r for r in reasons), reasons
PY
then
  ok "RC-62 non-executable attached check caught fail-closed (exit 3, attached-check-not-run)"
else
  fail "RC-62 non-executable attached check failed (exit ${RC62_EXIT})"
fi

# 7. Verify missing demo_runs.json causes demo-step3.sh to fail closed (exit 3 -> not-run, never pass).
DM_DIR="$(mktemp -d "${TMPDIR:-/tmp}/frob-exit-demo-missing.XXXXXX")"
mkdir -p "${DM_DIR}/registries"
cp "${REPO_ROOT}/registries/verbs.toml" "${DM_DIR}/registries/verbs.toml"
set +e
FROB_DEMO_STEP3_FAST_CHECK=1 bash "${REPO_ROOT}/scripts/exit/demo-step3.sh" M0 --root "${DM_DIR}" --json >/dev/null 2>&1
DM_EXIT=$?
set -e
if [ "${DM_EXIT}" -eq 3 ]; then
  ok "demo-step3 missing run record fails closed (exit 3 -> not-run)"
else
  fail "demo-step3 missing run record exited ${DM_EXIT} (expected 3)"
fi

# 8. Lint newest exit_protocol NDJSON log via real frob-e2e (honor E2E_LOGS_ROOT when set).
if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  LOGS_BASE="${E2E_LOGS_ROOT:-${REPO_ROOT}/target/e2e-logs}"
  NEWEST="$(find "${LOGS_BASE}/exit_protocol" -maxdepth 1 -name '*.ndjson' 2>/dev/null | sort | tail -n 1 || true)"
  if [ -n "${NEWEST}" ] && "${REPO_ROOT}/target/debug/frob-e2e" lint "${NEWEST}" >/dev/null 2>&1; then
    ok "frob-e2e lint passed on exit_protocol log"
  else
    fail "frob-e2e lint failed on exit_protocol log"
  fi
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
