#!/usr/bin/env bash
# e2e: bead=VERBS-wm milestone=M0 labels=tether,verbs,worldmodel gates=GATE-TETHER-02,GATE-WM-01 seed=1 timeout_s=600 needs=cpu plants=alias,missing-row,renamed-field
#
# End-to-end conformance verification for verb cluster `wm` (VERBS-wm, WP-83):
#   1. Verifies all 10 `wm.*` rows in `frob capabilities --verb wm.<v> --json`
#      (exact kind, tier, first_milestone, capabilities).
#   2. Verifies `frob wm <v> --help --json` matches `fixtures/golden/verbs/wm/<v>.help.json`
#      byte-for-byte (D0).
#   3. Verifies misspelt flags return `FROB-REF-802` (exit 3) on every `wm` verb.
#   4. Executes the live `wm.audit-physics` example over the 12-scenario suite.
#   5. Runs `cargo test -p frob-verbs --all-features --test cluster_wm`.
#   6. Supports planted controls: `alias`, `missing-row`, `renamed-field`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "verbs_wm" "VERBS-wm" "$@"
e2e_gate "GATE-TETHER-02"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] verbs_wm.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
REGISTRY="${E2E_REPO_ROOT}/registries/verbs.toml"
GOLDEN_DIR="${E2E_REPO_ROOT}/fixtures/golden/verbs/wm"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-verbs-wm-e2e}}"
mkdir -p "${TARGET_DIR}"

if [ ! -x "${FROB_BIN}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
fi

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "alias"; then
  e2e_step "plant_alias" "Plant a retired alias verb into a scratch registry copy (RL-03)"
  PLANT_REG="${E2E_WORK_DIR}/verbs_alias.toml"
  cp "${REGISTRY}" "${PLANT_REG}"
  cat >> "${PLANT_REG}" <<'TOML'

[[verb]]
name = "autopsy.fork"
cluster = "wm"
kind = "read"
tier = "S"
capabilities = ["wm:run"]
input_schema = "frob.wm.load.in/1"
output_schema = "frob.wm.load.out/1"
refusals = ["FROB-REF-512"]
idempotent = true
cost_model = "static: planted alias check"
first_milestone = "M0"
task_clusters = ["wm-audit"]
examples = ["frob autopsy fork --json"]
purpose = "Planted retired alias spelling for VERBS-wm."
use_when = "Negative control only."
owner = "frob-worldmodel"
TOML
  e2e_cmd --name "registry_check_alias" -- \
    env "FROB_VERBS_REGISTRY=${PLANT_REG}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo check --offline -j 1 -p frob-verbs --manifest-path "${MANIFEST}"
  e2e_assert_eq "registry_check_exit_zero_alias" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-row"; then
  e2e_step "plant_missing_row" "Plant a scratch registry missing wm.render-set"
  PLANT_REG="${E2E_WORK_DIR}/verbs_missing_row.toml"
  python3 - "${REGISTRY}" "${PLANT_REG}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
marker = '\n[[verb]]\nname = "wm.render-set"\n'
idx = text.index(marker)
nxt = text.find("\n[[", idx + len(marker))
stripped = text[:idx] if nxt == -1 else text[:idx] + text[nxt:]
Path(sys.argv[2]).write_text(stripped, encoding="utf-8")
PY
  e2e_cmd --name "cluster_wm_ten_rows_missing-row" -- \
    env "FROB_VERBS_REGISTRY=${PLANT_REG}" "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo test --offline -j 1 -p frob-verbs --test cluster_wm rows_present_exact_ten \
      --manifest-path "${MANIFEST}"
  e2e_assert_eq "cluster_wm_ten_rows_exit_zero_missing-row" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 0: Ensure frob binary is built
# ---------------------------------------------------------------------------
e2e_step "build_frob" "Ensure frob CLI binary is available"
if [ ! -x "${FROB_BIN}" ]; then
  e2e_cmd --name "cargo_build_frob" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
fi
e2e_assert_file "frob_bin_exists" "${FROB_BIN}"

if e2e_plant "renamed-field"; then
  e2e_step "plant_renamed_field" "Plant a renamed output property in a scratch golden help snapshot"
  ACTUAL_HELP="${E2E_WORK_DIR}/load_actual.help.json"
  PLANT_GOLDEN="${E2E_WORK_DIR}/load_renamed.help.json"
  e2e_cmd --name "help_load_for_plant" -- "${FROB_BIN}" wm load --help --json
  cp "${E2E_LAST_STDOUT}" "${ACTUAL_HELP}"
  python3 - "${GOLDEN_DIR}/load.help.json" "${PLANT_GOLDEN}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
assert '"model_weight_id"' in text, "expected model_weight_id in load.help.json"
Path(sys.argv[2]).write_text(
    text.replace('"model_weight_id"', '"model_weight_id_renamed"', 1),
    encoding="utf-8",
)
PY
  e2e_cmd --name "golden_snapshot_diff_renamed-field" -- cmp -s "${PLANT_GOLDEN}" "${ACTUAL_HELP}"
  e2e_assert_eq "golden_snapshot_byte_identical_renamed-field" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Capabilities, D0 golden help snapshots, and 802 misspelt flags
# ---------------------------------------------------------------------------
e2e_step "capabilities_and_golden_help" "Verify all 10 wm verbs against capabilities, golden help JSON, and 802 refusals"

for verb in load infer audit-physics probe-latent export-audit rollout dream-vs-referee decode-check head-refine render-set; do
  case "${verb}" in
    load)              kind="mutate"; tier="S"; milestone="M0" ;;
    infer)             kind="run";    tier="F"; milestone="M0" ;;
    audit-physics)     kind="run";    tier="F"; milestone="M0" ;;
    probe-latent)      kind="run";    tier="F"; milestone="M0" ;;
    export-audit)      kind="run";    tier="S"; milestone="M0" ;;
    rollout)           kind="run";    tier="F"; milestone="M6" ;;
    dream-vs-referee)  kind="run";    tier="F"; milestone="M1" ;;
    decode-check)      kind="run";    tier="F"; milestone="M2" ;;
    head-refine)       kind="run";    tier="F"; milestone="M2" ;;
    render-set)        kind="run";    tier="F"; milestone="M2" ;;
  esac
  name="wm.${verb}"
  safe="${verb//-/_}"

  e2e_cmd --name "cap_${safe}" -- "${FROB_BIN}" capabilities --verb "${name}" --json
  e2e_assert_json "cap_${safe}_ok" "/ok" "true"
  e2e_assert_json "cap_${safe}_verb" "/result/capabilities/0/verb" "${name}"
  e2e_assert_json "cap_${safe}_kind" "/result/capabilities/0/kind" "${kind}"
  e2e_assert_json "cap_${safe}_tier" "/result/capabilities/0/tier" "${tier}"
  e2e_assert_json "cap_${safe}_milestone" "/result/capabilities/0/first_milestone" "${milestone}"

  e2e_cmd --name "help_${safe}" -- "${FROB_BIN}" wm "${verb}" --help --json
  e2e_assert_json "help_${safe}_ok" "/ok" "true"
  e2e_assert_json "help_${safe}_entry" "/result/entry/name" "${name}"

  golden="${GOLDEN_DIR}/${verb}.help.json"
  e2e_assert_file "golden_${safe}_exists" "${golden}"
  actual="${E2E_WORK_DIR}/${verb}.actual.help.json"
  cp "${E2E_LAST_STDOUT}" "${actual}"
  e2e_cmd --name "golden_cmp_${safe}" -- cmp -s "${golden}" "${actual}"
  e2e_assert_eq "golden_match_${safe}" "${E2E_LAST_EXIT}" "0"

  example="$(e2e_get --file "${actual}" /result/examples/0)"
  IFS=' ' read -r -a argv <<< "${example}"
  e2e_assert_eq "example_prefix_${safe}" "${argv[0]} ${argv[1]} ${argv[2]}" "frob wm ${verb}"
  e2e_expect_refusal FROB-REF-802 3 -- "${FROB_BIN}" "${argv[@]:1}" --misspelt-parameter
done

# ---------------------------------------------------------------------------
# Step 2: Live wm.audit-physics execution over the 12-scenario suite
# ---------------------------------------------------------------------------
e2e_step "live_audit_physics_example" "Execute live frob wm audit-physics over the 12-scenario suite"
e2e_cmd --name "wm_audit_physics_live" -- \
  "${FROB_BIN}" wm audit-physics wm:0000 \
    --clips "${E2E_REPO_ROOT}/fixtures/wm/nexar_12_scenarios/suite.toml" \
    --mu 0.85 --key wma-e2e-1 --json
e2e_assert_json "wm_audit_physics_ok" "/ok" "true"
e2e_assert_json "wm_audit_physics_scenarios" "/result/scenario_count" "12"

# ---------------------------------------------------------------------------
# Step 3: Rust unit & live-handler conformance suite (`cluster_wm`)
# ---------------------------------------------------------------------------
e2e_step "cluster_wm_unit_tests" "Run cargo test -p frob-verbs --test cluster_wm"
e2e_cmd --name "cargo_test_cluster_wm" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --offline -j 1 -p frob-verbs --test cluster_wm \
    --manifest-path "${MANIFEST}"
e2e_assert_eq "cluster_wm_tests_exit_zero" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 4: Live negative control (renamed output field caught as breaking)
# ---------------------------------------------------------------------------
e2e_step "negative_control_renamed_field" "Verify a planted renamed output property is caught as breaking (GATE-TETHER-02)"
PLANT_GOLDEN_NC="${E2E_WORK_DIR}/load_renamed_nc.help.json"
python3 - "${GOLDEN_DIR}/load.help.json" "${PLANT_GOLDEN_NC}" <<'PY'
import sys
from pathlib import Path

text = Path(sys.argv[1]).read_text(encoding="utf-8")
assert '"model_weight_id"' in text, "expected model_weight_id in load.help.json"
Path(sys.argv[2]).write_text(
    text.replace('"model_weight_id"', '"model_weight_id_renamed"', 1),
    encoding="utf-8",
)
PY
e2e_expect_caught "renamed_field_breaking" -- cmp -s "${PLANT_GOLDEN_NC}" "${E2E_WORK_DIR}/load.actual.help.json"

# ---------------------------------------------------------------------------
# Step 5: MCP server parity placeholder (BD-023)
# ---------------------------------------------------------------------------
e2e_step "mcp_parity_note" "Record BD-023 prerequisite for live frob-mcp server parity"
e2e_skip "BD-023 supplies live frob-mcp server parity; 1:1 wm_* tool names and <=7 task-cluster bounds verified by cluster_wm"
