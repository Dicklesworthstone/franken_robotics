#!/usr/bin/env bash
# e2e: bead=RCB-13 milestone=M0 labels=m0,reality-check,agent-ergonomics,cli,mcp,next-actions,doctor,wp-84 seed=0 timeout_s=600 needs=cpu plants=eighth-mcp-tool,bogus-next-action-flag
#
# Self-contained STD-E2E stage script for RCB-13 (Agent-Ergonomic next_actions &
# refusal-repair mechanical round-trip contract + <=7-tool MCP cluster parity +
# 5-axis frob doctor health report).
# Never deletes any file or directory (AGENTS.md Rule 6). Bash 3.2 (macOS) and Linux compatible.

set -euo pipefail

# Avoid macOS Homebrew bash 5.3.x pipe-heredoc deadlock when launched via bare `bash`.
if [ "$(uname -s)" = "Darwin" ] && [ "${BASH_VERSINFO[0]:-3}" -ge 5 ] && [ -x /bin/bash ] && [ -z "${FROB_REEXEC_BIN_BASH:-}" ]; then
  exec env FROB_REEXEC_BIN_BASH=1 /bin/bash "$0" "$@"
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

FAST_OFFLINE=0
PASSTHRU=()
for arg in "$@"; do
  if [ "$arg" = "--fast-offline" ]; then
    FAST_OFFLINE=1
  else
    PASSTHRU+=("$arg")
  fi
done

e2e_init "rcb_agent_ergonomics" "RCB-13" "${PASSTHRU[@]+"${PASSTHRU[@]}"}"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] rcb_agent_ergonomics.sh\n'
  exit 77
fi

HELPER_PY="${E2E_WORK_DIR}/check_rcb13.py"
cat > "${HELPER_PY}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
repo = Path(sys.argv[2])

if mode == "check-sources":
    files = [
        repo / "crates/frob-cli/src/action_validator.rs",
        repo / "crates/frob-cli/tests/action_validator_roundtrip.rs",
        repo / "crates/frob-verbs/tests/next_actions_roundtrip.rs",
        repo / "crates/frob-verbs/src/frontier_wire.rs",
        repo / "surface/frob-mcp/src/clusters/mod.rs",
        repo / "surface/frob-mcp/src/clusters/weights_wm.rs",
    ]
    for fp in files:
        txt = fp.read_text(encoding="utf-8")
        code = "\n".join(ln for ln in txt.splitlines() if not ln.lstrip().startswith("//"))
        for tok in ("unsafe ", "todo!", "unimplemented!"):
            assert tok not in code, f"forbidden token `{tok}` in {fp}"
    op = (repo / "crates/frob-verbs/src/operator.rs").read_text(encoding="utf-8")
    for axis in ("stack_lock", "sibling_canary", "mujoco_oracle", "envelope_class", "linked_verbs_ratio"):
        assert f'"{axis}"' in op, f"missing doctor axis `{axis}` in operator.rs"
    fw = (repo / "crates/frob-verbs/src/frontier_wire.rs").read_text(encoding="utf-8")
    for sym in ("MAX_MCP_TOOLS_PER_CLUSTER", "verify_frontier_cluster_partition"):
        assert sym in fw, f"missing `{sym}` in frontier_wire.rs"
    import collections
    import tomllib
    verbs_doc = tomllib.loads((repo / "registries/verbs.toml").read_text(encoding="utf-8"))
    reg_entries = verbs_doc.get("verb", [])
    reg_verbs = [v["name"] for v in reg_entries]
    # Every Frontier weights.*/wm.* verb must appear in frontier_wire.rs
    frontier_verbs = [v for v in reg_verbs if v.startswith("weights.") or v.startswith("wm.")]
    missing_frontier = [v for v in frontier_verbs if f'"{v}"' not in fw]
    assert not missing_frontier, f"frontier_wire.rs missing Frontier verbs: {missing_frontier}"
    # Every declared task_cluster in registries/verbs.toml must obey the <=7 cap
    tc_counts = collections.defaultdict(list)
    for entry in reg_entries:
        for tc in entry.get("task_clusters", []):
            tc_counts[tc].append(entry["name"])
    over_cap = {tc: vs for tc, vs in tc_counts.items() if len(vs) > 7}
    assert not over_cap, f"registries/verbs.toml task_clusters exceed <=7 cap: {over_cap}"
    # surface/frob-mcp must derive non-curated clusters dynamically from VERBS with <=7 chunking
    mcp_mod = (repo / "surface/frob-mcp/src/clusters/mod.rs").read_text(encoding="utf-8")
    for sym in ("for entry in &VERBS", "chunks(MAX_TOOLS_PER_TASK_CLUSTER)"):
        assert sym in mcp_mod, f"missing dynamic registry cluster derivation `{sym}` in clusters/mod.rs"
    print(json.dumps({"ok": True, "axes": 5, "files_checked": len(files), "verbs_registered": len(reg_verbs), "frontier_verbs": len(frontier_verbs), "task_clusters": len(tc_counts)}))
    sys.exit(0)

if mode == "check-cluster-cap":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    tools = payload.get("tools", [])
    if len(tools) > 7:
        print(json.dumps({"ok": False, "error": "cluster-cap-exceeded", "count": len(tools)}))
        sys.exit(1)
    print(json.dumps({"ok": True, "count": len(tools)}))
    sys.exit(0)

if mode == "check-action-flags":
    payload = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
    cmd = payload.get("command", "")
    for bad in ("--nonexistent-flag", "--idempotency-key", "--wait-ms"):
        if bad in cmd:
            print(json.dumps({"ok": False, "error": "invalid-action-flag", "flag": bad}))
            sys.exit(1)
    print(json.dumps({"ok": True, "command": cmd}))
    sys.exit(0)

sys.exit(f"unknown mode: {mode}")
PY

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "eighth-mcp-tool"; then
  e2e_step "plant_eighth_mcp_tool" "Plant an 8th MCP tool into a single task cluster (must fail <=7 cap)"
  cat > "${E2E_WORK_DIR}/eight_tools.json" <<'JSON'
{"cluster":"operator","tools":["doctor","capabilities","schema","robot-docs","weights.inspect","weights.diff","weights.xray","weights.patch"]}
JSON
  e2e_cmd --name "verify_cap_eighth-mcp-tool" -- \
    python3 "${HELPER_PY}" check-cluster-cap "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/eight_tools.json"
  e2e_assert_eq "cap_accepted_eighth-mcp-tool" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "bogus-next-action-flag"; then
  e2e_step "plant_bogus_next_action_flag" "Plant bogus --nonexistent-flag in next_actions[] (must fail)"
  cat > "${E2E_WORK_DIR}/bogus_action.json" <<'JSON'
{"command":"frob doctor --nonexistent-flag 123"}
JSON
  e2e_cmd --name "verify_action_bogus-next-action-flag" -- \
    python3 "${HELPER_PY}" check-action-flags "${E2E_REPO_ROOT}" "${E2E_WORK_DIR}/bogus_action.json"
  e2e_assert_eq "action_accepted_bogus-next-action-flag" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-rcb13-${E2E_RUN_ID}}"
mkdir -p "${TARGET_DIR}"

e2e_step "stage1_static_ergonomics_check" "Verify RCB-13 action_validator, Frontier MCP clusters, 5 doctor axes, and zero unsafe/todo"
e2e_assert_file "action_validator_src" "${E2E_REPO_ROOT}/crates/frob-cli/src/action_validator.rs"
e2e_assert_file "action_validator_test" "${E2E_REPO_ROOT}/crates/frob-cli/tests/action_validator_roundtrip.rs"
e2e_assert_file "next_actions_test" "${E2E_REPO_ROOT}/crates/frob-verbs/tests/next_actions_roundtrip.rs"
e2e_assert_file "frontier_wire_src" "${E2E_REPO_ROOT}/crates/frob-verbs/src/frontier_wire.rs"
e2e_assert_file "mcp_clusters_src" "${E2E_REPO_ROOT}/surface/frob-mcp/src/clusters/mod.rs"
e2e_assert_file "mcp_weights_wm_src" "${E2E_REPO_ROOT}/surface/frob-mcp/src/clusters/weights_wm.rs"

e2e_cmd --name "verify_rcb13_sources" -- \
  python3 "${HELPER_PY}" check-sources "${E2E_REPO_ROOT}"
e2e_assert_eq "rcb13_sources_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "rcb13_sources_ok" "/ok" "true"

if [ "${FAST_OFFLINE}" = "0" ]; then
  e2e_step "stage2_cargo_tests_ergonomics" "Run frob-verbs next_actions_roundtrip, frob-cli action_validator_roundtrip, and frob-mcp cluster_parity/smoke_and_safe02 via rch cargo"
  e2e_cmd --name "cargo_test_next_actions_roundtrip" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-verbs --test next_actions_roundtrip
  e2e_assert_eq "next_actions_roundtrip_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_action_validator_roundtrip" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-cli --test action_validator_roundtrip
  e2e_assert_eq "action_validator_roundtrip_exit" "${E2E_LAST_EXIT}" "0"

  e2e_cmd --name "cargo_test_mcp_cluster_parity" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline --config profile.dev.debug=0 --config profile.test.debug=0 -j 1 --manifest-path "${MANIFEST}" -p frob-mcp --test cluster_parity --test smoke_and_safe02
  e2e_assert_eq "mcp_cluster_parity_exit" "${E2E_LAST_EXIT}" "0"
fi
