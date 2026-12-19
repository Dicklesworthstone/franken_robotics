#!/usr/bin/env bash
# e2e: bead=RCB-T02 milestone=M0 labels=m0,reality-check,test,e2e,negative-control,submodular,owner-decision,wp-84 seed=0 timeout_s=600 needs=cpu plants=kitchen-decoy-flood,overlap-cone-naive-pick
#
# Companion Test & E2E Suite for RCB-02 (Dominator/CELF Decision Compiler) & RCB-10
# (Review-Notes Triage & Product-First Swarm Frontier) per KNOWN_DRIFTS.md C7 & C11.
# Composes both owned stage scripts (rcb_swarm_frontier.sh, rcb_02_decision_packet.sh),
# proves exact mathematical equivalence of Kahn / Lengauer-Tarjan / Minoux CELF across
# scripts/lib/dag_math.py (RCB-10) and tools/oracle/decision_packet.py (RCB-02) over live
# .beads/beads.db + synthetic DAGs, verifies all 3 planted negative controls (600-node
# Kitchen-decoy flood, 2-node cycle abort, 95%-overlap submodular cone), and audits
# Convention 4 (ADRs strictly in docs/adr/, never docs/delivery/adr/) + Convention 14.
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "rcb_decision_and_frontier" "RCB-T02" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_decision_and_frontier.sh\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "kitchen-decoy-flood"; then
  e2e_step "plant_kitchen_decoy_flood" "Plant Kitchen decoy ranking above M0 product spine bead (must fail)"
  cat > "${E2E_WORK_DIR}/plant_kitchen.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/lib"))
import swarm_frontier as sf
b_kitchen = sf.BeadRecord(
    id="frob-kitchen-decoy",
    title="Kitchen decoy steering polish",
    status="open",
    priority=0,
    issue_type="task",
    assignee="",
    description="tools/kitchen_demo/a.ts",
    labels=("kitchen",),
    comment_count=0,
)
b_spine = sf.BeadRecord(
    id="frob-bd-006",
    title="[BD-006] Core stack admission",
    status="open",
    priority=0,
    issue_type="task",
    assignee="",
    description="crates/frob-core/src/lib.rs",
    labels=("m0", "solid"),
    comment_count=0,
)
w_kitchen, cat_k = sf.classify_product_weight(b_kitchen, set(), set())
w_spine, cat_s = sf.classify_product_weight(b_spine, {"frob-bd-006"}, set())
if w_kitchen == 0.0 and w_kitchen < w_spine:
    sys.exit(f"kitchen weight ({w_kitchen}, {cat_k}) properly quarantined below spine ({w_spine}, {cat_s}); decoy flood rejected")
PY
  e2e_cmd --name "verify_kitchen-decoy-flood" -- \
    python3 "${E2E_WORK_DIR}/plant_kitchen.py" "${E2E_REPO_ROOT}"
  e2e_assert_eq "decoy_ok_kitchen-decoy-flood" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "overlap-cone-naive-pick"; then
  e2e_step "plant_overlap_cone" "Plant naive out-degree overlap pick (A, B) instead of CELF optimal (A, C) (must fail)"
  cat > "${E2E_WORK_DIR}/plant_celf.py" <<'PY'
import sys
from pathlib import Path
sys.path.insert(0, str(Path(sys.argv[1]) / "scripts/lib"))
import dag_math as dm
weights = {f"u{i}": 10.0 for i in range(21)}
weights.update({f"v{i}": 10.0 for i in range(10)})
cones = {
    "A": {f"u{i}" for i in range(20)},
    "B": {f"u{i}" for i in range(19)} | {"u20"},
    "C": {f"v{i}" for i in range(10)},
}
picked, _total, _saved = dm.celf_submodular_select(["A", "B", "C"], cones, weights, 2)
if [p[0] for p in picked] == ["A", "C"]:
    sys.exit("CELF correctly picked (A, C) rejecting naive overlapping (A, B)")
PY
  e2e_cmd --name "verify_overlap-cone-naive-pick" -- \
    python3 "${E2E_WORK_DIR}/plant_celf.py" "${E2E_REPO_ROOT}"
  e2e_assert_eq "celf_ok_overlap-cone-naive-pick" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

SUB_LOGS="${E2E_WORK_DIR}/sub_logs"
mkdir -p "${SUB_LOGS}"

e2e_step "stage1_owned_stage_scripts" "Execute RCB-10 (rcb_swarm_frontier.sh) and RCB-02 (rcb_02_decision_packet.sh) as verified stages"
e2e_cmd --name "stage_rcb10_swarm_frontier" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${E2E_REPO_ROOT}/scripts/e2e/rcb_swarm_frontier.sh"
e2e_assert_eq "stage_rcb10_exit" "${E2E_LAST_EXIT}" "0"

e2e_cmd --name "stage_rcb02_decision_packet" -- \
  env "E2E_LOGS_ROOT=${SUB_LOGS}" /bin/bash "${E2E_REPO_ROOT}/scripts/e2e/rcb_02_decision_packet.sh"
e2e_assert_eq "stage_rcb02_exit" "${E2E_LAST_EXIT}" "0"

e2e_step "stage2_cross_bead_math_equivalence" "Prove exact Kahn, Lengauer-Tarjan, and CELF equivalence between dag_math.py (RCB-10) and decision_packet.py (RCB-02)"
cat > "${E2E_WORK_DIR}/verify_equivalence.py" <<'PY'
import json
import sys
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "scripts/lib"))
sys.path.insert(0, str(repo / "tools/oracle"))

import dag_math as dm  # noqa: E402
import swarm_frontier as sf  # noqa: E402
import decision_packet as dp  # noqa: E402

# 1. Load live .beads/beads.db read-only and prove exact Kahn & Lengauer-Tarjan equivalence.
beads_sf, edges_sf = sf.load_graph_from_db(repo / ".beads/beads.db")
beads_dp, edges_dp = dp.load_graph_from_db(repo / ".beads/beads.db")
assert sorted(beads_sf.keys()) == sorted(beads_dp.keys()), "open bead sets diverged"
assert sorted(edges_sf) == sorted(edges_dp), "blocking edge sets diverged"

nodes = sorted(beads_sf.keys())
topo_1 = dm.kahn_toposort(nodes, edges_sf)
topo_2 = dp.kahn_toposort(nodes, edges_dp)
assert topo_1 == topo_2, "Kahn topological orders diverged between RCB-10 and RCB-02"

rev_edges = dm.reverse_edges(edges_sf)
m0_sink = sf.resolve_sink_id(beads_sf, "BD-044")
m1_sink = sf.resolve_sink_id(beads_sf, "RCB-07")
assert m0_sink == dp.resolve_sink_id(beads_dp, "BD-044")
assert m1_sink == dp.resolve_sink_id(beads_dp, "RCB-07")
assert m0_sink is not None and m1_sink is not None

idom_m0_1 = dm.lengauer_tarjan_dominators(nodes, rev_edges, m0_sink)
idom_m0_2 = dp.lengauer_tarjan_dominators(nodes, rev_edges, m0_sink)
assert idom_m0_1 == idom_m0_2, "M0 Lengauer-Tarjan dominator trees diverged"

idom_m1_1 = dm.lengauer_tarjan_dominators(nodes, rev_edges, m1_sink)
idom_m1_2 = dp.lengauer_tarjan_dominators(nodes, rev_edges, m1_sink)
assert idom_m1_1 == idom_m1_2, "M1 Lengauer-Tarjan dominator trees diverged"

# 2. Prove exact CELF equivalence on 95%-overlapping cone negative control (NC-3).
#    Decision A covers u0..u19 (20 nodes, w=10 -> 200); Decision B covers u0..u18 + u20 (20 nodes, w=10 -> 200, 95% overlap with A);
#    Decision C covers v0..v9 (10 disjoint nodes, w=10 -> 100).
#    Naive out-degree picks (A, B) -> total 210; CELF MUST pick (A, C) -> total 300!
weights = {f"u{i}": 10.0 for i in range(21)}
for i in range(10):
    weights[f"v{i}"] = 10.0
cov = {
    "DEC-A": {f"u{i}" for i in range(20)},
    "DEC-B": {f"u{i}" for i in range(19)} | {"u20"},
    "DEC-C": {f"v{i}" for i in range(10)},
}
sel_1, u1, _ = dm.celf_submodular_select(["DEC-A", "DEC-B", "DEC-C"], cov, weights, 2)
sel_2, u2, _ = dp.celf_submodular_select(["DEC-A", "DEC-B", "DEC-C"], cov, weights, 2)
assert sel_1 == sel_2, f"CELF mismatch: {sel_1} != {sel_2}"
assert [c for c, _, _ in sel_1] == ["DEC-A", "DEC-C"], f"expected disjoint 2nd pick, got {sel_1}"
assert abs(u1 - 300.0) < 1e-9 and abs(u2 - 300.0) < 1e-9

# 3. Verify 2-node cycle raises CycleError on BOTH implementations (NC-2).
for mod_name, fn, err_cls in (
    ("dag_math", dm.kahn_toposort, dm.CycleError),
    ("decision_packet", dp.kahn_toposort, dp.CycleError),
):
    caught = False
    try:
        fn(["c1", "c2"], [("c1", "c2"), ("c2", "c1")])
    except err_cls as exc:
        assert "c1" in exc.cycle and "c2" in exc.cycle
        caught = True
    assert caught, f"{mod_name} failed to catch 2-node cycle"

print(
    json.dumps(
        {
            "ok": True,
            "live_nodes": len(nodes),
            "live_edges": len(edges_sf),
            "m0_cone_exact_match": len(idom_m0_1),
            "m1_cone_exact_match": len(idom_m1_1),
            "celf_overlap_gain": u1,
        }
    )
)
PY

e2e_cmd --name "cross_bead_equivalence_and_nc" -- \
  python3 "${E2E_WORK_DIR}/verify_equivalence.py" "${E2E_REPO_ROOT}"
e2e_assert_eq "equivalence_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "equivalence_ok" "/ok" "true"
e2e_assert_json "celf_overlap_gain_300" "/celf_overlap_gain" "300.0"

e2e_step "stage3_c4_adr_location_and_c14_audit" "Verify Convention 4 (zero ADRs in retired docs/delivery/adr/) and Convention 14 refusal precedence"
cat > "${E2E_WORK_DIR}/verify_c4_c14.py" <<'PY'
import json
import sys
from pathlib import Path

repo = Path(sys.argv[1])
retired = repo / "docs/delivery/adr"
assert not retired.exists(), f"retired path exists (Convention 4 violation): {retired}"

expected_adrs = [
    "docs/adr/ADR-NUM-refusal-8xx.md",
    "docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md",
    "docs/adr/ADR-DEC-N13-09-open-marrow-1-quat-sign.md",
    "docs/adr/ADR-DEC-N21c-35-open-spark-2-compute-envelope.md",
    "docs/adr/ADR-DEC-N20a-49-exposure-window-boundary.md",
    "docs/adr/ADR-DEC-N34-27-schema-named-formats-vs-records.md",
    "docs/adr/ADR-DEC-N44-01-envelope-requests.md",
    "docs/adr/ADR-DEC-N36-25-open-perf-2-comparators.md",
    "docs/adr/ADR-DEC-N38b-35-open-gaunt-4-dev-oracle.md",
]
for rel in expected_adrs:
    assert (repo / rel).is_file(), f"missing ADR: {rel}"

sys.path.insert(0, str(repo / "tools/oracle"))
import decision_packet as dp  # noqa: E402
audit = dp.audit_compute_envelope_and_c14(repo)
assert audit["ok"] is True, f"C14 audit failed: {audit['findings']}"
assert audit["c14_precedence_order"] == ["FROB-REF-704", "FROB-REF-761", "FROB-REF-701"]
print(json.dumps({"ok": True, "adr_count": len(expected_adrs), "c4_clean": True, "c14_ok": True}))
PY

e2e_cmd --name "verify_c4_and_c14" -- \
  python3 "${E2E_WORK_DIR}/verify_c4_c14.py" "${E2E_REPO_ROOT}"
e2e_assert_eq "c4_c14_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "c4_clean" "/c4_clean" "true"
e2e_assert_json "c14_ok" "/c14_ok" "true"
