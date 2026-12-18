#!/usr/bin/env bash
# Build-free self-test for NJL-02 (`scripts/e2e/verbs_registry.sh`, `scripts/e2e/verbs_lib.sh`,
# `fixtures/verbs/identities.toml`).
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

# 1. Verify scripts exist and have valid bash syntax.
for rel in scripts/e2e/verbs_lib.sh scripts/e2e/verbs_registry.sh scripts/e2e/verbs_wm.sh scripts/e2e/verbs_sim.sh scripts/e2e/verbs_one_name.sh scripts/e2e/rcb_05a_mcp_so2.sh; do
  if bash -n "${REPO_ROOT}/${rel}"; then
    ok "bash -n ${rel}"
  else
    fail "bash -n ${rel}"
  fi
done

# 1b. Regression check: no verbs_*.sh script may wipe lib.sh's _e2e_finish EXIT trap (`trap - EXIT`).
if grep -En '^[[:space:]]*trap[[:space:]]+-[[:space:]]+EXIT\b' "${REPO_ROOT}"/scripts/e2e/verbs_*.sh >/dev/null 2>&1; then
  fail "found bare 'trap - EXIT' in scripts/e2e/verbs_*.sh (clobbers _e2e_finish)"
else
  ok "no verbs_*.sh script clobbers _e2e_finish with bare 'trap - EXIT'"
fi

# 2. Verify header contract on scripts/e2e/verbs_registry.sh.
HDR="$(grep -m1 '^# e2e:' "${REPO_ROOT}/scripts/e2e/verbs_registry.sh" || true)"
for tok in "bead=NJL-02" "milestone=M0" "gates=GATE-TETHER-02" "plants=extra-tool,missing-cli,renamed-field"; do
  case "${HDR}" in
    *"${tok}"*) ok "header contains ${tok}" ;;
    *) fail "header missing ${tok}: ${HDR}" ;;
  esac
done

# 3. Verify --dry-run exits 77 cleanly without invoking cargo.
set +e
E2E_DRY_RUN=1 bash "${REPO_ROOT}/scripts/e2e/verbs_registry.sh" >/dev/null 2>&1
RC=$?
set -e
if [ "${RC}" -eq 77 ]; then
  ok "verbs_registry.sh --dry-run exited 77"
else
  fail "verbs_registry.sh --dry-run exited ${RC} (expected 77)"
fi

# 4. Verify all 3 planted negative controls fail closed (exit 1) and pass frob-e2e lint.
for plant in extra-tool missing-cli renamed-field; do
  set +e
  E2E_PLANT_FAILURE="${plant}" bash "${REPO_ROOT}/scripts/e2e/verbs_registry.sh" >/dev/null 2>&1
  PRC=$?
  set -e
  if [ "${PRC}" -eq 1 ]; then
    ok "plant ${plant} caught (exit ${PRC})"
  else
    fail "plant ${plant} was not caught (exit ${PRC}, expected 1)"
  fi
done

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  NEWEST_LOG="$(find "${REPO_ROOT}/target/e2e-logs/verbs_registry" -maxdepth 1 -name '*.ndjson' 2>/dev/null | sort | tail -n 1 || true)"
  if [ -n "${NEWEST_LOG}" ] && "${REPO_ROOT}/target/debug/frob-e2e" lint "${NEWEST_LOG}" >/dev/null 2>&1; then
    ok "frob-e2e lint passed on newest verbs_registry log"
  else
    fail "frob-e2e lint failed on newest verbs_registry log"
  fi
fi

# 5. Verify fixtures/verbs/identities.toml schema header and required keys.
if python3 - "${REPO_ROOT}/fixtures/verbs/identities.toml" <<'PY'
import sys, tomllib
from pathlib import Path
data = tomllib.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert data.get("schema") == "frob.verbs.identities/1"
for row in data.get("identity", []):
    for k in ("abbrev", "full", "kind", "source", "milestone"):
        assert isinstance(row.get(k), str) and row[k], f"missing {k}"
PY
then
  ok "fixtures/verbs/identities.toml schema valid"
else
  fail "fixtures/verbs/identities.toml schema invalid"
fi

# 6. Verify NJL-02 AC10 independence (zero frob_verbs references in src/verbs/*.rs or bin).
if python3 - "${REPO_ROOT}/crates/frob-conformance" <<'PY'
import sys
from pathlib import Path
root = Path(sys.argv[1])
targets = [
    root / "src/verbs/mod.rs",
    root / "src/verbs/expect.rs",
    root / "src/verbs/mcp_client.rs",
    root / "src/verbs/parity.rs",
    root / "src/verbs/coverage.rs",
    root / "src/verbs/snapshot.rs",
    root / "src/bin/frob-surface-diff.rs",
]
for p in targets:
    assert p.is_file(), f"missing {p}"
    code = "\n".join(l for l in p.read_text(encoding="utf-8").splitlines() if not l.lstrip().startswith("//"))
    assert "frob_verbs" not in code, f"{p} imports frob_verbs!"
PY
then
  ok "NJL-02 AC10 independence source scan clean"
else
  fail "NJL-02 AC10 independence source scan failed"
fi

printf 'SUMMARY: pass=%d fail=%d\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
