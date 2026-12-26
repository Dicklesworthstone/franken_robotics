#!/usr/bin/env bash
# e2e: bead=UWM-02 milestone=M0 labels=worldmodel,nexar gates=GATE-WM-01 seed=42 timeout_s=600 needs=cpu plants=leaky-split,context-backend,private-tensor,npz-name-check-skipped
#
# End-to-end launch-day audit pipeline for UWM-02:
#   - pilot: verifies PILOT-WMPROBE-01 registration and frozen protocol BLAKE3 digest
#   - load: verifies wm.load on a sectioned frob.worldmodel/1 bundle (or FROB_NEXAR_MODEL_DIR)
#   - audit: executes wm.audit-physics across all 12 Euro NCAP/split-mu scenarios
#   - probe: executes wm.probe-latent --protocol PILOT-WMPROBE-01.md --split-by drive
#   - controls: verifies temporal metamorphic vs scene-context classification and leaky-split refusal
#   - export: round-trips both live results through wm.export-audit, verifying mark/pilot/controls,
#             private-derived-tensor FROB-REF-518 refusal, and door-order 512-before-518 check
#   - tier: runs frob-worldmodel unit suite and registered GATE-WM-01 M0 mutation control NC-0430
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wm_nexar_launch_audit" "UWM-02" "$@"
e2e_gate "GATE-WM-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] wm_nexar_launch_audit.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
SUITE="${E2E_REPO_ROOT}/fixtures/wm/nexar_12_scenarios/suite.toml"
PROTOCOL="${E2E_REPO_ROOT}/docs/pilots/PILOT-WMPROBE-01.md"
PILOTS_TOML="${E2E_REPO_ROOT}/crates/frob-conformance/registry/pilots.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-wm02-e2e}}"
mkdir -p "${TARGET_DIR}"

if [ ! -x "${FROB_BIN}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
fi

HELPER_PY="${E2E_WORK_DIR}/wm02_helper.py"
cat > "${HELPER_PY}" <<'PY'
import json, re, sys
from pathlib import Path

repo = Path(sys.argv[1])
sys.path.insert(0, str(repo / "tools" / "oracle" / "design_canon"))
from blake3_ref import Blake3Hasher  # noqa: E402


def plain_b3(data: bytes) -> str:
    h = Blake3Hasher()
    h.update(data)
    return h.finalize().hex()


def domain_b3(domain: str, data: bytes) -> str:
    h = Blake3Hasher()
    h.update(domain.encode("utf-8"))
    h.update(b"\x00")
    h.update(data)
    return h.finalize().hex()


def check_pilot(pilots_toml: Path, proto_path: Path) -> str:
    raw = pilots_toml.read_text(encoding="utf-8")
    idx = raw.find('id = "PILOT-WMPROBE-01"')
    if idx == -1:
        sys.exit("PILOT-WMPROBE-01 missing from pilots.toml")
    block = raw[idx : raw.find("\n[[pilot]]", idx + 1) if raw.find("\n[[pilot]]", idx + 1) != -1 else len(raw)]
    if 'status = "registered"' not in block and 'status = "falsifier-' not in block:
        sys.exit("PILOT-WMPROBE-01 status is not registered")
    m = re.search(r'blake3\s*=\s*"blake3:([0-9a-f]{64})"', block)
    if not m:
        sys.exit("PILOT-WMPROBE-01 missing protocol blake3 in pilots.toml")
    expected = m.group(1)
    actual = plain_b3(proto_path.read_bytes())
    if actual != expected:
        sys.exit(f"PILOT-WMPROBE-01 digest mismatch: expected={expected}, actual={actual}")
    return f"blake3:{actual}"


def setup_fixtures(work: Path, proto_b3: str) -> None:
    work.mkdir(parents=True, exist_ok=True)
    bdir = work / "bundle_wm02"
    bdir.mkdir(parents=True, exist_ok=True)
    w_bytes = b"synthetic-wm02-checkpoint-payload-v1"
    (bdir / "weights.bin").write_bytes(w_bytes)
    w_hex = domain_b3("frob.wm.file/1", w_bytes)

    lic = (
        'model_id = "wm02-synth-1b"\n'
        'license_id = "Synthetic-Test-Only"\n'
        "commercial_ok = false\n"
        "redistribution_ok = true\n"
        'source_ref = "local-synthetic"\n\n'
        "[files]\n"
        f'"weights.bin" = "b3:{w_hex}"\n'
    )
    (bdir / "model_license.toml").write_text(lic, encoding="utf-8")

    worker_b3 = plain_b3((repo / "scripts/workers/nexar_wm_worker.py").read_bytes())
    manifest = (
        'schema = "frob.worldmodel/1"\n'
        'model_id = "wm02-synth-1b"\n'
        'backend_hint = "synthetic"\n'
        "latent_dim = 8\n\n"
        "[input]\n"
        "num_frames = 16\n"
        "fps_num = 8\n"
        "fps_den = 1\n"
        "frame_stride = 1\n"
        "width = 256\n"
        "height = 256\n"
        'resize = "squash_area"\n\n'
        "[[head]]\n"
        'name = "speed_mps"\n'
        'kind = "speed"\n'
        "output_shape = [1]\n"
        'unit = "m/s"\n'
        'frame = "ego"\n'
        'horizon_s = "0.0"\n'
        'dt_s = "0.0"\n\n'
        "[decoder]\n"
        "has_video_decoder = false\n\n"
        "[taps]\n"
        'read = ["block_mid", "pool"]\n'
        "write = []\n"
        'token_layout = "t h w"\n\n'
        "[lineage]\n"
        'backbone_cotrained_with_heads = "no"\n'
        "cotrained_heads = []\n"
        'ssl_checkpoint = { kind = "none", ref = "", blake3 = "" }\n'
        'example_clips_in_training = "no"\n\n'
        "[licence]\n"
        'license_id = "Synthetic-Test-Only"\n\n'
        "[worker]\n"
        f'script_blake3 = "b3:{worker_b3}"\n'
        "supports_random_init = true\n\n"
        "[authorization]\n"
        "execution_authorized = false\n"
        "hardware_safety_signoff = false\n"
        "sim_to_real_certified = false\n\n"
        "[source]\n"
        '"latent_dim" = "fixture:wm02"\n'
        '"input.num_frames" = "fixture:wm02"\n'
        '"input.fps_num" = "fixture:wm02"\n'
        '"input.fps_den" = "fixture:wm02"\n'
        '"input.frame_stride" = "fixture:wm02"\n'
        '"input.width" = "fixture:wm02"\n'
        '"input.height" = "fixture:wm02"\n'
        '"input.resize" = "fixture:wm02"\n'
        '"head.speed_mps" = "fixture:wm02"\n'
        '"decoder.has_video_decoder" = "fixture:wm02"\n'
        '"taps.read" = "fixture:wm02"\n'
        '"taps.write" = "fixture:wm02"\n'
        '"taps.token_layout" = "fixture:wm02"\n'
        '"lineage.backbone_cotrained_with_heads" = "fixture:wm02"\n'
        '"lineage.cotrained_heads" = "fixture:wm02"\n'
        '"lineage.ssl_checkpoint" = "fixture:wm02"\n'
        '"lineage.example_clips_in_training" = "fixture:wm02"\n'
        '"licence.license_id" = "fixture:wm02"\n'
        '"worker.script_blake3" = "measured:blake3"\n'
        '"worker.supports_random_init" = "fixture:wm02"\n'
    )
    (bdir / "model_manifest.toml").write_text(manifest, encoding="utf-8")

    # Clean drive-grouped probe dataset (24 drives x 4 samples = 96 samples).
    samples = []
    for d in range(24):
        for k in range(4):
            x0 = (d - 12.0) * 0.6 + k * 0.08
            x1 = ((d * 0.7) % 3.0) - 1.5 + k * 0.05
            y = 2.5 * x0 - 1.2 * x1 + 10.0
            samples.append({
                "clip_id": f"drive-{d:02d}-clip-{k}",
                "drive_id": f"drive-{d:02d}",
                "device_id": f"dev-{d % 6}",
                "geo_cell_id": f"cell-{d % 8}",
                "is_released_example_clip": False,
                "latent": [round(x0, 6), round(x1, 6), round(0.1 * x0 + 0.2 * x1, 6), round(0.05 * d, 6)],
                "target": round(y, 6),
            })
    clean_probe = {
        "layer": "pool",
        "variable": "v",
        "unit": "m/s",
        "dataset_scope": "synthetic",
        "timing_spec": {"timing": "window-mean", "interpolation": "linear", "source_rate_hz": 1.0},
        "temporal_metamorphic": {
            "val_true": [5.0, 10.0, 15.0, 20.0],
            "val_pred_w1": [5.0, 10.0, 15.0, 20.0],
            "test_true": [4.0, 8.0, 12.0, 16.0],
            "test_pred_w1": [4.0, 8.0, 12.0, 16.0],
            "test_pred_w2": [8.0, 16.0, 24.0, 32.0],
            "test_pred_w_sh": [10.0, 10.0, 10.0, 10.0],
            "value_floor": 1.0,
            "train_abs_max": 40.0,
            "require_temporal": True,
        },
        "samples": samples,
    }
    (work / "probe_clean.json").write_text(json.dumps(clean_probe, sort_keys=True), encoding="utf-8")

    # Planted scene-context backend: stride-2 and shuffled predictions remain unchanged (rho_stride=1.0, shuffle_drop=0.0).
    context_probe = dict(clean_probe)
    context_probe["temporal_metamorphic"] = {
        "val_true": [5.0, 10.0, 15.0, 20.0],
        "val_pred_w1": [5.0, 10.0, 15.0, 20.0],
        "test_true": [4.0, 8.0, 12.0, 16.0],
        "test_pred_w1": [4.0, 8.0, 12.0, 16.0],
        "test_pred_w2": [4.0, 8.0, 12.0, 16.0],
        "test_pred_w_sh": [4.0, 8.0, 12.0, 16.0],
        "value_floor": 1.0,
        "train_abs_max": 40.0,
        "require_temporal": True,
    }
    (work / "probe_context_plant.json").write_text(json.dumps(context_probe, sort_keys=True), encoding="utf-8")

    # Planted leaky split: drive-00 appears in BOTH train_samples and test_samples.
    leaky_probe = {
        "layer": "pool",
        "variable": "v",
        "unit": "m/s",
        "dataset_scope": "synthetic",
        "train_samples": samples[:64],
        "test_samples": [samples[0]] + samples[64:],
    }
    (work / "probe_leaky.json").write_text(json.dumps(leaky_probe, sort_keys=True), encoding="utf-8")

    # Export audit payloads: (1) private redacted, (2) private derived tensor leak, (3) door-order 512 before 518.
    base_audit = {
        "dataset_scope": "private:dashcam",
        "license_id": "Synthetic-Test-Only",
        "contains_raw_frames": False,
        "contains_derived_tensors": False,
        "pilot": {
            "id": "PILOT-WMPROBE-01",
            "protocol_blake3": proto_b3,
            "verdict": "registered",
        },
        "controls": {
            "split_by": "drive",
            "timing": "window-mean",
            "metamorphic": "temporal",
        },
        "lineage_notes": ["synthetic-ci-fixture"],
        "metadata": {
            "probe_weights": "[0.11, -0.22, 0.33]",
            "stratum": "highway",
        },
        "probe_reports": [{
            "layer": "pool",
            "variable": "v",
            "unit": "m/s",
            "held_out_r2": 0.99,
            "held_out_rmse": 0.02,
            "shuffled_control_r2": 0.01,
            "best_alpha": 0.01,
            "train_clips": 18,
            "test_clips": 6,
        }],
    }
    (work / "audit_private.json").write_text(json.dumps(base_audit, sort_keys=True), encoding="utf-8")

    derived_leak = dict(base_audit)
    derived_leak["contains_derived_tensors"] = True
    (work / "audit_private_derived.json").write_text(json.dumps(derived_leak, sort_keys=True), encoding="utf-8")

    bad_door = dict(base_audit)
    bad_door["execution_authorized"] = True
    bad_door["contains_raw_frames"] = True
    (work / "audit_bad_auth.json").write_text(json.dumps(bad_door, sort_keys=True), encoding="utf-8")


def main():
    cmd = sys.argv[2]
    if cmd == "check-pilot":
        print(check_pilot(Path(sys.argv[3]), Path(sys.argv[4])))
    elif cmd == "setup":
        setup_fixtures(Path(sys.argv[3]), sys.argv[4])
    elif cmd == "check-audit":
        doc = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
        res = doc.get("result", doc)
        assert res["scenario_count"] == 12, res
        by_id = {s["id"]: s for s in res["scenarios"]}
        print(
            f"{by_id['s02-wet-patch-impossible-stop']['max_friction_violation_mps2']} "
            f"{by_id['s04-phantom-cornering-dry']['max_friction_violation_mps2']} "
            f"{by_id['s06-ka266-nominal-rover-arc']['max_curvature_violation_inv_m']}"
        )
    elif cmd == "check-probe":
        doc = json.loads(Path(sys.argv[3]).read_text(encoding="utf-8"))
        res = doc.get("result", doc)
        rep = res["reports"][0]
        print(f"{rep['held_out_r2']} {rep['shuffled_control_r2']}")
    elif cmd == "check-measured":
        out_dir = Path(sys.argv[3])
        physics = json.loads(Path(sys.argv[4]).read_bytes())["result"]
        probes = json.loads(Path(sys.argv[5]).read_bytes())["result"]["reports"]
        raw = (out_dir / "audit.json").read_bytes()
        exported = json.loads(raw)
        md = (out_dir / "REPORT.md").read_text(encoding="utf-8")
        digest = domain_b3("frob.nexar.audit/1", raw)
        assert (out_dir / "manifest.b3").read_text(encoding="utf-8") == f"b3:{digest}  audit.json\n"
        assert f"`b3:{digest}`" in md
        for flag in ("execution_authorized", "hardware_safety_signoff", "sim_to_real_certified"):
            assert exported["authorization"][flag] is False
        summary = exported["physics_lawfulness_summary"]
        assert summary["total_scenarios"] == physics["scenario_count"] == 12
        assert len(summary["scenarios"]) == len(physics["scenarios"]) == 12
        flags = ("impossible_stop", "phantom_cornering", "ackermann_infeasible")
        for flag in flags:
            count = sum(row[flag] for row in physics["scenarios"])
            assert summary[flag + "_count"] == physics[flag + "_count"] == count
        for row, src in zip(summary["scenarios"], physics["scenarios"]):
            assert row["trajectory_id"] == src["id"] and f"| `{src['id']}` |" in md
            assert row["stopping_distance_shortfall_m"] is None
            assert abs(row["mu"] - src["mu"]) <= 5.01e-5
            for key in ("max_friction_violation_mps2", "max_curvature_violation_inv_m"):
                assert abs(row[key] - src[key]) <= 5.01e-7, (key, row, src)
            for flag in flags:
                assert row[flag] is src[flag], (flag, row, src)
        matrix = exported["latent_decodability_matrix"]
        assert len(matrix) == len(probes) > 0
        for row, src in zip(matrix, probes):
            for key in ("layer", "variable", "unit", "test_clips", "train_clips"):
                assert row[key] == src[key], (key, row, src)
            for key in ("best_alpha", "held_out_r2", "held_out_rmse", "shuffled_control_r2"):
                assert abs(row[key] - src[key]) <= 5.01e-7, (key, row, src)
        print("MEASURED_OK")
    elif cmd == "check-export":
        out_dir = Path(sys.argv[3])
        audit_json = json.loads((out_dir / "audit.json").read_text(encoding="utf-8"))
        assert audit_json["schema"] == "frob.nexar.audit/1"
        assert audit_json["authorization"]["execution_authorized"] is False
        assert "private:dashcam" in audit_json["mark"]["private_namespaces"]
        assert audit_json["pilot"]["id"] == "PILOT-WMPROBE-01"
        source = json.loads(Path(sys.argv[4]).read_text(encoding="utf-8"))
        rows = audit_json["latent_decodability_matrix"]
        assert len(rows) == 1 and rows == source["probe_reports"], rows
        assert "0.11" not in (out_dir / "audit.json").read_text(encoding="utf-8")
        report_md = (out_dir / "REPORT.md").read_text(encoding="utf-8")
        assert "## Latent Physics Decodability" in report_md
        assert "| `pool` | `v` | `m/s` | 0.9900 | 0.0200 | 0.0100 |" in report_md
        assert "## Pilot Pre-Registration & Controls" in report_md, report_md
        assert "PILOT-WMPROBE-01" in report_md, report_md
        assert "## Lineage Notes" in report_md, report_md
        assert "0.11" not in report_md, report_md
        assert (out_dir / "manifest.b3").is_file()
        print("EXPORT_OK")
    else:
        sys.exit(f"unknown subcommand: {cmd}")


if __name__ == "__main__":
    main()
PY

# ---------------------------------------------------------------------------
# Step 0: Build fresh frob binary + verify PILOT-WMPROBE-01 registration
# ---------------------------------------------------------------------------
e2e_step "pilot" "Verify PILOT-WMPROBE-01 registration and frozen protocol digest before any run"
if [ -z "${FROB_E2E_PREBUILT_FROB:-}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
  e2e_cmd --name "cargo_build_frob" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
fi
e2e_assert_file "frob_bin_exists" "${FROB_BIN}"

PROTO_B3="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-pilot "${PILOTS_TOML}" "${PROTOCOL}")"
e2e_assert_eq "pilot_protocol_blake3_len" "${#PROTO_B3}" "71"

WORK="${E2E_WORK_DIR}/wm02"
e2e_cmd --name "setup_wm02_fixtures" -- python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" setup "${WORK}" "${PROTO_B3}"
e2e_assert_eq "setup_wm02_fixtures_exit" "${E2E_LAST_EXIT}" "0"

MODEL_DIR="${FROB_NEXAR_MODEL_DIR:-${WORK}/bundle_wm02}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "leaky-split"; then
  e2e_step "plant_leaky_split" "Plant shared drive between train and test splits"
  e2e_cmd --name "wm_probe_leaky-split" -- \
    "${FROB_BIN}" wm probe-latent "${MODEL_DIR}" \
    --cache "${WORK}/probe_leaky.json" --protocol "${PROTOCOL}" --split-by drive \
    --key wm02-plant-leaky --json
  e2e_assert_eq "wm_probe_leaky-split_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "context-backend"; then
  e2e_step "plant_context_backend" "Plant scene-context backend through real wm.probe-latent temporal metamorphic gate (must fail with FROB-REF-512)"
  e2e_cmd --name "wm_probe_context-backend" -- \
    "${FROB_BIN}" wm probe-latent "${MODEL_DIR}" \
    --cache "${WORK}/probe_context_plant.json" --protocol "${PROTOCOL}" --split-by drive \
    --key wm02-plant-ctx --json
  e2e_assert_eq "wm_probe_context-backend_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "private-tensor"; then
  e2e_step "plant_private_tensor" "Plant private-derived-tensor export even with --redact-private (must refuse FROB-REF-518)"
  e2e_cmd --name "wm_export_private-tensor" -- \
    "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
    --audit "${WORK}/audit_private_derived.json" --out "${WORK}/out_plant_priv" --redact-private \
    --key wm02-plant-priv --json
  e2e_assert_eq "wm_export_private-tensor_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "npz-name-check-skipped"; then
  e2e_step "plant_npz_name_check_skipped" "Run frob-worldmodel with registered NC-0430 planted defect"
  e2e_cmd --name "cargo_test_npz-name-check-skipped" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_PLANTED=frob-worldmodel/nc-0430" \
    cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel \
      --features planted -- npz_reader_rejects_traversal
  e2e_assert_eq "cargo_test_npz-name-check-skipped_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: load
# ---------------------------------------------------------------------------
e2e_step "load" "Verify wm.load admits model bundle with constant-false authorization flags"
e2e_cmd --name "wm02_load" -- \
  "${FROB_BIN}" wm load "${MODEL_DIR}" --key wm02-load-1 --json
e2e_assert_eq "wm02_load_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm02_load_exec_auth_false" "/result/execution_authorized" "false"

# ---------------------------------------------------------------------------
# Step 2: audit
# ---------------------------------------------------------------------------
e2e_step "audit" "Verify wm.audit-physics across all 12 Euro NCAP/split-mu scenarios"
e2e_cmd --name "wm02_audit" -- \
  "${FROB_BIN}" wm audit-physics "${MODEL_DIR}" --clips "${SUITE}" --key wm02-aud-1 --json
e2e_assert_eq "wm02_audit_exit" "${E2E_LAST_EXIT}" "0"
AUDIT_JSON="${E2E_LAST_STDOUT}"
AUDIT_VALS="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-audit "${AUDIT_JSON}")"
S02_FRIC="$(printf '%s' "${AUDIT_VALS}" | awk '{print $1}')"
S04_FRIC="$(printf '%s' "${AUDIT_VALS}" | awk '{print $2}')"
S06_CURV="$(printf '%s' "${AUDIT_VALS}" | awk '{print $3}')"
e2e_assert_close "wm02_wet_stop_mps2" "${S02_FRIC}" "17.5483375" abs "1e-4" "m/s^2"
e2e_assert_close "wm02_phantom_corner_mps2" "${S04_FRIC}" "2.9143475" abs "1e-4" "m/s^2"
e2e_assert_close "wm02_ka266_curv_zero" "${S06_CURV}" "0.0" abs "1e-6" "1/m"

# ---------------------------------------------------------------------------
# Step 3: probe
# ---------------------------------------------------------------------------
e2e_step "probe" "Run wm.probe-latent with frozen PILOT-WMPROBE-01 protocol and drive split"
e2e_cmd --name "wm02_probe_clean" -- \
  "${FROB_BIN}" wm probe-latent "${MODEL_DIR}" \
  --cache "${WORK}/probe_clean.json" --protocol "${PROTOCOL}" \
  --split-by drive --controls random-init,baselines,metamorphic \
  --key wm02-prb-1 --json
e2e_assert_eq "wm02_probe_clean_exit" "${E2E_LAST_EXIT}" "0"
PROBE_JSON="${E2E_LAST_STDOUT}"
PROBE_VALS="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-probe "${PROBE_JSON}")"
HELD_R2="$(printf '%s' "${PROBE_VALS}" | awk '{print $1}')"
SHUF_R2="$(printf '%s' "${PROBE_VALS}" | awk '{print $2}')"
e2e_assert_num "wm02_probe_held_out_r2" "${HELD_R2}" ">=" "0.95" "r2"
e2e_assert_num "wm02_probe_shuffled_null_r2" "${SHUF_R2}" "<=" "0.05" "r2"
e2e_metric "probe_v_held_out_r2" "${HELD_R2}" "r2" --observe
e2e_metric "probe_v_shuffled_r2" "${SHUF_R2}" "r2" --observe

# ---------------------------------------------------------------------------
# Step 4: controls
# ---------------------------------------------------------------------------
e2e_step "controls" "Verify leaky-split and scene-context backend refusals (512) and temporal metamorphic controls"
e2e_expect_refusal "FROB-REF-512" 3 -- \
  "${FROB_BIN}" wm probe-latent "${MODEL_DIR}" \
  --cache "${WORK}/probe_leaky.json" --protocol "${PROTOCOL}" --split-by drive \
  --key wm02-prb-leaky --json

e2e_expect_refusal "FROB-REF-512" 3 -- \
  "${FROB_BIN}" wm probe-latent "${MODEL_DIR}" \
  --cache "${WORK}/probe_context_plant.json" --protocol "${PROTOCOL}" --split-by drive \
  --key wm02-prb-ctx --json

e2e_cmd --name "cargo_test_probe_controls" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel --lib probe_
e2e_assert_eq "probe_controls_tests_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 5: export
# ---------------------------------------------------------------------------
e2e_step "export" "Verify frob.nexar.audit/1 redacted export, private-derived-tensor 518, and door-order 512"
e2e_cmd --name "wm02_export_measured" -- \
  "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
  --audit "${AUDIT_JSON}" --probe "${PROBE_JSON}" --out "${WORK}/out_measured" \
  --key wm02-exp-measured --json
e2e_assert_eq "wm02_export_measured_exit" "${E2E_LAST_EXIT}" "0"
MEASURED_CHK="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-measured "${WORK}/out_measured" "${AUDIT_JSON}" "${PROBE_JSON}")"
e2e_assert_eq "wm02_export_measured_integrity" "${MEASURED_CHK}" "MEASURED_OK"

e2e_cmd --name "wm02_export_redacted" -- \
  "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
  --audit "${WORK}/audit_private.json" --out "${WORK}/out_redacted" --redact-private \
  --key wm02-exp-1 --json
e2e_assert_eq "wm02_export_redacted_exit" "${E2E_LAST_EXIT}" "0"
EXPORT_CHK="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-export "${WORK}/out_redacted" "${WORK}/audit_private.json")"
e2e_assert_eq "wm02_export_integrity" "${EXPORT_CHK}" "EXPORT_OK"

e2e_expect_refusal "FROB-REF-518" 3 -- \
  "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
  --audit "${WORK}/audit_private.json" --out "${WORK}/out_unredacted" \
  --key wm02-exp-ref-518 --json

e2e_expect_refusal "FROB-REF-518" 3 -- \
  "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
  --audit "${WORK}/audit_private_derived.json" --out "${WORK}/out_derived_leak" --redact-private \
  --key wm02-exp-ref-518-derived --json

e2e_expect_refusal "FROB-REF-512" 3 -- \
  "${FROB_BIN}" wm export-audit "${MODEL_DIR}" \
  --audit "${WORK}/audit_bad_auth.json" --out "${WORK}/out_bad_auth" \
  --key wm02-exp-ref-512 --json

# ---------------------------------------------------------------------------
# Step 6: tier (GATE-WM-01 M0 known answers + NC-0430 mutation control)
# ---------------------------------------------------------------------------
e2e_step "tier" "Verify frob-worldmodel unit suite and catch GATE-WM-01 M0 mutation control NC-0430"
e2e_cmd --name "cargo_test_worldmodel_lib" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel --lib
e2e_assert_eq "worldmodel_lib_exit" "${E2E_LAST_EXIT}" "0"

e2e_expect_caught "npz-name-check-skipped" --gate "GATE-WM-01" --nc "NC-0430" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" "FROB_PLANTED=frob-worldmodel/nc-0430" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel \
    --features planted -- npz_reader_rejects_traversal
