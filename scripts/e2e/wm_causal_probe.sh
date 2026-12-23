#!/usr/bin/env bash
# e2e: bead=frob-wm-causal-selection-ul3ne milestone=M1 labels=worldmodel,verbs seed=1 timeout_s=600 needs=cpu
# Offline causal selection and receipt checks. This data does not exercise the Nexar pilot.
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"
e2e_init wm_causal_probe frob-wm-causal-selection-ul3ne "$@"
if [ "${E2E_DRY_RUN:-0}" = "1" ] || [ ! -x "${FROB_BIN}" ]; then
  e2e_skip "dry run or frob binary unavailable"
  exit 77
fi

e2e_step causal_inputs "Create a four-channel latent cache with a known response to the fitted head"
e2e_cmd --name causal_inputs -- python3 -c '
import json
from pathlib import Path
latents, targets = [], []
for i in range(32):
    v = -4 + 8 * i / 31
    n1, n2 = (i * 7 % 11) * .01, (i * 13 % 17) * .01
    latents.append([.8 * v + n1, -.4 * v + n2, n1, n2])
    targets.append(v)
data = dict(latents=latents, targets=targets)
Path("cache.json").write_text(json.dumps(data))
Path("constant.json").write_text(json.dumps(dict(data, deltas=[1, 1], target_slope=0)))
Path("tiny.json").write_text(json.dumps(dict(data,
    deltas=[-1e-9, 0, 1e-9], target_slope=-.5, slope_tolerance=.01)))
Path("fitted.json").write_text(json.dumps(dict(layer="encoder.layer.39",
    weights=[-.5, .25, 0, 0], intercept=0)))
'
causal=(env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/meter.db" "${FROB_BIN}" --no-daemon --json
  wm probe-latent badas3-test --mode causal)
probe=("${causal[@]}" --cache "${E2E_WORK_DIR}/cache.json")
fitted=(--probe "${E2E_WORK_DIR}/fitted.json")

e2e_step preflight "Reject mistyped methods, mismatched layers, excessive draws and missing protocols"
e2e_expect_refusal FROB-REF-802 3 -- "${probe[@]}" "${fitted[@]}" --key repaired --methods leacce
e2e_assert_json invalid_method /refusal/pointer /methods
e2e_expect_refusal FROB-REF-802 3 -- "${probe[@]}" "${fitted[@]}" --key wrong-layer --tap encoder.layer.9
e2e_assert_json inconsistent_layer /refusal/pointer /tap
e2e_expect_refusal FROB-REF-802 3 -- "${probe[@]}" "${fitted[@]}" --key too-many --random-controls 257
e2e_assert_json too_many_controls /refusal/pointer /random_controls
e2e_expect_refusal FROB-REF-802 3 -- "${probe[@]}" "${fitted[@]}" --key missing --protocol absent.md
e2e_assert_json missing_protocol /refusal/pointer /protocol

e2e_step contrast "Reject identical doses and recover the same slope at a much smaller scale"
e2e_expect_refusal FROB-REF-802 3 -- "${causal[@]}" "${fitted[@]}" --key contrast --cache "${E2E_WORK_DIR}/constant.json"
e2e_assert_json constant_doses /refusal/pointer /deltas
e2e_cmd --name small_contrast -- "${causal[@]}" "${fitted[@]}" --key contrast --cache "${E2E_WORK_DIR}/tiny.json"
e2e_assert_json small_contrast_verdict /result/causal/causal_verdict_pass true
e2e_assert_eq small_contrast_slope "$(jq -r '
  .result.causal.observed_slope | . > -0.51 and . < -0.49
' "${E2E_LAST_STDOUT}")" true

e2e_step joint "Reuse the rejected key for a valid joint experiment and identify its protocol"
e2e_cmd --name joint -- "${probe[@]}" "${fitted[@]}" --key repaired --tap encoder.layer.39 \
  --methods leace,interchange --random-controls 4 --protocol "${E2E_REPO_ROOT}/docs/pilots/PILOT-WMPROBE-01.md"
e2e_assert_json verdict /result/causal/causal_verdict_pass true
e2e_assert_json draws /result/causal/random_controls_run 4
e2e_assert_json layer /result/causal/tap encoder.layer.39
e2e_assert_json protocol /result/causal/pilot_id PILOT-WMPROBE-01
e2e_assert_json offline /result/execution_authorized false
e2e_assert_eq protocol_digest "$(jq -r '.result.causal.protocol_blake3 // "" | test("^blake3:[0-9a-f]{64}$")' "${E2E_LAST_STDOUT}")" true

e2e_step subsets "Report just the requested measurements and withhold the joint verdict"
e2e_cmd --name leace -- "${probe[@]}" --key leace --methods leace --random-controls 4
e2e_assert_eq erasure_only "$(jq -r '
  .result.causal | (.random_controls_run == 4) and (.r2_before > 0.99) and (.r2_after_leace < 0.01)
  and (has("observed_slope") or has("causal_verdict_pass") or has("protocol_blake3") | not)
' "${E2E_LAST_STDOUT}")" true
e2e_cmd --name interchange -- "${probe[@]}" "${fitted[@]}" --key interchange --methods interchange
e2e_assert_eq interchange_only "$(jq -r '
  .result.causal | (.random_controls_run == 0) and (.observed_slope > -0.51) and (.observed_slope < -0.49)
  and (has("r2_after_leace") or has("causal_verdict_pass") or has("protocol_blake3") | not)
' "${E2E_LAST_STDOUT}")" true
