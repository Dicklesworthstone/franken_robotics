#!/usr/bin/env bash
# Build-free regression test for scripts/e2e/close_audit.sh and scripts/exit/close-audit.sh (N38b-03).
# Verifies:
#   1. Syntax check, E2E_DRY_RUN=1 (exit 77), exact N38b-03 header metadata, and frob-e2e list discovery.
#   2. Synthetic fixture tree builders (`clean`, `shared-reason`, `self-close`) generate valid JSONL
#      exports, receipts, and script headers.
#   3. `_extract_audit_line` parses real `close_audit:` output lines accurately.
#   4. Static E2E harness hygiene (valid `e2e_metric` comparators and `e2e_expect_caught` for both
#      planted defects under `GATE-GAUNT-01`).
#   5. Attached exit-review check script `scripts/exit/close-audit.sh` passes syntax check and
#      argument validation (missing/bad milestone exits 2).
#
# Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/../../.." && pwd -P)"
SCRIPT="${REPO_ROOT}/scripts/e2e/close_audit.sh"
EXIT_SCRIPT="${REPO_ROOT}/scripts/exit/close-audit.sh"
SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-close-audit-test-$$"
mkdir -p "${SCRATCH_BASE}"

pass_count=0
ok() {
  pass_count=$((pass_count + 1))
  printf 'PASS: %s\n' "$1"
}
fail() {
  printf 'FAIL: %s\n' "$1" >&2
  exit 1
}

# 1. Syntax & dry-run
bash -n "${SCRIPT}" || fail "bash -n close_audit.sh"
bash -n "${EXIT_SCRIPT}" || fail "bash -n scripts/exit/close-audit.sh"
ok "syntax checks pass for e2e and exit scripts"

set +e
E2E_DRY_RUN=1 FROB_E2E_TOOL="${REPO_ROOT}/target/debug/frob-e2e" "${SCRIPT}" >"${SCRATCH_BASE}/dry_run.out" 2>&1
dry_exit=$?
set -e
[ "${dry_exit}" -eq 77 ] || fail "expected dry-run exit 77, got ${dry_exit}"
grep -F "[dry-run] close_audit.sh" "${SCRATCH_BASE}/dry_run.out" >/dev/null || fail "missing dry-run banner"
ok "E2E_DRY_RUN=1 exits 77"

# 2. Header metadata & frob-e2e discovery
header_line="$(sed -n '2p' "${SCRIPT}")"
for tok in "bead=N38b-03" "milestone=M0" "labels=gauntlet,delivery" "gates=GATE-GAUNT-01" "plants=shared-reason,self-close"; do
  case "${header_line}" in
    *"${tok}"*) ;;
    *) fail "header missing ${tok}: ${header_line}" ;;
  esac
done
ok "header metadata matches N38b-03 contract"

if [ -x "${REPO_ROOT}/target/debug/frob-e2e" ]; then
  list_out="$("${REPO_ROOT}/target/debug/frob-e2e" list --scripts-dir "${REPO_ROOT}/scripts/e2e" --bead N38b-03)"
  printf '%s\n' "${list_out}" | grep -F "scripts/e2e/close_audit.sh" >/dev/null || fail "frob-e2e list did not find close_audit.sh"
  ok "frob-e2e list discovers close_audit.sh under N38b-03"
fi

# 3. Source helpers and verify all 3 synthetic fixture trees
# shellcheck source=scripts/e2e/close_audit.sh
source "${SCRIPT}"
export E2E_REPO_ROOT="${REPO_ROOT}"
export E2E_WORK_DIR="${SCRATCH_BASE}/work"
mkdir -p "${E2E_WORK_DIR}"

for mode in clean shared-reason self-close; do
  ftree="$(_make_fixture_tree "${mode}")"
  [ -f "${ftree}/issues.jsonl" ] || fail "missing issues.jsonl for ${mode}"
  python3 -B - "${ftree}/issues.jsonl" <<'PY'
import json, pathlib, sys
lines = [l for l in pathlib.Path(sys.argv[1]).read_text(encoding="utf-8").splitlines() if l.strip()]
assert lines, "empty issues.jsonl"
for ln in lines:
    obj = json.loads(ln)
    for k in ("id", "status", "close_reason", "closed_at"):
        assert k in obj, f"missing required field {k}"
PY
  ok "fixture builder (${mode}) produces valid JSONL and artifacts"
done

# 4. Metric extractor check
printf 'running 1 test\nclose_audit: ok=false checked=3 failing=2 untyped=0 foreign_test=0 no_output=0 self_closed=1 shared_reason=2 shared_output=0 burst=1 report=/tmp/r.json shared_beads=BD-SYN-SR-1,BD-SYN-SR-2 self_closed_beads=BD-SYN-SELF\ntest audit ... FAILED\n' > "${SCRATCH_BASE}/audit.log"
read -r a_ok a_chk a_fail a_un a_ft a_no a_sc a_sr a_so a_bu a_rep a_shb a_scb < <(_extract_audit_line "${SCRATCH_BASE}/audit.log")
[ "${a_ok}" = "false" ] && [ "${a_chk}" = "3" ] && [ "${a_fail}" = "2" ] && [ "${a_un}" = "0" ] \
  && [ "${a_ft}" = "0" ] && [ "${a_no}" = "0" ] && [ "${a_sc}" = "1" ] && [ "${a_sr}" = "2" ] \
  && [ "${a_so}" = "0" ] && [ "${a_bu}" = "1" ] && [ "${a_rep}" = "/tmp/r.json" ] \
  && [ "${a_shb}" = "BD-SYN-SR-1,BD-SYN-SR-2" ] && [ "${a_scb}" = "BD-SYN-SELF" ] \
  || fail "_extract_audit_line mismatch: ${a_ok} ${a_chk} ${a_fail} ${a_un} ${a_ft} ${a_no} ${a_sc} ${a_sr} ${a_so} ${a_bu} ${a_rep} ${a_shb} ${a_scb}"
ok "_extract_audit_line parses close_audit output accurately"

# 5. Static E2E harness hygiene
if grep -E 'e2e_metric[[:space:]].*--eq' "${SCRIPT}" >/dev/null; then
  fail "close_audit.sh uses invalid --eq flag with e2e_metric"
fi
grep -F 'e2e_expect_caught "shared-reason" --gate "GATE-GAUNT-01"' "${SCRIPT}" >/dev/null || fail "missing shared-reason e2e_expect_caught"
grep -F 'e2e_expect_caught "self-close" --gate "GATE-GAUNT-01"' "${SCRIPT}" >/dev/null || fail "missing self-close e2e_expect_caught"
ok "e2e_metric comparators and GATE-GAUNT-01 e2e_expect_caught plants verified"

# 6. Attached exit-review check script argument validation & non-libtest dispatch
set +e
bash "${EXIT_SCRIPT}" >/dev/null 2>&1
rc_empty=$?
bash "${EXIT_SCRIPT}" M9 >/dev/null 2>&1
rc_bad_ms=$?
bash "${EXIT_SCRIPT}" M0 --root >/dev/null 2>&1
rc_missing_root=$?
bash "${EXIT_SCRIPT}" --help >"${SCRATCH_BASE}/help.out" 2>&1
rc_help=$?
set -e
[ "${rc_empty}" -eq 2 ] || fail "scripts/exit/close-audit.sh with no args should exit 2, got ${rc_empty}"
[ "${rc_bad_ms}" -eq 2 ] || fail "scripts/exit/close-audit.sh with M9 should exit 2, got ${rc_bad_ms}"
[ "${rc_missing_root}" -eq 2 ] || fail "scripts/exit/close-audit.sh with dangling --root should exit 2, got ${rc_missing_root}"
[ "${rc_help}" -eq 0 ] || fail "scripts/exit/close-audit.sh --help should exit 0, got ${rc_help}"
if grep -E 'exec[[:space:]]+cargo[[:space:]]+test' "${EXIT_SCRIPT}" >/dev/null; then
  fail "scripts/exit/close-audit.sh must invoke --example close_audit, not cargo test (libtest framing breaks JSON)"
fi
grep -F -- '--example close_audit' "${EXIT_SCRIPT}" >/dev/null || fail "scripts/exit/close-audit.sh missing --example close_audit dispatch"
FAKE_BIN="${SCRATCH_BASE}/fake_close_audit"
cat > "${FAKE_BIN}" <<'SH'
#!/usr/bin/env bash
printf '{"blocks":[],"check":"close-audit","milestone":"%s","report_path":"target/gauntlet/close_audit.json","section":"ok","warnings":[]}\n' "$1"
SH
chmod +x "${FAKE_BIN}"
fake_json="$(FROB_CLOSE_AUDIT_BIN="${FAKE_BIN}" bash "${EXIT_SCRIPT}" M0 --root "${SCRATCH_BASE}" --json)"
python3 -B -c 'import json, sys; d = json.loads(sys.argv[1]); assert d["check"] == "close-audit" and d["milestone"] == "M0" and d["blocks"] == []' "${fake_json}" \
  || fail "FROB_CLOSE_AUDIT_BIN dispatch did not yield clean JSON: ${fake_json}"
ok "scripts/exit/close-audit.sh validates arguments and dispatches cleanly without cargo test framing"

printf 'ALL %d CHECKS PASSED\n' "${pass_count}"
