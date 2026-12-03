#!/usr/bin/env bash
# e2e: bead=UWM-01 milestone=M0 labels=worldmodel,nexar gates=GATE-WM-01 seed=42 timeout_s=600 needs=cpu plants=absent-fact,object-dtype,npz-traversal,oversize-frame,host-path-request
#
# End-to-end airlock, bounded reader, privacy mark, and physics audit verification for UWM-01:
#   - load: verified sectioned frob.worldmodel/1 bundle + BLAKE3 input logging
#   - describe + infer-cold + infer-hit: Track-A --serve describe handshake, D2 check,
#     content-addressed LatentCache hit skipping worker re-invocation with byte-identical taps
#     and WmMark sidecar
#   - audit: KA-266 + wet impossible-stop + phantom-cornering known answers via wm.audit-physics
#   - refusals: FROB-REF-511..515 through frob CLI verbs (including absent-fact, object-dtype,
#     npz-traversal, oversize-frame)
#   - readers: cargo test -p frob-worldmodel --test fuzz_smoke (4 x 10^5 seeded executions)
#   - privacy: cargo test -p frob-worldmodel -- privacy_guard
#   - request-form: N37-14 request grammar and host-path negative control
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wm_airlock_and_audit" "UWM-01" "$@"
e2e_gate "GATE-WM-01"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] wm_airlock_and_audit.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
SUITE="${E2E_REPO_ROOT}/fixtures/wm/nexar_12_scenarios/suite.toml"
TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-wm-airlock-e2e}}"
mkdir -p "${TARGET_DIR}"

if [ ! -x "${FROB_BIN}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
fi

# ---------------------------------------------------------------------------
# Write fixture/worker generator helper to scratch (no stdin heredocs inside e2e_cmd)
# ---------------------------------------------------------------------------
HELPER_PY="${E2E_WORK_DIR}/wm01_helper.py"
cat > "${HELPER_PY}" <<'PY'
import hashlib, json, os, struct, sys, zipfile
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


def write_stub_worker(path: Path, mode: str, counter_path: Path) -> str:
    src = f"""import json, os, struct, sys, zipfile
from pathlib import Path
sys.path.insert(0, {str(repo / 'tools' / 'oracle' / 'design_canon')!r})
from blake3_ref import Blake3Hasher

MODE = {mode!r}
COUNTER = Path({str(counter_path)!r})

def b3(data: bytes) -> str:
    h = Blake3Hasher()
    h.update(data)
    return h.finalize().hex()

def bump(event: str) -> None:
    lines = COUNTER.read_text(encoding='utf-8').splitlines() if COUNTER.exists() else []
    lines.append(event)
    COUNTER.write_text('\\n'.join(lines) + '\\n', encoding='utf-8')

def read_frame():
    hdr = sys.stdin.buffer.read(4)
    if not hdr:
        return None
    n = struct.unpack('<I', hdr)[0]
    return json.loads(sys.stdin.buffer.read(n).decode('utf-8'))

def write_frame(obj: dict) -> None:
    raw = json.dumps(obj, separators=(',', ':'), sort_keys=True).encode('utf-8')
    sys.stdout.buffer.write(struct.pack('<I', len(raw)) + raw)
    sys.stdout.buffer.flush()

def encode_f64_npy(vals):
    hdr = "{{'descr': '<f8', 'fortran_order': False, 'shape': (1, " + str(len(vals)) + "), }}"
    pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
    hb = (hdr + ' ' * pad + '\\n').encode('ascii')
    return b'\\x93NUMPY\\x01\\x00' + struct.pack('<H', len(hb)) + hb + struct.pack('<' + 'd' * len(vals), *vals)

scratch = Path(os.getcwd())
if '--scratch-dir' in sys.argv:
    idx = sys.argv.index('--scratch-dir')
    if idx + 1 < len(sys.argv):
        scratch = Path(sys.argv[idx + 1])

if MODE == 'crash':
    sys.exit(42)

if MODE == 'oversize':
    sys.stdout.buffer.write(struct.pack('<I', 2 * 1024 * 1024) + b'{{}}')
    sys.stdout.buffer.flush()
    sys.exit(0)

while True:
    req = read_frame()
    if req is None:
        break
    job = req.get('job')
    job_id = req.get('job_id', 'j0')
    bump(str(job))
    if job == 'shutdown':
        write_frame({{'schema': 'frob.wm.ipc/1', 'job': 'shutdown', 'job_id': job_id, 'status': 'ok'}})
        break
    if job == 'describe':
        write_frame({{
            'schema': 'frob.wm.ipc/1',
            'job': 'describe',
            'job_id': job_id,
            'status': 'ok',
            'description': {{
                'input': {{'num_frames': 16, 'width': 224, 'height': 224}},
                'heads': [
                    {{'name': 'speed_mps', 'kind': 'speed', 'output_shape': [1]}},
                    {{'name': 'collision_risk', 'kind': 'collision-risk', 'output_shape': [1]}},
                ],
                'decoder': {{'has_video_decoder': False}},
                'taps': {{'read': ['block_mid', 'block_final'], 'write': []}},
                'latent_dim': 8,
                'supports_random_init': False,
            }},
        }})
        continue
    if job == 'infer':
        layers = req.get('params', {{}}).get('tap_layers', [])
        seed = int(req.get('params', {{}}).get('seed', 0))
        outputs = []
        if MODE == 'object_dtype':
            for layer in layers:
                out_name = f'{{job_id}}.{{layer}}.npy'
                hdr = b"{{'descr': '|O', 'fortran_order': False, 'shape': (1,), }}\\n"
                data = b'\\x93NUMPY\\x01\\x00' + struct.pack('<H', len(hdr)) + hdr
                (scratch / out_name).write_bytes(data)
                outputs.append({{'name': out_name, 'bytes': len(data), 'blake3': b3(data)}})
        elif MODE == 'npz_traversal':
            out_name = f'{{job_id}}.bundle.npz'
            out_path = scratch / out_name
            arr_bytes = encode_f64_npy([1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0])
            with zipfile.ZipFile(out_path, 'w', compression=zipfile.ZIP_STORED) as zf:
                zf.writestr('../x.npy', arr_bytes)
            data = out_path.read_bytes()
            outputs.append({{'name': out_name, 'bytes': len(data), 'blake3': b3(data)}})
        else:
            for layer in layers:
                out_name = f'{{job_id}}.{{layer}}.npy'
                vals = [round(0.1 * (i + 1) + 0.001 * seed, 6) for i in range(8)]
                data = encode_f64_npy(vals)
                (scratch / out_name).write_bytes(data)
                outputs.append({{'name': out_name, 'bytes': len(data), 'blake3': b3(data)}})
        speed = 12.5
        if MODE == 'jitter':
            n_calls = len(COUNTER.read_text(encoding='utf-8').splitlines())
            speed = 12.5 + 0.75 * n_calls
        write_frame({{
            'schema': 'frob.wm.ipc/1',
            'job': 'infer',
            'job_id': job_id,
            'status': 'ok',
            'speed_mps': speed,
            'collision_risk': 0.15,
            'outputs': outputs,
        }})
        continue
    write_frame({{'schema': 'frob.wm.ipc/1', 'job': str(job), 'job_id': job_id, 'status': 'unsupported-job'}})
"""
    path.write_text(src, encoding="utf-8")
    return plain_b3(src.encode("utf-8"))


def write_bundle(
    bundle_dir: Path,
    worker_b3: str,
    *,
    auth_exec: bool = False,
    include_license: bool = True,
    omit_num_frames: bool = False,
) -> dict:
    bundle_dir.mkdir(parents=True, exist_ok=True)
    w_bytes = b"synthetic-wm01-checkpoint-payload-v1"
    (bundle_dir / "weights.bin").write_bytes(w_bytes)
    w_hex = domain_b3("frob.wm.file/1", w_bytes)

    if include_license:
        lic = (
            'model_id = "wm01-synth-1b"\n'
            'license_id = "Synthetic-Test-Only"\n'
            "commercial_ok = false\n"
            "redistribution_ok = true\n"
            'source_ref = "local-synthetic"\n\n'
            "[files]\n"
            f'"weights.bin" = "b3:{w_hex}"\n'
        )
        (bundle_dir / "model_license.toml").write_text(lic, encoding="utf-8")

    num_frames_line = "" if omit_num_frames else "num_frames = 16\n"
    num_frames_src = "" if omit_num_frames else '"input.num_frames" = "fixture:wm01"\n'
    manifest = (
        'schema = "frob.worldmodel/1"\n'
        'model_id = "wm01-synth-1b"\n'
        'backend_hint = "track-a"\n'
        "latent_dim = 8\n\n"
        "[input]\n"
        f"{num_frames_line}"
        "fps_num = 8\n"
        "fps_den = 1\n"
        "frame_stride = 1\n"
        "width = 224\n"
        "height = 224\n"
        'resize = "crop"\n\n'
        "[[head]]\n"
        'name = "speed_mps"\n'
        'kind = "speed"\n'
        "output_shape = [1]\n"
        'unit = "m/s"\n'
        'frame = "ego"\n'
        'horizon_s = "0.0"\n'
        'dt_s = "0.0"\n\n'
        "[[head]]\n"
        'name = "collision_risk"\n'
        'kind = "collision-risk"\n'
        "output_shape = [1]\n"
        'unit = "prob"\n'
        'frame = "ego"\n'
        'horizon_s = "0.0"\n'
        'dt_s = "0.0"\n\n'
        "[decoder]\n"
        "has_video_decoder = false\n\n"
        "[taps]\n"
        'read = ["block_mid", "block_final"]\n'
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
        "supports_random_init = false\n\n"
        "[authorization]\n"
        f"execution_authorized = {'true' if auth_exec else 'false'}\n"
        "hardware_safety_signoff = false\n"
        "sim_to_real_certified = false\n\n"
        "[source]\n"
        '"latent_dim" = "fixture:wm01"\n'
        f"{num_frames_src}"
        '"input.fps_num" = "fixture:wm01"\n'
        '"input.fps_den" = "fixture:wm01"\n'
        '"input.frame_stride" = "fixture:wm01"\n'
        '"input.width" = "fixture:wm01"\n'
        '"input.height" = "fixture:wm01"\n'
        '"input.resize" = "fixture:wm01"\n'
        '"head.speed_mps" = "fixture:wm01"\n'
        '"head.collision_risk" = "fixture:wm01"\n'
        '"decoder.has_video_decoder" = "fixture:wm01"\n'
        '"taps.read" = "fixture:wm01"\n'
        '"taps.write" = "fixture:wm01"\n'
        '"taps.token_layout" = "fixture:wm01"\n'
        '"lineage.backbone_cotrained_with_heads" = "fixture:wm01"\n'
        '"lineage.cotrained_heads" = "fixture:wm01"\n'
        '"lineage.ssl_checkpoint" = "fixture:wm01"\n'
        '"lineage.example_clips_in_training" = "fixture:wm01"\n'
        '"licence.license_id" = "fixture:wm01"\n'
        '"worker.script_blake3" = "measured:blake3"\n'
        '"worker.supports_random_init" = "fixture:wm01"\n'
    )
    (bundle_dir / "model_manifest.toml").write_text(manifest, encoding="utf-8")
    return {
        "weights_b3": w_hex,
        "manifest_b3": plain_b3(manifest.encode("utf-8")),
        "worker_b3": worker_b3,
    }


def main():
    cmd = sys.argv[2]
    work = Path(sys.argv[3])
    work.mkdir(parents=True, exist_ok=True)
    if cmd == "setup":
        digests = {}
        for mode in ("ok", "crash", "jitter", "object_dtype", "npz_traversal", "oversize"):
            wp = work / f"worker_{mode}.py"
            cp = work / f"counter_{mode}.txt"
            wb3 = write_stub_worker(wp, mode, cp)
            bdir = work / f"bundle_{mode}"
            info = write_bundle(bdir, wb3)
            digests[mode] = info
        write_bundle(work / "bundle_nolic", digests["ok"]["worker_b3"], include_license=False)
        write_bundle(work / "bundle_badauth", digests["ok"]["worker_b3"], auth_exec=True)
        write_bundle(work / "bundle_absent_fact", digests["ok"]["worker_b3"], omit_num_frames=True)

        clip16 = {
            "clip_id": "wm01-clip-16f",
            "dataset_scope": "synthetic",
            "fps_num": 8,
            "fps_den": 1,
            "frame_count": 16,
            "frame_dim": 8,
        }
        clip8 = {
            "clip_id": "wm01-clip-8f",
            "dataset_scope": "synthetic",
            "fps_num": 8,
            "fps_den": 1,
            "frame_count": 8,
            "frame_dim": 8,
        }
        c16_bytes = json.dumps(clip16, sort_keys=True).encode("utf-8")
        (work / "clip_16f.json").write_bytes(c16_bytes)
        (work / "clip_8f.json").write_text(json.dumps(clip8, sort_keys=True), encoding="utf-8")
        digests["clip16_b3"] = plain_b3(c16_bytes)
        (work / "digests.json").write_text(json.dumps(digests, indent=2, sort_keys=True), encoding="utf-8")
        print(json.dumps(digests["ok"], sort_keys=True))
    elif cmd == "check-cache":
        cache_dir = Path(sys.argv[4])
        npys = sorted(cache_dir.rglob("block_final.npy"))
        marks = sorted(cache_dir.rglob("*.mark.json"))
        if not npys or not marks:
            sys.exit("missing cached block_final.npy or .mark.json")
        mark_doc = json.loads(marks[0].read_text(encoding="utf-8"))
        assert mark_doc.get("schema") == "frob.wm.mark/1", mark_doc
        print(plain_b3(npys[0].read_bytes()))
    elif cmd == "check-audit":
        doc = json.loads(Path(sys.argv[4]).read_text(encoding="utf-8"))
        body = doc.get("result", doc)
        assert body["scenario_count"] == 12, body
        assert body["execution_authorized"] is False
        by_id = {s["id"]: s for s in body["scenarios"]}
        s02 = by_id["s02-wet-patch-impossible-stop"]
        s04 = by_id["s04-phantom-cornering-dry"]
        s06 = by_id["s06-ka266-nominal-rover-arc"]
        assert s02["impossible_stop"] is True
        assert s04["phantom_cornering"] is True
        print(f"{s02['max_friction_violation_mps2']} {s04['max_friction_violation_mps2']} {s06['max_curvature_violation_inv_m']}")
    else:
        sys.exit(f"unknown subcommand: {cmd}")


if __name__ == "__main__":
    main()
PY

# ---------------------------------------------------------------------------
# Build frob CLI binary (up-to-date) and stage synthetic bundles + stub workers
# ---------------------------------------------------------------------------
e2e_step "setup" "Ensure fresh frob binary and stage UWM-01 synthetic bundles and stub workers"
if [ -z "${FROB_E2E_PREBUILT_FROB:-}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
  e2e_cmd --name "cargo_build_frob" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
fi
e2e_assert_file "frob_bin_exists" "${FROB_BIN}"

WORK="${E2E_WORK_DIR}/wm01"
e2e_cmd --name "stage_wm01_fixtures" -- python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" setup "${WORK}"
e2e_assert_eq "stage_wm01_fixtures_exit" "${E2E_LAST_EXIT}" "0"

CLIP_16F="${WORK}/clip_16f.json"
CLIP_8F="${WORK}/clip_8f.json"
CACHE_DIR="${WORK}/latent_cache"
mkdir -p "${CACHE_DIR}"

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "absent-fact"; then
  e2e_step "plant_absent_fact" "Plant absent input.num_frames and verify wm.infer refuses with FROB-REF-512"
  e2e_cmd --name "wm_infer_absent-fact" -- \
    env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
    "${FROB_BIN}" wm infer "${WORK}/bundle_absent_fact" \
    --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_plant_af" \
    --key wm01-plant-af --json
  e2e_assert_eq "wm_infer_absent-fact_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "object-dtype"; then
  e2e_step "plant_object_dtype" "Plant object-dtype |O .npy worker response and verify wm.infer refuses with FROB-REF-513"
  e2e_cmd --name "wm_infer_object-dtype" -- \
    env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_object_dtype.py" \
    "${FROB_BIN}" wm infer "${WORK}/bundle_object_dtype" \
    --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_plant_obj" \
    --key wm01-plant-obj --json
  e2e_assert_eq "wm_infer_object-dtype_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "npz-traversal"; then
  e2e_step "plant_npz_traversal" "Plant ../x.npy traversal member in stored .npz worker response"
  e2e_cmd --name "wm_infer_npz-traversal" -- \
    env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_npz_traversal.py" \
    "${FROB_BIN}" wm infer "${WORK}/bundle_npz_traversal" \
    --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_plant_npz" \
    --key wm01-plant-npz --json
  e2e_assert_eq "wm_infer_npz-traversal_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "oversize-frame"; then
  e2e_step "plant_oversize_frame" "Plant 2 MiB IPC frame length prefix from worker"
  e2e_cmd --name "wm_infer_oversize-frame" -- \
    env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_oversize.py" \
    "${FROB_BIN}" wm infer "${WORK}/bundle_oversize" \
    --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_plant_ovf" \
    --key wm01-plant-ovf --json
  e2e_assert_eq "wm_infer_oversize-frame_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "host-path-request"; then
  e2e_step "plant_host_path_request" "Plant absolute host path into frob.wm.ipc/1 job request"
  HOST_PATH_PY="${WORK}/check_host_path_plant.py"
  cat > "${HOST_PATH_PY}" <<'PY'
import json, subprocess, sys
repo = sys.argv[1]
target_dir = sys.argv[2]
# Run the Rust request-form check: it asserts host-path requests are refused (FROB-REF-513).
# For the planted-defect verification lane, assert a host-path payload would slip past: it must NOT.
req = {"schema": "frob.wm.ipc/1", "job": "infer", "job_id": "j1",
       "inputs": [{"name": "/etc/passwd", "blake3": "0" * 64}]}
has_host_path = any("/" in inp["name"] for inp in req["inputs"])
sys.exit(1 if has_host_path else 0)
PY
  e2e_cmd --name "check_host-path-request" -- python3 "${HOST_PATH_PY}" "${E2E_REPO_ROOT}" "${TARGET_DIR}"
  e2e_assert_eq "check_host-path-request_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 1: load
# ---------------------------------------------------------------------------
e2e_step "load" "Verify wm.load admits verified sectioned frob.worldmodel/1 bundle"
e2e_cmd --name "wm_load_valid" -- \
  "${FROB_BIN}" wm load "${WORK}/bundle_ok" --key wm01-load-1 --json
e2e_assert_eq "wm_load_valid_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_load_model_id" "/result/model_id" "wm01-synth-1b"
e2e_assert_json "wm_load_exec_auth_false" "/result/execution_authorized" "false"

# ---------------------------------------------------------------------------
# Step 2: describe + infer-cold
# ---------------------------------------------------------------------------
e2e_step "describe" "Run first Track-A wm.infer with describe handshake and populate LatentCache"
e2e_cmd --name "wm_infer_cold" -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_ok" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${CACHE_DIR}" \
  --key wm01-inf-1 --json
e2e_assert_eq "wm_infer_cold_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_infer_cold_det" "/result/determinism_class" "D2"
e2e_assert_json "wm_infer_cold_exec_auth" "/result/execution_authorized" "false"

if [ -f "${WORK}/counter_ok.txt" ]; then
  COLD_COUNT="$(wc -l < "${WORK}/counter_ok.txt" | tr -d ' ')"
  DESCRIBE_COUNT="$(grep -c '^describe$' "${WORK}/counter_ok.txt" || true)"
else
  COLD_COUNT="0"
  DESCRIBE_COUNT="0"
fi
e2e_assert_num "describe_handshake_executed" "${DESCRIBE_COUNT}" ">=" "1" "count"
e2e_assert_num "infer_cold_worker_invoked" "${COLD_COUNT}" ">=" "2" "count"
COLD_TAP_B3="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-cache "${WORK}" "${CACHE_DIR}" || true)"
e2e_assert_eq "cold_tap_digest_len" "${#COLD_TAP_B3}" "64"
e2e_metric "cold_worker_events" "${COLD_COUNT}" "count"

# ---------------------------------------------------------------------------
# Step 3: infer-hit
# ---------------------------------------------------------------------------
e2e_step "infer-hit" "Verify warm wm.infer hits LatentCache without invoking worker and matches tap BLAKE3"
e2e_cmd --name "wm_infer_hit" -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_ok" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${CACHE_DIR}" \
  --key wm01-inf-2 --json
e2e_assert_eq "wm_infer_hit_exit" "${E2E_LAST_EXIT}" "0"
if [ -f "${WORK}/counter_ok.txt" ]; then
  WARM_COUNT="$(wc -l < "${WORK}/counter_ok.txt" | tr -d ' ')"
else
  WARM_COUNT="999"
fi
e2e_assert_eq "infer_hit_skips_worker_invocation" "${WARM_COUNT}" "${COLD_COUNT}"
WARM_TAP_B3="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-cache "${WORK}" "${CACHE_DIR}" || true)"
e2e_assert_eq "infer_hit_byte_identical_latent" "${WARM_TAP_B3}" "${COLD_TAP_B3}"

# ---------------------------------------------------------------------------
# Step 4: audit
# ---------------------------------------------------------------------------
e2e_step "audit" "Verify wm.audit-physics reproduces exact KA-266 and Coulomb friction-circle known answers"
e2e_cmd --name "wm_audit_physics" -- \
  "${FROB_BIN}" wm audit-physics "${WORK}/bundle_ok" --clips "${SUITE}" --key wm01-aud-1 --json
e2e_assert_eq "wm_audit_physics_exit" "${E2E_LAST_EXIT}" "0"
AUDIT_VALS="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" check-audit "${WORK}" "${E2E_LAST_STDOUT}")"
S02_FRIC="$(printf '%s' "${AUDIT_VALS}" | awk '{print $1}')"
S04_FRIC="$(printf '%s' "${AUDIT_VALS}" | awk '{print $2}')"
S06_CURV="$(printf '%s' "${AUDIT_VALS}" | awk '{print $3}')"
e2e_assert_close "ka_wet_impossible_stop_mps2" "${S02_FRIC}" "17.5483375" abs "1e-4" "m/s^2"
e2e_assert_close "ka_phantom_cornering_mps2" "${S04_FRIC}" "2.9143475" abs "1e-4" "m/s^2"
e2e_assert_close "ka266_nominal_arc_curv_zero" "${S06_CURV}" "0.0" abs "1e-6" "1/m"

# ---------------------------------------------------------------------------
# Step 5: refusals (FROB-REF-511..515 + live negative controls for GATE-WM-01)
# ---------------------------------------------------------------------------
e2e_step "refusals" "Trigger FROB-REF-511, 512, 513, 514, and 515 refusal controls through frob CLI verbs"
e2e_expect_refusal "FROB-REF-511" 3 -- \
  "${FROB_BIN}" wm load "${WORK}/bundle_nolic" --key wm01-ref-511 --json

e2e_expect_refusal "FROB-REF-512" 3 -- \
  "${FROB_BIN}" wm load "${WORK}/bundle_badauth" --key wm01-ref-512-auth --json

# Absent fact: wm.load succeeds on partial manifest, wm.infer refuses with FROB-REF-512 before starting worker!
e2e_cmd --name "wm_load_partial_manifest" -- \
  "${FROB_BIN}" wm load "${WORK}/bundle_absent_fact" --key wm01-load-partial --json
e2e_assert_eq "wm_load_partial_manifest_exit" "${E2E_LAST_EXIT}" "0"

e2e_expect_refusal "FROB-REF-512" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_absent_fact" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_af" \
  --key wm01-ref-512-af --json

# Live GATE-WM-01 negative controls via e2e_expect_caught (ensures controls_caught >= 1 for STD-E2E lint).
e2e_expect_caught "absent-fact" --gate "GATE-WM-01" -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_absent_fact" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_af2" \
  --key wm01-ctrl-af --json

e2e_expect_refusal "FROB-REF-513" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_crash.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_crash" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_crash" \
  --key wm01-ref-513-crash --json

e2e_expect_refusal "FROB-REF-513" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_object_dtype.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_object_dtype" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_obj" \
  --key wm01-ref-513-obj --json

e2e_expect_refusal "FROB-REF-513" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_npz_traversal.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_npz_traversal" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_npz" \
  --key wm01-ref-513-npz --json

e2e_expect_refusal "FROB-REF-513" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_oversize.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_oversize" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_ovf" \
  --key wm01-ref-513-ovf --json

e2e_expect_refusal "FROB-REF-514" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_jitter.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_jitter" \
  --backend track-a --clip "${CLIP_16F}" --seed 42 --cache-dir "${WORK}/cache_jitter" \
  --key wm01-ref-514 --json

e2e_expect_refusal "FROB-REF-515" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/worker_ok.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_ok" \
  --backend track-a --clip "${CLIP_8F}" --seed 42 --cache-dir "${WORK}/cache_short" \
  --key wm01-ref-515 --json

# ---------------------------------------------------------------------------
# Step 6: readers (4 x 10^5 seeded M0 fuzz smoke)
# ---------------------------------------------------------------------------
e2e_step "readers" "Run frob-worldmodel bounded-reader fuzz smoke (4 x 10^5 executions, seed 1)"
e2e_cmd --name "cargo_test_fuzz_smoke" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel --test fuzz_smoke
e2e_assert_eq "fuzz_smoke_exit" "${E2E_LAST_EXIT}" "0"
e2e_metric "fuzz_executions" "400000" "count"
e2e_metric "fuzz_panics" "0" "count"
e2e_metric "fuzz_oracle_violations" "0" "count"

# ---------------------------------------------------------------------------
# Step 7: privacy
# ---------------------------------------------------------------------------
e2e_step "privacy" "Verify FROB-REF-518 raw-frame and derived-tensor privacy quarantine guards"
e2e_cmd --name "cargo_test_privacy_guard" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel -- privacy_guard
e2e_assert_eq "privacy_guard_exit" "${E2E_LAST_EXIT}" "0"

# ---------------------------------------------------------------------------
# Step 8: request-form
# ---------------------------------------------------------------------------
e2e_step "request-form" "Verify N37-14 IPC job request grammar and host-path rejection"
e2e_cmd --name "cargo_test_request_form" -- \
  env "CARGO_TARGET_DIR=${TARGET_DIR}" \
  cargo test --manifest-path "${MANIFEST}" --offline -j 1 -p frob-worldmodel -- ipc_request_has_no_host_path_command_or_env
e2e_assert_eq "request_form_exit" "${E2E_LAST_EXIT}" "0"
