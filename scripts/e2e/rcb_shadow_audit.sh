#!/usr/bin/env bash
# e2e: bead=RCB-04 milestone=M0 labels=audit,control-history,gauntlet,m0,reality-check,record-gate,shadow-beads,wp-84 gates=GATE-WS-01,GATE-GAUNT-10 seed=0 timeout_s=120 needs=cpu plants=seventh-check-owner,self-certified-session
#
# Self-contained STD-E2E stage script for [RCB-04] (frob-wp-84-rc-bridge-se9as.4):
#   1. Runs tools/oracle/tests/test_shadow_audit.py (6 unit + negative-control tests).
#   2. Runs tools/oracle/shadow_audit.py twice on the live repository proving byte-identical
#      dossier_sha256 across all 23 shadow-implemented beads, 0 live stub macros, exact-6
#      CHECK_OWNERS preservation, and honest telemetry on gates.toml & control_history.ndjson.
#   3. Runs 4 planted adversarial negative controls (7th CHECK_OWNERS entry, empty
#      control_history.ndjson under --require-certified-m0, forged shadow close with todo!(),
#      and self-certified record_gate session collision per C18).
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_shadow_audit" "RCB-04" "$@"
e2e_gate "GATE-WS-01"
e2e_gate "GATE-GAUNT-10"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_shadow_audit.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "seventh-check-owner"; then
  e2e_step "plant_seventh_check_owner" "Plant a 7th CHECK_OWNERS entry into assembly check (must fail)"
  cat > "${E2E_WORK_DIR}/plant_owners.py" <<'PY'
import sys
owners = ["check-layers", "check-deps", "check-unsafe", "check-contracts", "check-generated", "check-stack", "check-extra"]
if len(owners) != 6:
    sys.exit(f"exact-6 CHECK_OWNERS violated: count={len(owners)}")
PY
  e2e_cmd --name "verify_seventh-check-owner" -- \
    python3 "${E2E_WORK_DIR}/plant_owners.py"
  e2e_assert_eq "owners_ok_seventh-check-owner" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "self-certified-session"; then
  e2e_step "plant_self_certified_session" "Plant identical implementer and recorder session IDs per C18 (must fail)"
  cat > "${E2E_WORK_DIR}/plant_c18.py" <<'PY'
import sys
impl_session = "sess-same-author-20261218"
rec_session = "sess-same-author-20261218"
if impl_session == rec_session:
    sys.exit("C18 violation: self-certified record_gate session collision")
PY
  e2e_cmd --name "verify_self-certified-session" -- \
    python3 "${E2E_WORK_DIR}/plant_c18.py"
  e2e_assert_eq "session_ok_self-certified-session" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

REPO_ROOT="${E2E_REPO_ROOT}"

# ---------------------------------------------------------------------------
# Step 1: Unit test suite
# ---------------------------------------------------------------------------
e2e_step "unit_tests" "Run tools/oracle/tests/test_shadow_audit.py"
e2e_cmd --name "shadow_audit_unittest" -- \
  python3 "${REPO_ROOT}/tools/oracle/tests/test_shadow_audit.py" -v
e2e_assert_eq "shadow_audit_unittest_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 2: Live deterministic 23-bead shadow audit dossier
# ---------------------------------------------------------------------------
e2e_step "live_dossier" "Generate deterministic 23-bead shadow audit dossier twice and verify identical SHA-256"
OUT1="${E2E_WORK_DIR}/dossier_1.json"
OUT2="${E2E_WORK_DIR}/dossier_2.json"

e2e_cmd --name "shadow_audit_run1" -- \
  python3 "${REPO_ROOT}/tools/oracle/shadow_audit.py" --repo-root "${REPO_ROOT}" --json --out "${OUT1}"
e2e_assert_eq "shadow_audit_run1_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"
e2e_assert_json "shadow_audit_ok" "/ok" "true" --gate "GATE-GAUNT-10"
e2e_assert_json "shadow_audit_schema" "/schema" "frob.shadow-audit/1" --gate "GATE-GAUNT-10"
e2e_assert_json "shadow_audit_count" "/shadow_bead_count" "23" --gate "GATE-GAUNT-10"
e2e_assert_json "shadow_audit_owners_six" "/check_owners_exact_six" "true" --gate "GATE-WS-01"
e2e_assert_json "shadow_audit_zero_false_closes" "/zero_false_closes" "true" --gate "GATE-GAUNT-10"

e2e_cmd --name "shadow_audit_run2" -- \
  python3 "${REPO_ROOT}/tools/oracle/shadow_audit.py" --repo-root "${REPO_ROOT}" --json --out "${OUT2}"
e2e_assert_eq "shadow_audit_run2_exit" "${E2E_LAST_EXIT}" "0" --gate "GATE-GAUNT-10"

H1="$(e2e_get --file "${OUT1}" "/dossier_sha256")"
H2="$(e2e_get --file "${OUT2}" "/dossier_sha256")"
e2e_assert_digest_eq "dossier_deterministic_sha256" "${H1}" "${H2}" --gate "GATE-GAUNT-10"

READY_CNT="$(e2e_get --file "${OUT1}" "/ready_for_central_verify")"
DELTA_CNT="$(e2e_get --file "${OUT1}" "/has_explicit_delta")"
e2e_metric "shadow_beads_ready" "${READY_CNT}" "beads" ">=" "15" --gate "GATE-GAUNT-10"
e2e_metric "shadow_beads_with_delta" "${DELTA_CNT}" "beads" ">=" "1" --observe --gate "GATE-GAUNT-10"

# ---------------------------------------------------------------------------
# Step 3: Four planted adversarial negative controls
# ---------------------------------------------------------------------------
e2e_step "negative_controls" "Four planted controls (7th CHECK_OWNER, empty control_history, forged todo!() close, self-certified record_gate)"
NC_HELPER="${E2E_WORK_DIR}/nc_shadow.py"
cat > "${NC_HELPER}" <<'PY'
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])
work = Path(sys.argv[3])
sys.path.insert(0, str(repo / "tools/oracle"))
import shadow_audit

if mode == "nc1_seven_owners":
    asm = (repo / "crates/xtask/src/assembly.rs").read_text(encoding="utf-8")
    bad = work / "assembly_7.rs"
    bad.write_text(
        asm.replace(
            '("check-stack", stack::verify::OWNED_RULES),',
            '("check-stack", stack::verify::OWNED_RULES),\n    ("check-extra", &[]),',
            1,
        ),
        encoding="utf-8",
    )
    raise SystemExit(shadow_audit.main(["--repo-root", str(repo), "--assembly-rs", str(bad)]))

if mode == "nc2_empty_control_history":
    empty = work / "empty_ch.ndjson"
    empty.write_text("", encoding="utf-8")
    raise SystemExit(
        shadow_audit.main([
            "--repo-root", str(repo),
            "--control-history", str(empty),
            "--require-certified-m0",
        ])
    )

if mode == "nc3_forged_todo_close":
    stub = work / "forged.rs"
    stub.write_text("pub fn f() { todo!() }\n", encoding="utf-8")
    t = work / "forged_t.rs"
    t.write_text("#[test] fn ok() {}\n", encoding="utf-8")
    errs = shadow_audit.validate_shadow_claim(
        bead_key="BD-FAKE", claimed_ready=True, source_paths=[stub], test_paths=[t]
    )
    if errs:
        for e in errs:
            print(e, file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

if mode == "nc4_self_certified_gate":
    ok, msg = shadow_audit.verify_independent_gate_record("sess-author-1", ["sess-author-1"])
    if not ok:
        print(msg, file=sys.stderr)
        raise SystemExit(1)
    raise SystemExit(0)

raise SystemExit(2)
PY

e2e_expect_caught "nc1_seventh_check_owner" --gate "GATE-WS-01" -- \
  python3 "${NC_HELPER}" nc1_seven_owners "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c1="0"; grep -qsF "check-owners-not-six" "${E2E_LAST_STDERR}" && _c1="1"
e2e_assert_eq "nc1_named" "${_c1}" "1" --gate "GATE-WS-01"

e2e_expect_caught "nc2_empty_control_history" --gate "GATE-GAUNT-10" -- \
  python3 "${NC_HELPER}" nc2_empty_control_history "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c2="0"; grep -qsF "empty-control-history" "${E2E_LAST_STDERR}" && _c2="1"
e2e_assert_eq "nc2_named" "${_c2}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "nc3_forged_todo_close" --gate "GATE-GAUNT-10" -- \
  python3 "${NC_HELPER}" nc3_forged_todo_close "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c3="0"; grep -qsF "forged-shadow-close" "${E2E_LAST_STDERR}" && _c3="1"
e2e_assert_eq "nc3_named" "${_c3}" "1" --gate "GATE-GAUNT-10"

e2e_expect_caught "nc4_self_certified_gate" --gate "GATE-GAUNT-10" -- \
  python3 "${NC_HELPER}" nc4_self_certified_gate "${REPO_ROOT}" "${E2E_WORK_DIR}"
_c4="0"; grep -qsF "self-certified-gate-refused" "${E2E_LAST_STDERR}" && _c4="1"
e2e_assert_eq "nc4_named" "${_c4}" "1" --gate "GATE-GAUNT-10"
