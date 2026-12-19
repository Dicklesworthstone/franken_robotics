#!/usr/bin/env bash
# Build-free self-test for scripts/e2e/ka_controls_part0_8.sh (N00-33).
# Exercises --dry-run, pure helpers (obligation list, product-binary discovery,
# four tolerance computations, plant feature mapping), and live registry invariants
# without invoking Cargo or mutating the repository. Never deletes files or directories.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/../../.." && pwd -P)"
TARGET="${REPO_ROOT}/scripts/e2e/ka_controls_part0_8.sh"

PASS=0
FAIL=0

pass() {
  PASS=$((PASS + 1))
  printf 'PASS: %s\n' "$1"
}

fail() {
  FAIL=$((FAIL + 1))
  printf 'FAIL: %s\n' "$1" >&2
}

has_substr() {
  case "$1" in
    *"$2"*) return 0 ;;
    *) return 1 ;;
  esac
}

SCRATCH_BASE="${BIG_SCRATCH:-${TMPDIR:-/tmp}}"
SCRATCH="${SCRATCH_BASE}/frob-ka-controls-part0-8-selftest-$$"
mkdir -p "${SCRATCH}"

# 1. Script exists and is executable.
if [ -x "${TARGET}" ]; then
  pass "ka_controls_part0_8.sh is executable"
else
  fail "ka_controls_part0_8.sh is missing or not executable"
fi

# 2. Header metadata names N00-33, GATE-GAUNT-01, GATE-GAUNT-02, and all 7 plants.
_hdr="$(sed -n '2p' "${TARGET}")"
if has_substr "${_hdr}" "bead=N00-33" \
  && has_substr "${_hdr}" "gates=GATE-GAUNT-01,GATE-GAUNT-02" \
  && has_substr "${_hdr}" "plants=nc-0665,nc-0666,nc-0667,nc-0668,nc-0669,nc-0670,nc-0671"; then
  pass "STD-E2E header declares bead, gates, and all 7 plants"
else
  fail "unexpected STD-E2E header: ${_hdr}"
fi

# 3. --dry-run exits 77 and prints all 5 planned steps.
_dry_rc=0
_dry_out="$(E2E_LOGS_ROOT="${SCRATCH}/logs" E2E_SCRATCH_ROOT="${SCRATCH}/scratch" \
  bash "${TARGET}" --dry-run 2>&1)" || _dry_rc=$?
if [ "${_dry_rc}" -eq 77 ] \
  && has_substr "${_dry_out}" "clean g1_known_answers on 11 rows" \
  && has_substr "${_dry_out}" "nc-0665..nc-0671" \
  && has_substr "${_dry_out}" "cargo tree -e features"; then
  pass "--dry-run exits 77 and describes planned steps"
else
  fail "--dry-run rc=${_dry_rc}, out=${_dry_out}"
fi

# 4. Source pure helpers under FROB_E2E_LIB_ONLY=1.
FROB_E2E_LIB_ONLY=1
# shellcheck source=scripts/e2e/ka_controls_part0_8.sh
source "${TARGET}"

# 5. Obligation list helper finds exact 7 North-Star rows owed by N00p1-13 at M1 and 0 in KA-001..KA-016.
_oblig_tsv="${SCRATCH}/oblig.tsv"
_emit_unit_obligations_tsv "${REPO_ROOT}" > "${_oblig_tsv}"
_owed_rows="$(cut -f1 "${_oblig_tsv}" | tr '\n' ',' | sed 's/,$//')"
if [ "${_owed_rows}" = "KA-019,KA-020,KA-021,KA-023,KA-024,KA-025,KA-026" ]; then
  pass "_emit_unit_obligations_tsv lists exact 7 North-Star rows (0 in KA-001..KA-016)"
else
  fail "_emit_unit_obligations_tsv returned '${_owed_rows}'"
fi
_bad_owner="$(awk -F "$(printf '\t')" '$2 != "N00p1-13" || $3 != "M1" { print $1 ":" $2 ":" $3 }' "${_oblig_tsv}")"
if [ -z "${_bad_owner}" ]; then
  pass "every owed North-Star row names N00p1-13 and M1"
else
  fail "unexpected owing/milestone on owed rows: ${_bad_owner}"
fi

# 6. Product-binary package discovery finds frob-cert (frob-verify) and frob-cli (frob).
_pkgs="$(_discover_product_binary_packages "${REPO_ROOT}" | tr '\n' ',' | sed 's/,$//')"
if has_substr "${_pkgs}" "frob-cert" && has_substr "${_pkgs}" "frob-cli"; then
  pass "_discover_product_binary_packages finds product binary crates (${_pkgs})"
else
  fail "_discover_product_binary_packages returned '${_pkgs}'"
fi

# 7. Four tolerance metric helper produces 4 valid rows with errors strictly inside bounds.
_tol_tsv="${SCRATCH}/tol.tsv"
_emit_four_tolerance_metrics_tsv > "${_tol_tsv}"
_tol_rows="$(cut -f1 "${_tol_tsv}" | tr '\n' ',' | sed 's/,$//')"
if [ "${_tol_rows}" = "KA-001,KA-003,KA-004,KA-006" ]; then
  pass "_emit_four_tolerance_metrics_tsv emits KA-001, KA-003, KA-004, KA-006"
else
  fail "_emit_four_tolerance_metrics_tsv returned '${_tol_rows}'"
fi
if python3 -B - "${_tol_tsv}" <<'PY'
import sys
rows = [line.rstrip("\n").split("\t") for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
assert len(rows) == 4, f"expected 4 rows, got {len(rows)}"
for row_id, tag, obs, unit, lim, oracle in rows:
    assert float(obs) <= float(lim), f"{row_id} ({oracle}): obs={obs} > limit={lim}"
ka6 = [r for r in rows if r[0] == "KA-006"][0]
assert ka6[5] == "central-diff-h1e-2", f"expected central-diff-h1e-2, got {ka6[5]}"
assert float(ka6[2]) < 1e-14, f"KA-006 h=1e-2 rel_err should be ~6.9e-16, got {ka6[2]}"
PY
then
  pass "all 4 tolerance metrics satisfy obs_err <= limit numerically (KA-006 h=1e-2 < 1e-14 << 1e-12)"
else
  fail "numeric tolerance check failed on _emit_four_tolerance_metrics_tsv"
fi

# 8. Plant feature mapping covers nc-0665..nc-0671 and rejects unknown features.
_map_ok=1
for _pair in nc-0665:KA-009 nc-0666:KA-010 nc-0667:KA-011 nc-0668:KA-012 nc-0669:KA-013 nc-0670:KA-015 nc-0671:KA-016; do
  _f="${_pair%%:*}"
  _want="${_pair##*:}"
  _got="$(_plant_feature_to_ka "${_f}" || true)"
  if [ "${_got}" != "${_want}" ]; then
    _map_ok=0
  fi
done
if _plant_feature_to_ka "nc-9999" >/dev/null 2>&1; then
  _map_ok=0
fi
if [ "${_map_ok}" -eq 1 ]; then
  pass "_plant_feature_to_ka maps nc-0665..nc-0671 accurately and rejects unknown features"
else
  fail "_plant_feature_to_ka mapping check failed"
fi

# 9. Full behavioral replay + real frob-e2e lint (proving GATE-GAUNT-01 & GATE-GAUNT-02 both
# record 7 caught negative-control assertions and pass frob-e2e lint with 0 findings).
FROB_E2E_BIN=""
for _cand in \
  "${FROB_E2E_TOOL:-}" \
  "${E2E_BIN:-}" \
  "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
  "${REPO_ROOT}/target/debug/frob-e2e"; do
  if [ -n "${_cand}" ] && [ -x "${_cand}" ]; then
    FROB_E2E_BIN="${_cand}"
    break
  fi
done

STUB_BIN="${SCRATCH}/stub-bin"
mkdir -p "${STUB_BIN}"
cat > "${STUB_BIN}/cargo" <<'STUBEOF'
#!/usr/bin/env bash
set -euo pipefail
args="$*"
if [[ "${args}" == *"--test g1_known_answers"* ]]; then
  ka_id="${@: -1}"
  if [ -n "${FROB_GAUNTLET_RECEIPTS_DIR:-}" ]; then
    mkdir -p "${FROB_GAUNTLET_RECEIPTS_DIR}"
    printf '{"schema":"frob.gauntlet.receipt/1","tier":"G1","filter":"%s","passed":1,"failed":0}\n' "${ka_id}" \
      > "${FROB_GAUNTLET_RECEIPTS_DIR}/receipt-${ka_id}-$$.json"
  fi
  printf 'entry ka:%s@host [host]: pass\ntest result: ok. 1 passed; 0 failed\n' "${ka_id}"
  exit 0
fi
if [[ "${args}" == *"--test ka_controls_part0_8"* ]]; then
  printf 'test result: ok. 1 passed; 0 failed\n'
  exit 0
fi
if [[ "${args}" == *"tree"* ]]; then
  printf 'frob-cli v0.1.0\n├── frob-verbs v0.1.0\n└── frob-core v0.1.0\n'
  exit 0
fi
printf 'unexpected stub cargo args: %s\n' "${args}" >&2
exit 2
STUBEOF
chmod +x "${STUB_BIN}/cargo"

if [ -n "${FROB_E2E_BIN}" ]; then
  _rep_rc=0
  PATH="${STUB_BIN}:${PATH}" \
    FROB_E2E_TOOL="${FROB_E2E_BIN}" \
    E2E_LOGS_ROOT="${SCRATCH}/replay-logs" \
    E2E_SCRATCH_ROOT="${SCRATCH}/replay-scratch" \
    FROB_GAUNTLET_RECEIPTS_DIR="${SCRATCH}/replay-receipts" \
    /bin/bash "${TARGET}" > "${SCRATCH}/replay.out" 2> "${SCRATCH}/replay.err" || _rep_rc=$?
  if [ "${_rep_rc}" -eq 0 ]; then
    pass "full behavioral replay of ka_controls_part0_8.sh exits 0"
  else
    fail "full behavioral replay exited ${_rep_rc}: $(tail -n 10 "${SCRATCH}/replay.err")"
  fi

  _rep_ndjson="$(find "${SCRATCH}/replay-logs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
  if [ -n "${_rep_ndjson}" ] && [ -f "${_rep_ndjson}" ]; then
    _lint_rc=0
    "${FROB_E2E_BIN}" lint "${_rep_ndjson}" > "${SCRATCH}/replay_lint.out" 2>&1 || _lint_rc=$?
    if [ "${_lint_rc}" -eq 0 ]; then
      pass "real frob-e2e lint passes with 0 findings on ka_controls_part0_8 replay"
    else
      fail "frob-e2e lint failed (rc=${_lint_rc}): $(cat "${SCRATCH}/replay_lint.out")"
    fi

    if python3 -B - "${_rep_ndjson}" <<'PY'
import json, sys
events = [json.loads(line) for line in open(sys.argv[1], encoding="utf-8") if line.strip()]
summaries = [e for e in events if e.get("event") == "summary"]
assert len(summaries) == 1, f"expected 1 summary event, got {len(summaries)}"
s = summaries[0]
assert s.get("asserts_failed", 1) == 0, f"unexpected failed asserts: {s}"
assert s.get("gates_claimable") is True, f"gates_claimable must be True: {s}"
assert s.get("controls_caught", 0) >= 14, f"expected >=14 caught controls (7 per gate), got {s}"
ncs = [
    e for e in events
    if e.get("event") == "assert"
    and e.get("kind") == "negative-control"
    and e.get("status") == "pass"
    and e.get("caught") is True
]
for gid in ("GATE-GAUNT-01", "GATE-GAUNT-02"):
    per_gate = [e for e in ncs if e.get("gate") == gid]
    assert len(per_gate) == 7, f"{gid}: expected 7 caught negative-control asserts, got {len(per_gate)}"
PY
    then
      pass "summary records gates_claimable=true and 7 caught negative-controls on each of GATE-GAUNT-01 and GATE-GAUNT-02"
    else
      fail "summary gate control counts failed verification"
    fi
  else
    fail "missing replay NDJSON log"
  fi
fi

printf 'Summary: %d passed, %d failed\n' "${PASS}" "${FAIL}"
[ "${FAIL}" -eq 0 ]
