#!/usr/bin/env bash
# e2e: bead=RCB-02 milestone=M0 labels=m0,reality-check,owner-decision,delivery,submodular,alien-math,solid,wp-84 seed=0 timeout_s=300 needs=cpu plants=cycle-in-decision-dag,unapproved-e1-envelope
#
# Self-contained STD-E2E stage script for RCB-02 (Lever M2: Lengauer-Tarjan Dominator +
# Minoux CELF Owner-Decision Compiler + Top-9 Chokepoint ADR Packet + C14/Compute-Envelope Audit).
# Runs unit tests, executes live decision_packet.py over `.beads/beads.db`, verifies all 8
# undecided chokepoint ADR drafts + already-accepted ADR-NUM-refusal-8xx.md exist, validates
# fail-closed E0 enforcement in registries/compute_envelope.toml via envelope_test.sh and
# frob_envelope_run negative control, and verifies cyclic DAG & 500-Kitchen-decoy controls.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_02_decision_packet" "RCB-02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_02_decision_packet.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cycle-in-decision-dag"; then
  e2e_step "plant_cycle_in_decision_dag" "Plant a 2-node dependency cycle into decision_packet Kahn topological check (must fail)"
  cat > "${E2E_WORK_DIR}/plant_cycle.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "tools/oracle"))
import decision_packet as dp
try:
    dp.kahn_toposort(["A", "B"], [("A", "B"), ("B", "A")])
except dp.CycleError as exc:
    sys.exit(f"cycle-detected: {exc.cycle}")
PY
  e2e_cmd --name "verify_cycle-in-decision-dag" -- \
    python3 "${E2E_WORK_DIR}/plant_cycle.py" "${E2E_REPO_ROOT}"
  e2e_assert_eq "kahn_ok_cycle-in-decision-dag" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "unapproved-e1-envelope"; then
  e2e_step "plant_unapproved_e1_envelope" "Plant unapproved E1 envelope run against live compute_envelope.toml (must fail closed)"
  cat > "${E2E_WORK_DIR}/plant_e1.sh" <<'SH'
#!/bin/sh
set -eu
FROB_REPO_ROOT="$1"
export FROB_REPO_ROOT
. "${FROB_REPO_ROOT}/scripts/lib/envelope.sh"
FROB_ENVELOPE_LOG_FILE="$2"
export FROB_ENVELOPE_LOG_FILE
frob_envelope_run --class E1 --approval R1 -- true
SH
  chmod +x "${E2E_WORK_DIR}/plant_e1.sh"
  e2e_cmd --name "verify_unapproved-e1-envelope" -- \
    sh "${E2E_WORK_DIR}/plant_e1.sh" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/plant_e1.ndjson"
  e2e_assert_eq "envelope_ok_unapproved-e1-envelope" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

e2e_step "stage1_unit_tests" "Run RCB-02 unit and adversarial negative-control suite (test_decision_packet.py)"
e2e_cmd --name "unittest_decision_packet" -- \
  python3 "${E2E_REPO_ROOT}/tools/oracle/tests/test_decision_packet.py" -v
e2e_assert_eq "unittest_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_live_compiler" "Run decision_packet.py read-only against live .beads/beads.db"
e2e_cmd --name "live_decision_packet_json" -- \
  python3 "${E2E_REPO_ROOT}/tools/oracle/decision_packet.py" \
    --db "${E2E_REPO_ROOT}/.beads/beads.db" \
    --repo-root "${E2E_REPO_ROOT}" \
    --top-k 15 \
    --out-md "${E2E_WORK_DIR}/dossier_check.md" \
    --json
e2e_assert_eq "live_compiler_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_schema" "/schema" "frob.decision-packet/1"
e2e_assert_json "live_mode" "/compiler_mode" "exact-celf-dominator"
e2e_assert_json "live_envelope_ok" "/envelope_and_c14_audit/ok" "true"
e2e_assert_json "live_envelope_in_force" "/envelope_and_c14_audit/in_force" "E0"

LIVE_JSON="${E2E_LAST_STDOUT}"
ELAPSED_MS="$(e2e_get --file "${LIVE_JSON}" "/elapsed_ms")"
DEC_COUNT="$(e2e_get --file "${LIVE_JSON}" "/active_product_decisions")"
e2e_metric "decision_compiler_elapsed_ms" "${ELAPSED_MS}" "ms" "<=" "3000"
e2e_metric "active_product_decisions" "${DEC_COUNT}" "beads" ">=" "50"

e2e_step "stage3_chokepoint_adrs_and_envelope" "Verify all 9 chokepoint ADR files + fail-closed compute_envelope.toml"
for adr_rel in \
  "docs/adr/ADR-NUM-refusal-8xx.md" \
  "docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md" \
  "docs/adr/ADR-DEC-N13-09-open-marrow-1-quat-sign.md" \
  "docs/adr/ADR-DEC-N21c-35-open-spark-2-compute-envelope.md" \
  "docs/adr/ADR-DEC-N20a-49-exposure-window-boundary.md" \
  "docs/adr/ADR-DEC-N34-27-schema-named-formats-vs-records.md" \
  "docs/adr/ADR-DEC-N44-01-envelope-requests.md" \
  "docs/adr/ADR-DEC-N36-25-open-perf-2-comparators.md" \
  "docs/adr/ADR-DEC-N38b-35-open-gaunt-4-dev-oracle.md" \
  "docs/adr/OWNER_DECISION_PACKET_WP84.md"; do
  e2e_assert_file "exists_${adr_rel//\//_}" "${E2E_REPO_ROOT}/${adr_rel}"
done

# Negative control: requesting unapproved E1 row R1 against live compute_envelope.toml MUST refuse fail-closed.
cat > "${E2E_WORK_DIR}/check_fail_closed_r1.sh" <<'SH'
#!/bin/sh
set -eu
FROB_REPO_ROOT="$1"
export FROB_REPO_ROOT
. "${FROB_REPO_ROOT}/scripts/lib/envelope.sh"
FROB_ENVELOPE_LOG_FILE="$2"
export FROB_ENVELOPE_LOG_FILE
frob_envelope_run --class E1 --approval R1 -- true
SH
chmod +x "${E2E_WORK_DIR}/check_fail_closed_r1.sh"

e2e_cmd --name "fail_closed_e1_r1_refusal" --expect-exit "4" -- \
  sh "${E2E_WORK_DIR}/check_fail_closed_r1.sh" "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/r1_refusal.ndjson"
e2e_assert_eq "fail_closed_e1_r1_exit_4" "${E2E_LAST_EXIT}" "4"

e2e_cmd --name "envelope_shell_suite" -- \
  sh "${E2E_REPO_ROOT}/scripts/lib/tests/envelope_test.sh"
e2e_assert_eq "envelope_suite_exit_0" "${E2E_LAST_EXIT}" "0"

e2e_step "stage4_negative_controls_cycle_and_decoys" "Verify cyclic DAG abort (exit 2) and 500-Kitchen-decoy quarantine"
cat > "${E2E_WORK_DIR}/build_controls.py" <<'PY'
import sqlite3
import sys

def mk(path):
    c = sqlite3.connect(path)
    c.executescript(
        """
        CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, description TEXT);
        CREATE TABLE labels (issue_id TEXT, label TEXT);
        CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
        """
    )
    return c

c1 = mk(sys.argv[1])
c1.execute("INSERT INTO issues VALUES ('frob-c1', '[N37-31] Decision 1', 'open', 0, 'task', '')")
c1.execute("INSERT INTO issues VALUES ('frob-c2', '[N13-09] Decision 2', 'open', 0, 'task', '')")
c1.execute("INSERT INTO dependencies VALUES ('frob-c2', 'frob-c1', 'blocks')")
c1.execute("INSERT INTO dependencies VALUES ('frob-c1', 'frob-c2', 'blocks')")
c1.commit()
c1.close()

c2 = mk(sys.argv[2])
c2.execute("INSERT INTO issues VALUES ('frob-bd-044', '[BD-044] M0 exit', 'open', 0, 'task', '')")
c2.execute("INSERT INTO issues VALUES ('frob-n37-31', '[N37-31] decision: admit cap-std', 'open', 0, 'task', '')")
c2.execute("INSERT INTO labels VALUES ('frob-n37-31', 'owner-decision')")
c2.execute("INSERT INTO dependencies VALUES ('frob-bd-044', 'frob-n37-31', 'blocks')")
for k in range(1, 11):
    dk = f"frob-kdec-{k:03d}"
    c2.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '')", (dk, f"[KITCH-{k:03d}] Decision kitchen pasta {k}"))
    c2.execute("INSERT INTO labels VALUES (?, 'kitchen')", (dk,))
    c2.execute("INSERT INTO labels VALUES (?, 'owner-decision')", (dk,))
    for j in range(1, 51):
        lk = f"frob-kleaf-{k:03d}-{j:03d}"
        c2.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '')", (lk, f"Kitchen badas {k}-{j}"))
        c2.execute("INSERT INTO labels VALUES (?, 'kitchen')", (lk,))
        c2.execute("INSERT INTO dependencies VALUES (?, ?, 'blocks')", (lk, dk))
c2.commit()
c2.close()
PY

e2e_cmd --name "build_control_dbs" -- \
  python3 "${E2E_WORK_DIR}/build_controls.py" "${E2E_WORK_DIR}/cycle.db" "${E2E_WORK_DIR}/decoys.db"
e2e_assert_eq "build_control_dbs_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "cycle_negative_control" --expect-exit "2" -- \
  python3 "${E2E_REPO_ROOT}/tools/oracle/decision_packet.py" --db "${E2E_WORK_DIR}/cycle.db" --json
e2e_assert_eq "cycle_nc_exit_2" "${E2E_LAST_EXIT}" "2"
CYC_ERR="$(e2e_get --file "${E2E_LAST_STDERR}" "/error")"
e2e_assert_eq "cycle_nc_error" "${CYC_ERR}" "cycle-detected"

e2e_cmd --name "kitchen_decoy_negative_control" -- \
  python3 "${E2E_REPO_ROOT}/tools/oracle/decision_packet.py" --db "${E2E_WORK_DIR}/decoys.db" --top-k 5 --json
e2e_assert_eq "decoy_nc_exit_0" "${E2E_LAST_EXIT}" "0"
DECOY_OUT="${E2E_LAST_STDOUT}"
DECOY_K="$(e2e_get --file "${DECOY_OUT}" "/quarantined_kitchen_count")"
DECOY_TOP="$(e2e_get --file "${DECOY_OUT}" "/celf_batch/0/id")"
e2e_assert_num "decoy_kitchen_quarantined" "${DECOY_K}" ">=" "500"
e2e_assert_eq "decoy_top_is_n37_31" "${DECOY_TOP}" "frob-n37-31"
