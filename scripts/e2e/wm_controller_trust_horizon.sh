#!/usr/bin/env bash
# e2e: bead=UWM-03 milestone=M1 labels=worldmodel,reflex,sensorium seed=1 timeout_s=600 needs=cpu plants=rgb-permutation,hidden-counter
#
# Fixture and endpoint scoring phases of the partial UWM-03 harness.
#   0. Score known trajectory mixtures with the built CLI (--score-only runs just this phase).
#   1. Runs the `frob-worldmodel` controller integration target (`--test controller`) on a
#      deterministic 200-tick numbered multimodal fixture (stride 1 and stride 2 at 8 Hz vision /
#      100 Hz control), exercising continuous, uninterrupted fresh-key repeat, odd-split, save at
#      tick 80 + fresh restore, RGB-only permutation (features fixed), and missing-counter controls.
#   2. Validates structured JSON telemetry (first divergence, source, pad policy, stride, ordered
#      frame digests, state & command digests, constant-false authorization flags, reality=no-claim)
#      and verifies zero raw frame payloads appear in logs.
#   3. Records skipped full-UWM-03 phases (causal receipt, task list, real clips, GATE-WM-01 tier).
#   4. Supports planted negative controls (`--verify-plants`): `rgb-permutation`, `hidden-counter`.
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wm_controller_trust_horizon" "UWM-03" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] wm_controller_trust_horizon.sh (fixture phase, frob-2nq39)\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

if [ "${1:-}" = "--score-only" ] || [ -z "${E2E_PLANT_FAILURE:-}" ]; then
  e2e_step "expected_fde" "Condition endpoint errors on trajectories still covering the horizon"
  if [ ! -x "${FROB_BIN}" ]; then
    e2e_skip "endpoint scoring requires the frob CLI"
    if [ "${1:-}" = "--score-only" ]; then exit 77; fi
  else
    e2e_cmd --name scoring_inputs -- python3 -c '
import json
from pathlib import Path
reference = [[0,0,0], [10,0,1], [20,0,2], [30,0,3]]
for name, p in [("ordinary", 0.25), ("rare", 2**-50), ("zero", 0)]:
    paths = [
        dict(probability=1-4*p, waypoints=reference[:2]),
        dict(probability=p, waypoints=reference[:2] + [[20,1,2]]),
        dict(probability=3*p, waypoints=reference[:2] + [[20,3,2]]),
    ]
    Path(name + ".json").write_text(json.dumps(dict(referee=reference, candidates=paths)))
grid = [dict(probability=0.25, waypoints=[[5*i, 0, i/2] for i in range(7)]),
        dict(probability=0.75, waypoints=[[0, 6*i, i] for i in range(4)])]
Path("grid.json").write_text(json.dumps(dict(referee=reference, candidates=grid)))
'
    for mix in ordinary rare zero; do
      e2e_cmd --name "score_${mix}" -- env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/score.db" \
        "${FROB_BIN}" --no-daemon --json wm dream-vs-referee badas3-test \
        --clips "${E2E_WORK_DIR}/${mix}.json" --horizons 1,2,3 --key "score-${mix}"
      expected=2.5
      if [ "${mix}" = zero ]; then expected=2; fi
      e2e_assert_json "${mix}_min" /result/per_horizon/1/best_of_k_fde_m 1
      e2e_assert_json "${mix}_expected" /result/per_horizon/1/expected_fde_m "${expected}"
      e2e_assert_json "${mix}_uncovered" /result/per_horizon/2/status not-predicted
      e2e_assert_json "${mix}_unauthorized" /result/execution_authorized false
    done

    e2e_step "sample_times" "Compare the same straight motion sampled at 1 and 2 Hz"
    e2e_cmd --name score_grid -- env -u FROB_SESSION "FROB_STORE=${E2E_WORK_DIR}/score.db" \
      "${FROB_BIN}" --no-daemon --json wm dream-vs-referee badas3-test \
      --clips "${E2E_WORK_DIR}/grid.json" --horizons 0.5,1.5,2,3,4 --tol-m 1 --key score-grid
    e2e_assert_json grid_trust /result/trust_horizon_s 3
    e2e_assert_json grid_resolution /result/per_horizon/0/status label-limited
    e2e_assert_json grid_interpolation /result/per_horizon/1/interpolation linear
    e2e_assert_json grid_ade /result/per_horizon/1/ade_m 0
    e2e_assert_json grid_fde /result/per_horizon/1/best_of_k_fde_m 0
    e2e_assert_json grid_heading /result/per_horizon/1/heading_error_rad 0
    e2e_assert_json grid_speed /result/per_horizon/1/speed_error_mps 0
    e2e_assert_json grid_mean_speed /result/per_horizon/1/expected_speed_error_mps 3
    e2e_assert_json grid_uncovered /result/per_horizon/4/status not-predicted
  fi
  if [ "${1:-}" = "--score-only" ]; then exit 0; fi
fi

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-wm-controller-e2e}}"
mkdir -p "${TARGET_DIR}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "rgb-permutation"; then
  e2e_step "plant_rgb_permutation" "Plant RGB-only permutation with feature observations fixed"
  e2e_cmd --name "controller_plant_rgb-permutation" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_E2E_PLANT_RGB_PERMUTATION=1" \
    cargo test --offline -j 1 -p frob-worldmodel --test controller \
      controller_fixture_rgb_permutation_plant_control --manifest-path "${MANIFEST}" -- --nocapture
  e2e_assert_eq "controller_rgb-permutation_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "hidden-counter"; then
  e2e_step "plant_hidden_counter" "Plant missing cadence counter across tick-80 checkpoint restore"
  e2e_cmd --name "controller_plant_hidden-counter" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_E2E_PLANT_HIDDEN_COUNTER=1" \
    cargo test --offline -j 1 -p frob-worldmodel --test controller \
      controller_fixture_hidden_counter_plant_control --manifest-path "${MANIFEST}" -- --nocapture
  e2e_assert_eq "controller_hidden-counter_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: Run deterministic 200-tick multimodal fixture integration target
# ---------------------------------------------------------------------------
e2e_step "fixture_controller" "Run 200-tick numbered RGB+feature fixture through controller & backend boundary (stride 1 & 2)"
FIXTURE_REPORT="${E2E_WORK_DIR}/controller_fixture_report.json"
e2e_cmd --name "cargo_test_controller_fixture" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_WM_CONTROLLER_FIXTURE_REPORT=${FIXTURE_REPORT}" \
  cargo test --offline -j 1 -p frob-worldmodel --test controller \
    --manifest-path "${MANIFEST}" -- --nocapture
e2e_assert_eq "controller_fixture_exit_zero" "${E2E_LAST_EXIT}" "0"
e2e_assert_file "controller_fixture_report_written" "${FIXTURE_REPORT}"

# ---------------------------------------------------------------------------
# Step 2: Validate structured telemetry, digests, auth flags, and no raw frames
# ---------------------------------------------------------------------------
e2e_step "verify_fixture_report" "Validate digests, cadence, divergence checks, and zero raw frame payloads"
VERIFY_SUMMARY="${E2E_WORK_DIR}/verify_summary.txt"
VERIFY_PY="${E2E_WORK_DIR}/verify_fixture_report.py"
# The checker is written to a file first: e2e_cmd runs its child with a null stdin, so a
# here-document piped into `python3 -` would run an empty program and pass without checking.
cat > "${VERIFY_PY}" <<'PY'
import json
import sys
from pathlib import Path

report_path = Path(sys.argv[1])
summary_path = Path(sys.argv[2])
raw = report_path.read_text(encoding="utf-8")
data = json.loads(raw)

assert data["schema"] == "frob.wm.controller_fixture_report/1", data["schema"]
assert data["bead"] == "frob-2nq39", data["bead"]
assert data["phase"] == "fixture-only", data["phase"]
assert data["reality"] == "no-claim", data["reality"]
assert data["ticks"] == 200, data["ticks"]

auth = data["authorization"]
assert auth["execution_authorized"] is False
assert auth["hardware_safety_signoff"] is False
assert auth["sim_to_real_certified"] is False

# Guard against raw pixel arrays leaking into structured telemetry.
assert "pixels" not in raw and "rgba_b64" not in raw, "raw frame payload key leaked into report"
assert len(raw) < 16384, f"report unexpectedly large ({len(raw)} bytes); check for raw payload leak"

runs = {r["stride"]: r for r in data["runs"]}
assert set(runs.keys()) == {1, 2}, f"expected strides 1 and 2, got {sorted(runs.keys())}"

lines = []
for stride in (1, 2):
    r = runs[stride]
    assert r["pad_policy"] == "repeat-first"
    assert r["frame_source"].startswith("fixture:synthetic:")
    assert r["controller_id"].startswith("ctrl:")
    assert r["first_divergence_repeat"] is None
    assert r["first_divergence_split"] is None
    assert r["first_divergence_restored"] is None
    assert r["first_divergence_rgb_perm"] is not None
    assert r["first_divergence_hidden_counter"] is not None
    assert r["command_stream_digest"] == r["repeat_command_digest"]
    assert r["command_stream_digest"] == r["split_command_digest"]
    assert r["command_stream_digest"] == r["restored_command_digest"]
    assert r["command_stream_digest"] != r["permuted_command_digest"]
    assert len(r["ordered_frame_digests"]) == 4
    for d in r["ordered_frame_digests"]:
        assert len(d) == 64, f"expected 64-hex digest, got {d!r}"
    if stride == 2:
        assert r["inference_count"] == 8, f"8 Hz stride-2 / 100 Hz over 200 ticks must run 8 inferences, got {r['inference_count']}"
        assert r["first_divergence_rgb_perm"] == 50, r["first_divergence_rgb_perm"]
    lines.append(
        f"stride={stride} source={r['frame_source']} pad={r['pad_policy']} "
        f"inferences={r['inference_count']} first_div_restored=none "
        f"first_div_rgb_perm={r['first_divergence_rgb_perm']} "
        f"first_div_hidden_counter={r['first_divergence_hidden_counter']} "
        f"state80={r['state_digest_at_80'][:16]} state200={r['final_state_digest'][:16]} "
        f"cmd={r['command_stream_digest'][:16]} perm_cmd={r['permuted_command_digest'][:16]} "
        f"frame_digests={','.join(d[:12] for d in r['ordered_frame_digests'])}"
    )

summary_path.write_text("\n".join(lines) + "\n", encoding="utf-8")
print("\n".join(lines))
PY
e2e_cmd --name "python_verify_fixture_report" -- \
  python3 "${VERIFY_PY}" "${FIXTURE_REPORT}" "${VERIFY_SUMMARY}"
e2e_assert_eq "fixture_report_valid" "${E2E_LAST_EXIT}" "0"
e2e_assert_file "fixture_report_summary_written" "${VERIFY_SUMMARY}"
e2e_metric "fixture_ticks" "200" "ticks"
e2e_metric "stride2_inferences" "8" "inferences"

# ---------------------------------------------------------------------------
# Step 3: Record honestly skipped full-UWM-03 phases (out of scope for frob-2nq39)
# ---------------------------------------------------------------------------
e2e_step "uwm03_remaining_phases" "Record skipped UWM-03 phases not discharged by frob-2nq39 fixture phase"
e2e_skip "uwm03_full_phases: full UWM-03 causal, task_list, real-clip dream-vs-referee and GATE-WM-01 tier remain open"

exit 0
