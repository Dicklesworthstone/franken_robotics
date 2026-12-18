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

# 2. Verify scripts/exit/checks.toml schema, 4 required checks, and register-agreement (N40-09, step 5, M1).
if python3 - "${REPO_ROOT}/scripts/exit/checks.toml" <<'PY'
import sys, tomllib
from pathlib import Path
doc = tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert doc.get("schema") == "frob.exitchecks/1", doc.get("schema")
by_id = {c["id"]: c for c in doc.get("check", [])}
for req in ("firewall", "risk-review", "owner-calendar", "moonshot-cap"):
    assert req in by_id, f"missing required check {req}"
ra = by_id["register-agreement"]
assert ra["owner"] == "N40-09" and ra["step"] == 5 and ra["since"] == "M1", ra
assert ra["command"] == "scripts/exit/register-agreement.sh", ra
PY
then
  ok "scripts/exit/checks.toml schema + 4 required checks + N40-09 M1 step 5 valid"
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
  ok "exit_protocol.sh --fast-offline passed (M0/M1 clean + 4 controls caught)"
else
  fail "exit_protocol.sh --fast-offline failed"
fi

# 5. Verify all 4 planted negative controls fail closed (exit 1).
for plant in self-cert nonzero-check-as-pass missing-required-check register-agreement-rc31; do
  set +e
  E2E_PLANT_FAILURE="${plant}" bash "${REPO_ROOT}/scripts/e2e/exit_protocol.sh" --fast-offline >/dev/null 2>&1
  PRC=$?
  set -e
  if [ "${PRC}" -eq 1 ]; then
    ok "plant ${plant} caught (exit 1)"
  else
    fail "plant ${plant} not caught (exit ${PRC}, expected 1)"
  fi
done

# 6. Lint newest exit_protocol NDJSON log via real frob-e2e.
if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  NEWEST="$(find "${REPO_ROOT}/target/e2e-logs/exit_protocol" -maxdepth 1 -name '*.ndjson' 2>/dev/null | sort | tail -n 1 || true)"
  if [ -n "${NEWEST}" ] && "${REPO_ROOT}/target/debug/frob-e2e" lint "${NEWEST}" >/dev/null 2>&1; then
    ok "frob-e2e lint passed on exit_protocol log"
  else
    fail "frob-e2e lint failed on exit_protocol log"
  fi
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
