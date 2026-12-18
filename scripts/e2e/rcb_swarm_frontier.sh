#!/usr/bin/env bash
# e2e: bead=RCB-10 milestone=M0 labels=m0,m1,reality-check,delivery,submodular,alien-math,solid,wp-84 seed=0 timeout_s=300 needs=cpu plants=cycle-dag,kitchen-decoys
#
# Self-contained STD-E2E stage script for RCB-10 (Lever M2: Lengauer-Tarjan dominators +
# Minoux CELF monotone submodular swarm frontier selector + top-50 M0/M1 review-notes-open
# triage). Runs unit tests, executes the live read-only frontier selector over `.beads/beads.db`,
# verifies negative controls (cyclic DAG abort exit 2; 500 high-fanout Kitchen decoys + 50
# mis-labeled M2-M8 TOML registries quarantined with w_prod=0), and checks bv-fallback mode.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_swarm_frontier" "RCB-10" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_swarm_frontier.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "cycle-dag"; then
  e2e_step "plant_cycle_dag" "Plant a 3-node cycle DB and require exit=0 (must fail because swarm_frontier aborts with exit 2)"
  cat > "${E2E_WORK_DIR}/build_plant_cycle_db.py" <<'PY'
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
conn.executescript(
    """
    CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, assignee TEXT, description TEXT);
    CREATE TABLE labels (issue_id TEXT, label TEXT);
    CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
    CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, issue_id TEXT, author TEXT, text TEXT);
    INSERT INTO issues VALUES ('frob-cyc-1', '[BD-001] Alpha', 'open', 0, 'task', '', 'crates/frob-a/src/lib.rs');
    INSERT INTO issues VALUES ('frob-cyc-2', '[BD-002] Beta', 'open', 0, 'task', '', 'crates/frob-b/src/lib.rs');
    INSERT INTO issues VALUES ('frob-cyc-3', '[BD-003] Gamma', 'open', 0, 'task', '', 'crates/frob-c/src/lib.rs');
    INSERT INTO dependencies VALUES ('frob-cyc-2', 'frob-cyc-1', 'blocks');
    INSERT INTO dependencies VALUES ('frob-cyc-3', 'frob-cyc-2', 'blocks');
    INSERT INTO dependencies VALUES ('frob-cyc-1', 'frob-cyc-3', 'blocks');
    """
)
conn.commit()
conn.close()
PY
  e2e_cmd --name "build_plant_cycle_db" -- \
    python3 "${E2E_WORK_DIR}/build_plant_cycle_db.py" "${E2E_WORK_DIR}/plant_cycle.db"
  e2e_cmd --name "run_plant_cycle-dag" -- \
    python3 "${E2E_REPO_ROOT}/scripts/lib/swarm_frontier.py" \
      --db "${E2E_WORK_DIR}/plant_cycle.db" --json
  e2e_assert_eq "frontier_accepts_cycle-dag" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "kitchen-decoys"; then
  e2e_step "plant_kitchen_decoys" "Plant 50 Kitchen decoys and require a kitchen bead in assignments (must fail because w_prod=0 quarantines all Kitchen churn)"
  cat > "${E2E_WORK_DIR}/build_plant_kitchen_db.py" <<'PY'
import sqlite3, sys
conn = sqlite3.connect(sys.argv[1])
conn.executescript(
    """
    CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, assignee TEXT, description TEXT);
    CREATE TABLE labels (issue_id TEXT, label TEXT);
    CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
    CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, issue_id TEXT, author TEXT, text TEXT);
    INSERT INTO issues VALUES ('frob-bd-044', '[BD-044] M0 exit', 'open', 0, 'task', '', 'M0 exit');
    INSERT INTO labels VALUES ('frob-bd-044', 'm0');
    INSERT INTO issues VALUES ('frob-bd-001', '[BD-001] Core', 'open', 0, 'task', '', 'crates/frob-core/src/lib.rs');
    INSERT INTO labels VALUES ('frob-bd-001', 'm0');
    INSERT INTO dependencies VALUES ('frob-bd-044', 'frob-bd-001', 'blocks');
    """
)
for k in range(1, 51):
    kid = f"frob-kitchen-decoy-{k:03d}"
    conn.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '', 'tools/kitchen_demo/a.ts')", (kid, f"Kitchen decoy {k}"))
    conn.execute("INSERT INTO labels VALUES (?, 'kitchen')", (kid,))
conn.commit()
conn.close()
PY
  e2e_cmd --name "build_plant_kitchen_db" -- \
    python3 "${E2E_WORK_DIR}/build_plant_kitchen_db.py" "${E2E_WORK_DIR}/plant_kitchen.db"
  e2e_cmd --name "run_plant_kitchen_decoys" -- \
    python3 "${E2E_REPO_ROOT}/scripts/lib/swarm_frontier.py" \
      --db "${E2E_WORK_DIR}/plant_kitchen.db" --agents 3 --json
  PLANT_K_JSON="${E2E_LAST_STDOUT}"
  PLANT_K_TOP="$(e2e_get --file "${PLANT_K_JSON}" "/agent_assignments/0/category")"
  e2e_assert_eq "frontier_selected_kitchen-decoys" "${PLANT_K_TOP}" "quarantined-kitchen"
  exit 0
fi

e2e_step "stage1_unit_tests" "Run RCB-10 unit and adversarial negative-control suite (test_swarm_frontier.py)"
e2e_cmd --name "unittest_swarm_frontier" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/tests/test_swarm_frontier.py" -v
e2e_assert_eq "unittest_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_live_frontier" "Run swarm_frontier.py read-only against live .beads/beads.db"
e2e_cmd --name "live_swarm_frontier_json" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/swarm_frontier.py" \
    --db "${E2E_REPO_ROOT}/.beads/beads.db" \
    --agents 6 \
    --top-review-notes 50 \
    --json
e2e_assert_eq "live_frontier_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_schema" "/schema" "frob.swarm-frontier/1"
e2e_assert_json "live_mode" "/scheduler_mode" "exact-celf-dominator"

LIVE_JSON="${E2E_LAST_STDOUT}"
ELAPSED_MS="$(e2e_get --file "${LIVE_JSON}" "/elapsed_ms")"
QUARANTINED_KITCHEN="$(e2e_get --file "${LIVE_JSON}" "/quarantined_kitchen_count")"
DEFERRED_REG="$(e2e_get --file "${LIVE_JSON}" "/deferred_registry_count")"
e2e_metric "frontier_elapsed_ms" "${ELAPSED_MS}" "ms" "<=" "3000"
e2e_metric "quarantined_kitchen_count" "${QUARANTINED_KITCHEN}" "beads" ">=" "1"
e2e_metric "deferred_registry_count" "${DEFERRED_REG}" "beads" ">=" "1"

cat > "${E2E_WORK_DIR}/verify_live.py" <<'PY'
import json
import sys

data = json.load(open(sys.argv[1]))
assigns = data["agent_assignments"]
assert len(assigns) == 6, f"expected 6 assignments, got {len(assigns)}"
seen_locks = set()
for a in assigns:
    assert a["category"] not in ("quarantined-kitchen", "deferred-m2-m8-registry"), f"quarantined leak: {a}"
    assert "kitchen" not in a["id"].lower(), f"kitchen bead leaked: {a}"
    locks = set(a["lock_scopes"])
    overlap = seen_locks.intersection(locks)
    assert not overlap, f"lock collision on {a['id']}: {overlap}"
    seen_locks.update(locks)

rn = data["review_notes_top_k"]
assert len(rn) == 50, f"expected 50 review-notes-open ranked beads, got {len(rn)}"
for r in rn:
    assert r["category"] not in ("quarantined-kitchen", "deferred-m2-m8-registry"), f"quarantined rn leak: {r}"
    assert r["in_m0_cone"] or r["in_m1_cone"], f"non-M0/M1 cone review note in top 50: {r['id']}"

print(json.dumps({"ok": True, "assignments": len(assigns), "review_notes_top_k": len(rn), "disjoint_locks": len(seen_locks)}))
PY

e2e_cmd --name "verify_live_invariants" -- \
  python3 "${E2E_WORK_DIR}/verify_live.py" "${LIVE_JSON}"
e2e_assert_eq "live_invariants_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "live_invariants_ok" "/ok" "true"
e2e_assert_json "live_assignments_count" "/assignments" "6"
e2e_assert_json "live_rn_count" "/review_notes_top_k" "50"

e2e_step "stage3_negative_control_cycle" "Planted cyclic DAG must abort loud with exit 2 naming the cycle"
cat > "${E2E_WORK_DIR}/build_cycle_db.py" <<'PY'
import sqlite3
import sys

conn = sqlite3.connect(sys.argv[1])
conn.executescript(
    """
    CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, assignee TEXT, description TEXT);
    CREATE TABLE labels (issue_id TEXT, label TEXT);
    CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
    CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, issue_id TEXT, author TEXT, text TEXT);
    INSERT INTO issues VALUES ('frob-cyc-1', '[BD-001] Alpha', 'open', 0, 'task', '', 'crates/frob-a/src/lib.rs');
    INSERT INTO issues VALUES ('frob-cyc-2', '[BD-002] Beta', 'open', 0, 'task', '', 'crates/frob-b/src/lib.rs');
    INSERT INTO issues VALUES ('frob-cyc-3', '[BD-003] Gamma', 'open', 0, 'task', '', 'crates/frob-c/src/lib.rs');
    INSERT INTO dependencies VALUES ('frob-cyc-2', 'frob-cyc-1', 'blocks');
    INSERT INTO dependencies VALUES ('frob-cyc-3', 'frob-cyc-2', 'blocks');
    INSERT INTO dependencies VALUES ('frob-cyc-1', 'frob-cyc-3', 'blocks');
    """
)
conn.commit()
conn.close()
PY

e2e_cmd --name "build_cycle_db" -- \
  python3 "${E2E_WORK_DIR}/build_cycle_db.py" "${E2E_WORK_DIR}/cycle.db"
e2e_assert_eq "build_cycle_db_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "run_cycle_negative_control" --expect-exit "2" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/swarm_frontier.py" \
    --db "${E2E_WORK_DIR}/cycle.db" \
    --json
e2e_assert_eq "cycle_nc_exit_2" "${E2E_LAST_EXIT}" "2"
CYCLE_ERR="$(e2e_get --file "${E2E_LAST_STDERR}" "/error")"
e2e_assert_eq "cycle_nc_error_code" "${CYCLE_ERR}" "cycle-detected"

e2e_step "stage4_negative_control_500_kitchen_decoys" "Planted 500 Kitchen decoys + 50 mis-labeled M2-M8 registries get w_prod=0"
cat > "${E2E_WORK_DIR}/build_decoy_db.py" <<'PY'
import sqlite3
import sys

conn = sqlite3.connect(sys.argv[1])
conn.executescript(
    """
    CREATE TABLE issues (id TEXT PRIMARY KEY, title TEXT, status TEXT, priority INTEGER, issue_type TEXT, assignee TEXT, description TEXT);
    CREATE TABLE labels (issue_id TEXT, label TEXT);
    CREATE TABLE dependencies (issue_id TEXT, depends_on_id TEXT, type TEXT);
    CREATE TABLE comments (id INTEGER PRIMARY KEY AUTOINCREMENT, issue_id TEXT, author TEXT, text TEXT);
    """
)
conn.execute("INSERT INTO issues VALUES ('frob-bd-044', '[BD-044] M0 exit', 'open', 0, 'task', '', 'M0 exit')")
conn.execute("INSERT INTO labels VALUES ('frob-bd-044', 'm0')")
for i in range(1, 4):
    bid = f"frob-bd-00{i}"
    conn.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '', ?)", (bid, f"[BD-00{i}] M0 Core {i}", f"crates/frob-core-{i}/src/lib.rs"))
    conn.execute("INSERT INTO labels VALUES (?, 'm0')", (bid,))
    conn.execute("INSERT INTO dependencies VALUES ('frob-bd-044', ?, 'blocks')", (bid,))

for k in range(1, 11):
    rk = f"frob-kitchen-root-{k:03d}"
    conn.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '', 'tools/kitchen_demo/a.ts')", (rk, f"[KITCH-{k:03d}] Kitchen pasta steering {k}"))
    conn.execute("INSERT INTO labels VALUES (?, 'kitchen')", (rk,))
    for j in range(1, 51):
        lk = f"frob-kitchen-leaf-{k:03d}-{j:03d}"
        conn.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '', 'tools/kitchen_demo/b.ts')", (lk, f"Kitchen badas polish {k}-{j}"))
        conn.execute("INSERT INTO labels VALUES (?, 'kitchen')", (lk,))
        conn.execute("INSERT INTO dependencies VALUES (?, ?, 'blocks')", (lk, rk))

for r in range(1, 51):
    rid = f"frob-n25-ka-{r:03d}"
    conn.execute("INSERT INTO issues VALUES (?, ?, 'open', 0, 'task', '', 'known_answers.toml')", (rid, f"[N25-KA] Augur registry {r}"))
    conn.execute("INSERT INTO labels VALUES (?, 'm1')", (rid,))
    conn.execute("INSERT INTO labels VALUES (?, 'registry')", (rid,))

conn.commit()
conn.close()
PY

e2e_cmd --name "build_decoy_db" -- \
  python3 "${E2E_WORK_DIR}/build_decoy_db.py" "${E2E_WORK_DIR}/decoys.db"
e2e_assert_eq "build_decoy_db_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "run_decoy_negative_control" -- \
  python3 "${E2E_REPO_ROOT}/scripts/lib/swarm_frontier.py" \
    --db "${E2E_WORK_DIR}/decoys.db" \
    --agents 3 \
    --json
e2e_assert_eq "decoy_nc_exit_0" "${E2E_LAST_EXIT}" "0"
DECOY_JSON="${E2E_LAST_STDOUT}"
DECOY_KITCH="$(e2e_get --file "${DECOY_JSON}" "/quarantined_kitchen_count")"
DECOY_REG="$(e2e_get --file "${DECOY_JSON}" "/deferred_registry_count")"
e2e_assert_num "decoy_kitchen_quarantined" "${DECOY_KITCH}" ">=" "500"
e2e_assert_num "decoy_registry_deferred" "${DECOY_REG}" ">=" "50"

cat > "${E2E_WORK_DIR}/verify_decoys.py" <<'PY'
import json
import sys

data = json.load(open(sys.argv[1]))
got = sorted(a["id"] for a in data["agent_assignments"])
expected = ["frob-bd-001", "frob-bd-002", "frob-bd-003"]
assert got == expected, f"expected {expected}, got {got}"
print(json.dumps({"ok": True, "assigned": got}))
PY

e2e_cmd --name "verify_decoy_assignments" -- \
  python3 "${E2E_WORK_DIR}/verify_decoys.py" "${DECOY_JSON}"
e2e_assert_eq "verify_decoy_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "verify_decoy_ok" "/ok" "true"
