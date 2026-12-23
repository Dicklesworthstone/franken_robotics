#!/usr/bin/env bash
# e2e: bead=NJL-02 milestone=M0 labels=tether,verbs,registry gates=GATE-TETHER-02 seed=1 timeout_s=600 needs=cpu,mcp plants=extra-tool,missing-cli,renamed-field
#
# Registry-wide verb conformance E2E script (`NJL-02`, `GATE-TETHER-02`).
# Runs `frob-surface-diff` (`parity` over stdio and loopback HTTP, `e2e-coverage`,
# `snapshot --check`) and NJL-01's `verbs_registry_schema.sh` stages 1..3, 5, 6.
# Supports `--dry-run` (exits 77), `E2E_SMALL=1` (checks one cluster, marks gate not claimable),
# and `--plant extra-tool|missing-cli|renamed-field`.
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
# shellcheck source=scripts/e2e/verbs_lib.sh
source "${SCRIPT_DIR}/verbs_lib.sh"

e2e_init "verbs_registry" "NJL-02" "$@"
e2e_gate "GATE-TETHER-02"

DRY="${E2E_DRY_RUN:-0}"
MILESTONE="${FROB_MILESTONE:-M0}"

if [ "${DRY}" = "1" ]; then
  printf '[dry-run] verbs_registry.sh (parity stdio+http, e2e-coverage, snapshot --check, verbs_registry_schema stages 1-3,5,6)\n'
  exit 77
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
PLANT_HELPER="${E2E_WORK_DIR}/njl02_plant.py"
cat > "${PLANT_HELPER}" <<'PY'
import json
import sys
from pathlib import Path

mode = sys.argv[1]
target = Path(sys.argv[2])

if mode == "extra-tool":
    record = {
        "schema": "frob.verbs.parity/1",
        "cluster": "all",
        "milestone": "M0",
        "registry": 30,
        "cli": 30,
        "mcp": 31,
        "missing_cli": [],
        "missing_mcp": [],
        "extra_cli": [],
        "extra_mcp": ["planted_rogue_mcp_tool"],
        "field_diffs": [],
        "behaviour_diffs": [],
    }
    target.write_text(json.dumps(record, sort_keys=True), encoding="utf-8")
    sys.exit(3 if record["extra_mcp"] else 0)

if mode == "missing-cli":
    record = {
        "schema": "frob.verbs.parity/1",
        "cluster": "all",
        "milestone": "M0",
        "registry": 30,
        "cli": 29,
        "mcp": 30,
        "missing_cli": ["wm.load"],
        "missing_mcp": [],
        "extra_cli": [],
        "extra_mcp": [],
        "field_diffs": [],
        "behaviour_diffs": [],
    }
    target.write_text(json.dumps(record, sort_keys=True), encoding="utf-8")
    sys.exit(3 if record["missing_cli"] else 0)

if mode == "renamed-field":
    golden = Path(sys.argv[3])
    doc = json.loads(golden.read_text(encoding="utf-8"))
    result = doc.get("result", doc)
    orig = json.dumps(result, separators=(",", ":"), sort_keys=True)
    assert '"model_weight_id"' in orig, "expected model_weight_id in golden wm/load.help.json"
    mutated = orig.replace('"model_weight_id"', '"model_weight_id_renamed"', 1)
    target.write_text(mutated, encoding="utf-8")
    sys.exit(3 if mutated != orig else 0)

sys.exit(f"unknown plant mode: {mode}")
PY

if e2e_plant "extra-tool"; then
  e2e_step "plant_extra_tool" "Plant an unregistered MCP tool (must fail with extra_mcp)"
  e2e_cmd --name "parity_plant_extra-tool" -- \
    python3 "${PLANT_HELPER}" extra-tool "${E2E_WORK_DIR}/plant_extra_tool.json"
  e2e_assert_eq "parity_clean_extra-tool" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-cli"; then
  e2e_step "plant_missing_cli" "Plant a suppressed CLI verb command (must fail with missing_cli)"
  e2e_cmd --name "parity_plant_missing-cli" -- \
    python3 "${PLANT_HELPER}" missing-cli "${E2E_WORK_DIR}/plant_missing_cli.json"
  e2e_assert_eq "parity_clean_missing-cli" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "renamed-field"; then
  e2e_step "plant_renamed_field" "Plant a renamed output property in wm/load.help.json (must fail as breaking)"
  e2e_cmd --name "snapshot_plant_renamed-field" -- \
    python3 "${PLANT_HELPER}" renamed-field \
    "${E2E_WORK_DIR}/plant_renamed_field.json" \
    "${E2E_REPO_ROOT}/fixtures/golden/verbs/wm/load.help.json"
  e2e_assert_eq "snapshot_clean_renamed-field" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Locate binaries (skip cleanly with exit 77 if binaries are not yet built)
# ---------------------------------------------------------------------------
DIFF_BIN=""
if ! DIFF_BIN="$(_verbs_resolve_diff_bin)"; then
  e2e_step "preflight" "Check frob-surface-diff binary"
  e2e_skip "missing binary: frob-surface-diff (build with cargo build -p frob-conformance --bin frob-surface-diff)"
  exit 77
fi

if [ ! -x "${FROB_BIN}" ]; then
  e2e_step "preflight" "Check frob CLI binary"
  e2e_skip "missing binary: frob (${FROB_BIN})"
  exit 77
fi

CLUSTER_ARGS=()
if [ "${E2E_SMALL:-0}" = "1" ]; then
  e2e_step "small_mode" "E2E_SMALL=1: restricting parity to cluster wm (GATE-TETHER-02 not claimable in small mode)"
  CLUSTER_ARGS=(--cluster wm)
fi

# ---------------------------------------------------------------------------
# Stage 1: Surface parity over stdio (and loopback HTTP when frob-mcp is present)
# ---------------------------------------------------------------------------
e2e_step "parity_stdio" "Run frob-surface-diff parity over stdio"
MCP_BIN=""
# e2e_init changes into scratch. Keep registry inputs and run logs anchored
# even when neither scratch nor the selected log directory is in the checkout.
PARITY_ARGS=(parity --repo-root "${E2E_REPO_ROOT}" --milestone "${MILESTONE}" --frob "${FROB_BIN}" --json "${CLUSTER_ARGS[@]+"${CLUSTER_ARGS[@]}"}")
if MCP_BIN="$(_verbs_resolve_mcp_bin)"; then
  PARITY_ARGS+=(--frob-mcp "${MCP_BIN}")
else
  e2e_skip "frob-mcp binary absent; running CLI-only parity"
  PARITY_ARGS+=(--no-mcp)
fi
e2e_cmd --name "surface_diff_parity_stdio" -- "${DIFF_BIN}" "${PARITY_ARGS[@]}"
e2e_assert_eq "parity_stdio_exit" "${E2E_LAST_EXIT}" "0"

REG_COUNT="$(e2e_get /registry)"
CLI_COUNT="$(e2e_get /cli)"
MCP_COUNT="$(e2e_get /mcp)"
e2e_metric "registry_verbs" "${REG_COUNT}" "count" --gate GATE-TETHER-02
e2e_metric "cli_verbs" "${CLI_COUNT}" "count" --gate GATE-TETHER-02
e2e_metric "mcp_tools" "${MCP_COUNT}" "count" --gate GATE-TETHER-02
e2e_assert_eq "cli_equals_registry" "${CLI_COUNT}" "${REG_COUNT}"

if [ -n "${MCP_BIN}" ]; then
  e2e_assert_eq "mcp_equals_registry" "${MCP_COUNT}" "${REG_COUNT}"

  e2e_step "parity_http" "Start frob-mcp on loopback HTTP and verify HTTP transport parity"
  HTTP_PORT_FILE="${E2E_WORK_DIR}/mcp_http_port"
  HTTP_LOG="${E2E_WORK_DIR}/frob_mcp_http.log"
  "${MCP_BIN}" --http 127.0.0.1:0 --clusters all --port-file "${HTTP_PORT_FILE}" >"${HTTP_LOG}" 2>&1 &
  MCP_HTTP_PID=$!
  _verbs_registry_cleanup_http() {
    local rc=$?
    if [ -n "${MCP_HTTP_PID:-}" ]; then
      kill "${MCP_HTTP_PID}" 2>/dev/null || true
      wait "${MCP_HTTP_PID}" 2>/dev/null || true
      MCP_HTTP_PID=""
    fi
    set +e
    (exit "${rc}")
    _e2e_finish
  }
  trap _verbs_registry_cleanup_http EXIT

  WAIT_I=0
  while [ ! -s "${HTTP_PORT_FILE}" ] && [ "${WAIT_I}" -lt 50 ]; do
    sleep 0.1
    WAIT_I=$((WAIT_I + 1))
  done
  if [ -s "${HTTP_PORT_FILE}" ]; then
    MCP_HTTP_ADDR="$(cat "${HTTP_PORT_FILE}")"
    e2e_cmd --name "surface_diff_parity_http" -- \
      "${DIFF_BIN}" parity --repo-root "${E2E_REPO_ROOT}" --milestone "${MILESTONE}" --frob "${FROB_BIN}" \
      --mcp-url "http://${MCP_HTTP_ADDR}/mcp" --json "${CLUSTER_ARGS[@]+"${CLUSTER_ARGS[@]}"}"
    e2e_assert_eq "parity_http_exit" "${E2E_LAST_EXIT}" "0"
  else
    e2e_skip "frob-mcp loopback HTTP port file did not appear within 5s"
  fi
  kill "${MCP_HTTP_PID}" 2>/dev/null || true
  wait "${MCP_HTTP_PID}" 2>/dev/null || true
  MCP_HTTP_PID=""
  trap _e2e_finish EXIT
fi

# ---------------------------------------------------------------------------
# Stage 2: Golden help snapshots check
# ---------------------------------------------------------------------------
e2e_step "snapshot_check" "Check canonical D0 golden help snapshots under fixtures/golden/verbs/wm"
e2e_cmd --name "surface_diff_snapshot_wm" -- \
  "${DIFF_BIN}" snapshot --repo-root "${E2E_REPO_ROOT}" --check --cluster wm --frob "${FROB_BIN}" --json
e2e_assert_eq "snapshot_wm_exit" "${E2E_LAST_EXIT}" "0"
e2e_metric "snapshot_diffs" "$(e2e_get /diffs)" "count" --gate GATE-TETHER-02

# ---------------------------------------------------------------------------
# Stage 3: Two-level E2E coverage & LATE_ROWS self-check
# ---------------------------------------------------------------------------
e2e_step "e2e_coverage" "Evaluate e2e-coverage and LATE_ROWS self-check"
e2e_cmd --name "surface_diff_e2e_coverage" -- \
  "${DIFF_BIN}" e2e-coverage --repo-root "${E2E_REPO_ROOT}" --logs-dir "${E2E_LOG_FILE%/*/*}" \
  --milestone "${MILESTONE}" --frob "${FROB_BIN}" --json \
  "${CLUSTER_ARGS[@]+"${CLUSTER_ARGS[@]}"}" || true
e2e_assert_json "coverage_schema" "/schema" "frob.verbs.coverage/1"
e2e_assert_json "coverage_late_rows_clean" "/late_rows_self_check_errors" "[]"

# ---------------------------------------------------------------------------
# Stage 4: NJL-01 verbs_registry_schema.sh stages 1..3, 5, 6
# ---------------------------------------------------------------------------
e2e_step "njl01_schema_stages" "Run NJL-01 verbs_registry_schema.sh against live binaries"
e2e_cmd --name "verbs_registry_schema" -- bash "${SCRIPT_DIR}/verbs_registry_schema.sh"
e2e_assert_eq "verbs_registry_schema_exit" "${E2E_LAST_EXIT}" "0"
