#!/usr/bin/env bash
# e2e: bead=VERBS-wm milestone=M0 labels=tether,verbs,worldmodel gates=GATE-TETHER-02,GATE-WM-01 seed=1 timeout_s=600 needs=cpu plants=alias,missing-row,renamed-field
#
# End-to-end conformance verification for verb cluster `wm` (VERBS-wm, WP-83):
#   1. Verifies all 10 `wm.*` rows in `frob capabilities --verb wm.<v> --json`
#      (exact kind, tier, first_milestone, capabilities).
#   2. Verifies `frob wm <v> --help --json` matches `fixtures/golden/verbs/wm/<v>.help.json`
#      byte-for-byte (D0), apart from the stack receipt, which names the build.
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

# stamp_golden GOLDEN ACTUAL OUT: the golden carrying the stack receipt of the actual answer.
stamp_golden() {
  local receipt
  receipt="$(e2e_get --file "$2" /evidence/stack_receipt)"
  sed -E "s/\"stack_receipt\":\"sr:[0-9a-f]{64}\"/\"stack_receipt\":\"${receipt}\"/" "$1" > "$3"
}

if e2e_plant "renamed-field"; then
  e2e_step "plant_renamed_field" "Plant a renamed output property in a scratch golden help snapshot"
  ACTUAL_HELP="${E2E_WORK_DIR}/load_actual.help.json"
  PLANT_GOLDEN="${E2E_WORK_DIR}/load_renamed.help.json"
  e2e_cmd --name "help_load_for_plant" -- "${FROB_BIN}" wm load --help --json
  cp "${E2E_LAST_STDOUT}" "${ACTUAL_HELP}"
  stamp_golden "${GOLDEN_DIR}/load.help.json" "${ACTUAL_HELP}" "${E2E_WORK_DIR}/load_stamped.help.json"
  python3 - "${E2E_WORK_DIR}/load_stamped.help.json" "${PLANT_GOLDEN}" <<'PY'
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
  stamped="${E2E_WORK_DIR}/${verb}.golden.help.json"
  stamp_golden "${golden}" "${actual}" "${stamped}"
  e2e_cmd --name "golden_cmp_${safe}" -- cmp -s "${stamped}" "${actual}"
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
# Step 2b: Live wm.rollout refusal & explicit diagnostic gym_loop verification
# ---------------------------------------------------------------------------
e2e_step "live_wm_rollout_gym" "Verify default wm.rollout FROB-REF-724 refusal, misspelled backend FROB-REF-802, and explicit diagnostic head/shield/task/arm/kinematic checks"
ZERO_HEAD="${E2E_WORK_DIR}/zero_head.safetensors"
BIASED_HEAD="${E2E_WORK_DIR}/biased_head.safetensors"
NONCONST_HEAD="${E2E_WORK_DIR}/nonconst_head.safetensors"
GEN_HEADS_PY="${E2E_WORK_DIR}/gen_rollout_heads.py"
cat > "${GEN_HEADS_PY}" <<'PY'
import json, struct, sys
from pathlib import Path

def write_st(path: Path, tensors: dict) -> None:
    buf = bytearray()
    header = {}
    for name, (shape, vals) in tensors.items():
        raw = struct.pack(f"<{len(vals)}d", *vals)
        start = len(buf)
        buf.extend(raw)
        header[name] = {"dtype": "F64", "shape": shape, "data_offsets": [start, len(buf)]}
    hbytes = json.dumps(header, separators=(",", ":"), sort_keys=True).encode("utf-8")
    pad = (8 - (len(hbytes) % 8)) % 8
    hbytes += b" " * pad
    path.write_bytes(struct.pack("<Q", len(hbytes)) + hbytes + bytes(buf))

write_st(Path(sys.argv[1]), {"head.weight": ([3, 4], [0.0] * 12)})
write_st(Path(sys.argv[2]), {"head.weight": ([3, 4], [0.0] * 12), "head.bias": ([3], [5.0, 0.0, 0.0])})
write_st(
    Path(sys.argv[3]),
    {
        "head.weight": (
            [3, 4],
            [
                0.25, -0.15, 0.12, -0.08,
                0.05, 0.05, 0.30, -0.10,
                -0.05, 0.05, -0.20, 0.15,
            ],
        )
    },
)
PY
python3 "${GEN_HEADS_PY}" "${ZERO_HEAD}" "${BIASED_HEAD}" "${NONCONST_HEAD}"

# Default CLI calls (no diagnostic backend env) must refuse FROB-REF-724 (exit 5) at /mechanism
# with no scored result and no successful model receipt.
wm_check_refusal() {
  local prefix="wm_rollout_$1"
  e2e_assert_eq "${prefix}_exit" "${E2E_LAST_EXIT}" "$2"
  e2e_assert_json "${prefix}_ok" "/ok" "false"
  e2e_assert_json "${prefix}_code" "/refusal/code" "$3"
  e2e_assert_json "${prefix}_ptr" "/refusal/pointer" "$4"
  python3 - "${E2E_LAST_STDOUT}" <<'PY'
import json, sys
from pathlib import Path

doc = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
if "result" in doc:
    raise SystemExit("refused wm.rollout emitted a result")
PY
}

e2e_expect_refusal FROB-REF-724 5 -- \
  env -u FROB_WM_ROLLOUT_BACKEND -u FROB_WM_RENDER_BACKEND \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${ZERO_HEAD}" --design ackermann-a --ticks 8 --key wmr-e2e-unavail-1 --json
wm_check_refusal unavail_1 5 FROB-REF-724 /mechanism

e2e_expect_refusal FROB-REF-724 5 -- \
  env -u FROB_WM_ROLLOUT_BACKEND -u FROB_WM_RENDER_BACKEND \
  "${FROB_BIN}" wm rollout nexar-1b \
    --head "${NONCONST_HEAD}" --design passenger-car --ticks 8 --key wmr-e2e-unavail-2 --json
wm_check_refusal unavail_2 5 FROB-REF-724 /mechanism

# Misspelled rollout backend must refuse FROB-REF-802 (exit 3) at /FROB_WM_ROLLOUT_BACKEND,
# never silently substituting another backend.
e2e_expect_refusal FROB-REF-802 3 -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=trck-a \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${ZERO_HEAD}" --design ackermann-a --ticks 8 --key wmr-e2e-typo-1 --json
wm_check_refusal typo 3 FROB-REF-802 /FROB_WM_ROLLOUT_BACKEND

# Explicit development/test diagnostic harness (`diagnostic-pooled`): preserves 8-tick zero (0)
# and biased (8) intervention checks, adds non-constant head, baseline vs residual arm, and
# distinct task comparisons while logging requested/actual source, backend, arm, task, exit,
# ticks, command digest, and constant-false authorization flags.
wm_check_diagnostic() {
  local prefix="wm_rollout_$1" task="$2" arm="$3"
  e2e_assert_eq "${prefix}_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "${prefix}_ok" "/ok" "true"
  e2e_assert_json "${prefix}_req_model" "/result/requested_model" "wm:0000"
  e2e_assert_json "${prefix}_model_source" "/result/model_source" "diagnostic-token"
  e2e_assert_json "${prefix}_backend" "/result/inference_backend" "diagnostic-pooled-none"
  e2e_assert_json "${prefix}_diag" "/result/diagnostic_mode" "true"
  e2e_assert_json "${prefix}_audit" "/result/audit_source" "kinematic-audit"
  e2e_assert_json "${prefix}_task" "/result/task" "$task"
  e2e_assert_json "${prefix}_arm" "/result/arm" "$arm"
  e2e_assert_json "${prefix}_ticks" "/result/ticks_completed" "8"
  e2e_assert_json "${prefix}_renderer" "/result/renderer" "kinematic-gym"
  e2e_assert_json "${prefix}_reality" "/evidence/reality" "no-claim"
  e2e_assert_json "${prefix}_auth_exec" "/result/execution_authorized" "false"
  e2e_assert_json "${prefix}_auth_hw" "/result/hardware_safety_signoff" "false"
  e2e_assert_json "${prefix}_auth_s2r" "/result/sim_to_real_certified" "false"
  e2e_assert_json "${prefix}_warn" "/warnings/0/code" "diagnostic-mode"
}

e2e_cmd --name "wm_rollout_ackermann_zero" -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${ZERO_HEAD}" --design ackermann-a --task lane-keep --arm residual \
    --ticks 8 --key wmr-e2e-zero --json
wm_check_diagnostic zero lane-keep residual
e2e_assert_json "wm_rollout_zero_interventions" "/result/shield_interventions" "0"
e2e_assert_json "wm_rollout_zero_profile" "/result/design_profile" "zoo-ackermann"
e2e_assert_json "wm_rollout_zero_lawful" "/result/physically_lawful" "true"
e2e_assert_json "wm_rollout_zero_no_collision" "/result/collision_occurred" "false"
ZERO_DIGEST="$(e2e_get /result/command_stream_digest)"
e2e_step "wm_rollout_zero_summary" "requested=wm:0000 source=diagnostic-token backend=diagnostic-pooled-none renderer=kinematic-gym arm=residual task=lane-keep exit=0 ticks=8 digest=${ZERO_DIGEST} auth=false/false/false reality=no-claim"

e2e_cmd --name "wm_rollout_passenger_biased" -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${BIASED_HEAD}" --design passenger-car --task lane-keep --arm residual \
    --ticks 8 --key wmr-e2e-bias --json
wm_check_diagnostic bias lane-keep residual
e2e_assert_json "wm_rollout_bias_interventions" "/result/shield_interventions" "8"
e2e_assert_json "wm_rollout_bias_profile" "/result/design_profile" "passenger-car"
BIAS_DIGEST="$(e2e_get /result/command_stream_digest)"
e2e_step "wm_rollout_bias_summary" "requested=wm:0000 source=diagnostic-token backend=diagnostic-pooled-none renderer=kinematic-gym arm=residual task=lane-keep exit=0 ticks=8 interventions=8 digest=${BIAS_DIGEST} auth=false/false/false"

e2e_cmd --name "wm_rollout_nonconst_residual" -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${NONCONST_HEAD}" --design ackermann-a --task lane-keep --arm residual \
    --ticks 8 --key wmr-e2e-nc-res --json
wm_check_diagnostic nc_res lane-keep residual
NC_RES_DIGEST="$(e2e_get /result/command_stream_digest)"

e2e_cmd --name "wm_rollout_nonconst_baseline" -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${NONCONST_HEAD}" --design ackermann-a --task lane-keep --arm baseline \
    --ticks 8 --key wmr-e2e-nc-base --json
wm_check_diagnostic nc_base lane-keep baseline
NC_BASE_DIGEST="$(e2e_get /result/command_stream_digest)"

e2e_cmd --name "wm_rollout_nonconst_obstacle_task" -- \
  env -u FROB_WM_RENDER_BACKEND FROB_WM_ROLLOUT_BACKEND=diagnostic-pooled \
  "${FROB_BIN}" wm rollout wm:0000 \
    --head "${NONCONST_HEAD}" --design ackermann-a --task obstacle-avoid --arm residual \
    --ticks 8 --key wmr-e2e-nc-obs --json
wm_check_diagnostic nc_obs obstacle-avoid residual
NC_OBS_DIGEST="$(e2e_get /result/command_stream_digest)"

python3 - "${ZERO_DIGEST}" "${NC_RES_DIGEST}" "${NC_BASE_DIGEST}" "${NC_OBS_DIGEST}" <<'PY'
import sys
zero_d, nc_res_d, nc_base_d, nc_obs_d = sys.argv[1:5]
assert nc_res_d != zero_d, f"non-constant head residual matched zero head (head bypass): {nc_res_d}"
assert nc_res_d != nc_base_d, f"non-constant head residual matched baseline arm: {nc_res_d}"
assert nc_base_d == zero_d, f"baseline arm {nc_base_d} did not match zero-residual control {zero_d}"
assert nc_obs_d != nc_res_d, f"obstacle-avoid task matched lane-keep task: {nc_obs_d}"
PY
e2e_step "wm_rollout_nonconst_summary" "requested=wm:0000 source=diagnostic-token backend=diagnostic-pooled-none residual_digest=${NC_RES_DIGEST} baseline_digest=${NC_BASE_DIGEST} obstacle_task_digest=${NC_OBS_DIGEST} exit=0 ticks=8 auth=false/false/false reality=no-claim"

BROWSER_PROBE_LOG="${E2E_WORK_DIR}/browser_probe.log"
if command -v node >/dev/null 2>&1 && node --input-type=module -e "import { launch } from '${E2E_REPO_ROOT}/viewer/build/browser.mjs'; const s = await launch('chromium', { runnerMode: 'off' }); await s.close();" >"${BROWSER_PROBE_LOG}" 2>&1; then
  e2e_cmd --name "wm_webgl2_gym_loop_synthetic" -- \
    node "${E2E_REPO_ROOT}/tools/wm_render/gym_loop.mjs" --mode synthetic --ticks 3
  e2e_assert_eq "wm_webgl2_gym_loop_exit" "${E2E_LAST_EXIT}" "0"
  e2e_assert_json "wm_webgl2_gym_loop_ticks" "/ticks_completed" "3"
  e2e_assert_json "wm_webgl2_gym_loop_net" "/network_requests" "0"
  e2e_assert_json "wm_webgl2_gym_loop_errs" "/console_errors" "0"
else
  e2e_skip "live WebGL2 gym_loop browser check skipped: pinned headless Chromium unavailable on this host"
fi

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
# Step 5: Live cross-surface MCP parity (`frob-surface-diff` + `frob-mcp`)
# ---------------------------------------------------------------------------
e2e_step "live_mcp_parity_wm" "Verify live CLI <-> MCP parity for cluster wm over stdio and loopback HTTP via frob-surface-diff"

WM_MCP_BIN="${FROB_MCP_BIN:-}"
if [ -z "${WM_MCP_BIN}" ] || [ ! -x "${WM_MCP_BIN}" ]; then
  WM_MCP_BIN="${TARGET_DIR}/debug/frob-mcp"
fi
if [ ! -x "${WM_MCP_BIN}" ]; then
  e2e_cmd --name "cargo_build_frob_mcp" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-mcp --bin frob-mcp
fi
e2e_assert_file "frob_mcp_bin_exists" "${WM_MCP_BIN}"

WM_DIFF_BIN="${FROB_SURFACE_DIFF_BIN:-}"
if [ -z "${WM_DIFF_BIN}" ] || [ ! -x "${WM_DIFF_BIN}" ]; then
  WM_DIFF_BIN="${TARGET_DIR}/debug/frob-surface-diff"
fi
if [ ! -x "${WM_DIFF_BIN}" ]; then
  e2e_cmd --name "cargo_build_frob_surface_diff" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-conformance --bin frob-surface-diff
fi
e2e_assert_file "frob_surface_diff_bin_exists" "${WM_DIFF_BIN}"

e2e_cmd --name "wm_surface_diff_parity_stdio" -- \
  "${WM_DIFF_BIN}" parity --cluster wm --milestone M0 \
    --frob "${FROB_BIN}" --frob-mcp "${WM_MCP_BIN}" --json
e2e_assert_eq "wm_parity_stdio_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_parity_stdio_schema" "/schema" "frob.verbs.parity/1"
e2e_assert_json "wm_parity_stdio_registry" "/registry" "10"
e2e_assert_json "wm_parity_stdio_cli" "/cli" "10"
e2e_assert_json "wm_parity_stdio_mcp" "/mcp" "10"
e2e_assert_json "wm_parity_stdio_missing_cli" "/missing_cli" "[]"
e2e_assert_json "wm_parity_stdio_missing_mcp" "/missing_mcp" "[]"
e2e_assert_json "wm_parity_stdio_extra_cli" "/extra_cli" "[]"
e2e_assert_json "wm_parity_stdio_extra_mcp" "/extra_mcp" "[]"
e2e_assert_json "wm_parity_stdio_field_diffs" "/field_diffs" "[]"
e2e_assert_json "wm_parity_stdio_behaviour_diffs" "/behaviour_diffs" "[]"

WM_MCP_PORT_FILE="${E2E_WORK_DIR}/wm_mcp_http_port"
WM_MCP_HTTP_LOG="${E2E_WORK_DIR}/wm_mcp_http.log"
"${WM_MCP_BIN}" --http 127.0.0.1:0 --clusters all --port-file "${WM_MCP_PORT_FILE}" >"${WM_MCP_HTTP_LOG}" 2>&1 &
WM_MCP_HTTP_PID=$!
_verbs_wm_cleanup_http() {
  local rc=$?
  if [ -n "${WM_MCP_HTTP_PID:-}" ]; then
    kill "${WM_MCP_HTTP_PID}" 2>/dev/null || true
    wait "${WM_MCP_HTTP_PID}" 2>/dev/null || true
    WM_MCP_HTTP_PID=""
  fi
  set +e
  (exit "${rc}")
  _e2e_finish
}
trap _verbs_wm_cleanup_http EXIT

WM_WAIT=0
while [ ! -s "${WM_MCP_PORT_FILE}" ] && [ "${WM_WAIT}" -lt 50 ]; do
  sleep 0.1
  WM_WAIT=$((WM_WAIT + 1))
done
e2e_assert_file "wm_mcp_http_port_ready" "${WM_MCP_PORT_FILE}"
WM_MCP_HTTP_ADDR="$(cat "${WM_MCP_PORT_FILE}")"

e2e_cmd --name "wm_surface_diff_parity_http" -- \
  "${WM_DIFF_BIN}" parity --cluster wm --milestone M0 \
    --frob "${FROB_BIN}" --mcp-url "http://${WM_MCP_HTTP_ADDR}/mcp" --json
e2e_assert_eq "wm_parity_http_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_parity_http_mcp" "/mcp" "10"
e2e_assert_json "wm_parity_http_field_diffs" "/field_diffs" "[]"
e2e_assert_json "wm_parity_http_behaviour_diffs" "/behaviour_diffs" "[]"

kill "${WM_MCP_HTTP_PID}" 2>/dev/null || true
wait "${WM_MCP_HTTP_PID}" 2>/dev/null || true
WM_MCP_HTTP_PID=""
trap _e2e_finish EXIT

e2e_cmd --name "wm_surface_diff_snapshot_check" -- \
  "${WM_DIFF_BIN}" snapshot --check --cluster wm --frob "${FROB_BIN}" --json
e2e_assert_eq "wm_snapshot_check_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_snapshot_check_diffs" "/diffs" "0"
