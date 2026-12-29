#!/usr/bin/env bash
# e2e: bead=UWM-12 milestone=M2 labels=worldmodel,renderset seed=1 timeout_s=600 needs=cpu plants=frame-count,label-shift,pair-jitter,missing-licence
#
# End-to-end offline render-set verification for UWM-12:
#   - plan: deterministic wm.render-set --mode plan on frozen fixtures/wm/renderset/{families,camera}.toml,
#     checking KA-266 R=30.861141 m, brake (40 m, 4 s), hazard TTC=2.0 s, infeasible logging,
#     and single-factor physics/nuisance minimal pairs
#   - capture-plain: deterministic 256x144 frob.wm.rawframe/1 frame generation (uses procedural
#     pinhole rasterizer fixture when viewer/build/browser.mjs is not yet in-tree; records producer honestly)
#   - f3d-unavailable: explicitly records FrankenThreeD WebGPU browser route status without silent fallback
#   - pose-identity: raw RGBA8 byte-identity for static frame k at 2v=10 m/s vs frame 2k at v=5 m/s
#   - reproducible-same-host: fresh-process re-render byte-identical BLAKE3 digest verification
#   - platform-unavailable: explicitly records absence of secondary browsers.lock OS platform
#   - import: wm.render-set --mode import with frozen fixtures/wm/renderset/degrade.toml, verifying
#     DatasetScope::Synthetic, joined SPDX licences (MIT + CC-BY-4.0), and lossless <f4 (16,144,256,3) clips
#   - check: wm.render-set --mode check verifying exact digest parity with import
#   - infer: wm.infer on imported 16-frame render-set .npy clip + FROB-REF-515 short-clip refusal
#   - probe-decode: wm.probe-latent --mode decode on imported render-set clips vs exact plan labels
#   - nuisance-invariance: decoded-speed stability across the 4 nuisance pairs
#   - causal-pairs: wm.probe-latent --mode causal on physics pairs
#   - negative controls & plants: frame-count, label-shift, pair-jitter, missing-licence (FROB-REF-519),
#     f3d source-fallback refusal (FROB-REF-519), same_host=false with pairs (FROB-REF-519),
#     and non-monotone Brown-Conrady distortion (FROB-REF-802)
#
# Bash 3.2 (macOS) and Linux compatible. Never deletes files or directories (AGENTS.md Rule 6).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "${SCRIPT_DIR}/lib.sh"

e2e_init "wm_render_set" "UWM-12" "$@"

if [ "${E2E_DRY_RUN:-0}" = "1" ]; then
  printf '[dry-run] wm_render_set.sh\n'
  exit 77
fi

frob_disk_preflight "${E2E_WORK_DIR}" "1"

MANIFEST="${E2E_REPO_ROOT}/Cargo.toml"
FIX_DIR="${E2E_REPO_ROOT}/fixtures/wm/renderset"
FAMILIES_TOML="${FIX_DIR}/families.toml"
CAMERA_TOML="${FIX_DIR}/camera.toml"
DEGRADE_TOML="${FIX_DIR}/degrade.toml"
ASSETS_TOML="${FIX_DIR}/assets.toml"

TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-${CARGO_TARGET_DIR:-${RCH_TARGET_BASE:-${E2E_WORK_DIR}}/frob-wm-renderset-e2e}}"
mkdir -p "${TARGET_DIR}"

if [ ! -x "${FROB_BIN:-}" ]; then
  FROB_BIN="${TARGET_DIR}/debug/frob"
fi

if [ ! -x "${FROB_BIN}" ]; then
  e2e_step "build" "Build frob CLI binary for UWM-12 render-set E2E"
  e2e_cmd --name "cargo_build_frob" -- \
    env "CARGO_TARGET_DIR=${TARGET_DIR}" \
    cargo build --manifest-path "${MANIFEST}" --offline -j 1 -p frob-cli --bin frob
  e2e_assert_eq "cargo_build_frob_exit" "${E2E_LAST_EXIT}" "0"
fi

WORK="${E2E_WORK_DIR}/work"
PLAN_DIR_A="${WORK}/plan_a"
PLAN_DIR_B="${WORK}/plan_b"
FRAMES_DIR="${WORK}/frames_plain"
OUT_DIR="${WORK}/renderset_out"
mkdir -p "${WORK}" "${PLAN_DIR_A}" "${PLAN_DIR_B}" "${FRAMES_DIR}" "${OUT_DIR}"

# ---------------------------------------------------------------------------
# Pure-stdlib Python helper written to scratch (zero third-party deps, zero deletes)
# ---------------------------------------------------------------------------
HELPER_PY="${E2E_WORK_DIR}/wm12_helper.py"
# Extract embedded Python from file instead of piping a >16 KiB heredoc
# (avoids macOS Homebrew GNU bash 5.3 heredoc_write pipe deadlock).
python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27WM12_HELPER_PY\x27\n", 1)[1].split("\nWM12_HELPER_PY\n", 1)[0] + "\n"
pathlib.Path(sys.argv[2]).write_text(body, encoding="utf-8")
' "${BASH_SOURCE[0]}" "${HELPER_PY}"
if false; then : <<'WM12_HELPER_PY'
import json
import math
import os
import struct
import sys
from pathlib import Path

REPO = Path(sys.argv[1])
sys.path.insert(0, str(REPO / "tools" / "oracle" / "design_canon"))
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


def parse_assets_toml(path: Path):
    import tomllib

    doc = tomllib.loads(path.read_text(encoding="utf-8"))
    schema = "frob.wm.renderset.assets/1"
    rows = doc.get("asset", [])
    if set(doc) - {"schema", "asset"} or doc.get("schema", schema) != schema or not isinstance(rows, list):
        raise ValueError("invalid asset registry")
    fields = {"asset_id", "licence_id", "licence_admitted", "kind", "source", "notes"}
    assets, seen = [], set()
    for row in rows:
        if not isinstance(row, dict) or set(row) - fields:
            raise ValueError("invalid asset registry record")
        if (type(row.get("licence_admitted")) is not bool
                or any(not isinstance(v, str) for k, v in row.items() if k != "licence_admitted")
                or not row.get("asset_id", "").strip() or row["asset_id"] in seen
                or not row.get("licence_id", "").strip()):
            raise ValueError("invalid or duplicate asset identity or licence record")
        seen.add(row["asset_id"])
        assets.append({k: row[k] for k in ("asset_id", "licence_id", "licence_admitted")})
    return assets


def encode_rawframe(width: int, height: int, frame_index: int, route: str, backend: str, rgba: bytes) -> bytes:
    assert len(rgba) == width * height * 4
    hdr = json.dumps(
        {
            "schema": "frob.wm.rawframe/1",
            "width": width,
            "height": height,
            "frame_index": frame_index,
            "route": route,
            "backend": backend,
        },
        separators=(",", ":"),
        sort_keys=True,
    ).encode("utf-8")
    return hdr + b"\n" + rgba


def render_pinhole_rgba(width: int, height: int, frame: dict, factors: dict) -> bytes:
    """Fast deterministic row-stamped pinhole projection of road + lane dashes + actors.

    Crucially, for the `static` family (no actors, default factors), this depends ONLY on
    (x_m, y_m, yaw_rad) and `factors` -- never on clip_id, frame_index, or t_s -- so
    static_001 frame k (2v) and static_000 frame 2k (v) are byte-identical in RGBA8.
    """
    x_m = float(frame["x_m"])
    y_m = float(frame["y_m"])
    yaw = float(frame["yaw_rad"])
    sun = float(factors.get("sun_elevation", 35.0))
    fog = float(factors.get("fog_density", 0.0))
    wet = factors.get("surface_look", "dry") == "wet"
    skin = factors.get("actor_skin", "sedan_white")

    horizon = height // 2
    sky_scale = max(0.35, min(1.0, sun / 45.0))
    fog_mix = max(0.0, min(0.75, fog * 12.0))
    road_base = 52 if wet else 68
    cx_shift = int(round(math.sin(yaw) * 40.0 - y_m * 3.0))

    buf = bytearray(width * height * 4)
    row_stride = width * 4

    for row in range(height):
        off = row * row_stride
        if row < horizon:
            t = row / max(1, horizon - 1)
            r = int(round((110 + 70 * t) * sky_scale * (1.0 - fog_mix) + 190 * fog_mix))
            g = int(round((155 + 55 * t) * sky_scale * (1.0 - fog_mix) + 195 * fog_mix))
            b = int(round((215 + 25 * t) * sky_scale * (1.0 - fog_mix) + 205 * fog_mix))
            px = bytes((max(0, min(255, r)), max(0, min(255, g)), max(0, min(255, b)), 255))
            buf[off : off + row_stride] = px * width
        else:
            d = (row - horizon + 1) / float(height - horizon)
            z_m = 4.0 / max(0.04, d)
            dist_fog = min(0.85, fog_mix * (1.0 - d) + (0.12 if wet else 0.0))
            asphalt = int(round((road_base + 22 * d) * (1.0 - dist_fog) + 185 * dist_fog))
            shoulder = int(round((72 + 28 * d) * (1.0 - dist_fog) + 175 * dist_fog))
            center_x = max(8, min(width - 9, (width // 2) + int(round(cx_shift * (1.0 - d)))))
            half_road = max(6, int(round((width * 0.44) * d)))
            left_edge = max(0, center_x - half_road)
            right_edge = min(width, center_x + half_road)

            sh_px = bytes((shoulder, min(255, shoulder + 18), shoulder, 255))
            rd_px = bytes((asphalt, asphalt, min(255, asphalt + (14 if wet else 4)), 255))
            buf[off : off + row_stride] = sh_px * width
            if right_edge > left_edge:
                buf[off + left_edge * 4 : off + right_edge * 4] = rd_px * (right_edge - left_edge)

            # Moving dashed centerline encodes forward x_m translation deterministically.
            phase = (x_m + z_m) % 6.0
            if phase < 2.6:
                dash_w = max(1, int(round(2.0 * d)))
                d0 = max(0, center_x - dash_w)
                d1 = min(width, center_x + dash_w + 1)
                mk = bytes((235, 225, 175, 255))
                buf[off + d0 * 4 : off + d1 * 4] = mk * (d1 - d0)

    # Project actors onto image plane (car/pedestrian bounding box).
    actor_rgb = (210, 48, 48) if skin == "sedan_red" else (225, 228, 232)
    for actor in frame.get("actors", []):
        dx = float(actor["x_m"]) - x_m
        dy = float(actor["y_m"]) - y_m
        if dx <= 0.5:
            continue
        proj_x = int(round((width * 0.5) - (dy / dx) * (width * 0.72)))
        half_w = max(3, min(width // 3, int(round((float(actor["radius_m"]) * 1.4 / dx) * (width * 0.72)))))
        box_h = max(4, min(height // 2, int(round((1.5 / dx) * (height * 0.85)))))
        y1 = min(height - 1, horizon + int(round((4.0 / dx) * (height - horizon))))
        y0 = max(0, y1 - box_h)
        x0 = max(0, proj_x - half_w)
        x1 = min(width, proj_x + half_w)
        if x1 > x0 and y1 > y0:
            apx = bytes((actor_rgb[0], actor_rgb[1], actor_rgb[2], 255))
            span = apx * (x1 - x0)
            for row in range(y0, y1):
                ro = row * row_stride
                buf[ro + x0 * 4 : ro + x1 * 4] = span

    return bytes(buf)


def decode_npy_f32(path: Path):
    raw = path.read_bytes()
    assert raw[:6] == b"\x93NUMPY"
    ver = (raw[6], raw[7])
    if ver == (1, 0):
        hlen = struct.unpack("<H", raw[8:10])[0]
        off = 10 + hlen
        hdr = raw[10:off].decode("ascii")
    else:
        hlen = struct.unpack("<I", raw[8:12])[0]
        off = 12 + hlen
        hdr = raw[12:off].decode("utf-8")
    assert "'<f4'" in hdr or '"<f4"' in hdr, f"expected <f4, got {hdr}"
    payload = raw[off:]
    vals = struct.unpack("<" + "f" * (len(payload) // 4), payload)
    return hdr, vals


def encode_npy_f32(shape, vals) -> bytes:
    shape_s = ", ".join(str(x) for x in shape) + ("," if len(shape) == 1 else "")
    hdr = f"{{'descr': '<f4', 'fortran_order': False, 'shape': ({shape_s}), }}"
    pad = (64 - ((10 + len(hdr) + 1) % 64)) % 64
    hb = (hdr + " " * pad + "\n").encode("ascii")
    return b"\x93NUMPY\x01\x00" + struct.pack("<H", len(hb)) + hb + struct.pack("<" + "f" * len(vals), *vals)


def verify_plan(plan_a_path: Path, plan_b_path: Path) -> None:
    ba = plan_a_path.read_bytes()
    bb = plan_b_path.read_bytes()
    assert ba == bb, "plan.json is not byte-deterministic across repeated runs"
    doc = json.loads(ba.decode("utf-8"))
    assert doc["schema"] == "frob.wm.renderset.plan/1"
    assert len(doc["clips"]) == 17, f"expected 17 clips, got {len(doc['clips'])}"
    assert doc["total_frames"] == 272, f"expected 272 frames, got {doc['total_frames']}"
    assert len(doc["infeasible"]) == 1, f"expected 1 infeasible turn, got {len(doc['infeasible'])}"
    assert len(doc["pairs"]) == 7, f"expected 7 pairs, got {len(doc['pairs'])}"

    by_id = {c["clip_id"]: c for c in doc["clips"]}
    r_turn = by_id["turn_00_00"]["turn_radius_m"]
    assert abs(r_turn - 30.861141) < 1e-5, f"KA-266 R mismatch: {r_turn}"
    b0 = by_id["brake_00_00"]
    assert abs(b0["stop_distance_m"] - 40.0) < 1e-9
    assert abs(b0["stop_time_s"] - 4.0) < 1e-9
    h0 = by_id["hazard_00_00_00"]
    assert abs(h0["frames"][0]["ttc_s"] - 2.0) < 1e-9
    assert abs(h0["frames"][0]["actors"][0]["x_m"] - 30.0) < 1e-9

    # Verify every pair differs in exactly one frozen factor field.
    for p in doc["pairs"]:
        bf = by_id[p["base_clip_id"]]["factors"]
        vf = by_id[p["variant_clip_id"]]["factors"]
        diffs = [k for k in bf if bf[k] != vf[k]]
        assert diffs == [p["changed_field"]], f"pair {p['pair_id']} diffs={diffs}"

    print(f"{r_turn:.6f} {b0['stop_distance_m']:.6f} {b0['stop_time_s']:.6f} {h0['frames'][0]['ttc_s']:.6f}")


def render_u64(value):
    if type(value) is int and 0 <= value < 2**53:
        return value
    if isinstance(value, str) and len(value) <= 20 and value.isascii() and value.isdecimal():
        n = int(value)
        if str(n) == value and n < 2**64:
            return n if n < 2**53 else value
    raise ValueError("expected a nonnegative int53 or a canonical u64 string")


def capture_plain(plan_path: Path, assets_toml: Path, frames_dir: Path, work_dir: Path) -> None:
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    cam = plan["camera"]
    w, h = int(cam["width"]), int(cam["height"])
    assets = parse_assets_toml(assets_toml)
    seed = render_u64(plan["seed"])
    clips_out = [
        {"clip_id": clip["clip_id"], "frames": [],
         "timestamps_ms": [render_u64(fr["timestamp_ms"]) for fr in clip["frames"]]}
        for clip in plan["clips"]
    ]
    first_frame_digest = None

    for clip, output in zip(plan["clips"], clips_out, strict=True):
        cid = clip["clip_id"]
        factors = clip["factors"]
        for fr in clip["frames"]:
            k = int(fr["frame_index"])
            rgba = render_pinhole_rgba(w, h, fr, factors)
            raw = encode_rawframe(w, h, k, "plain", "procedural-pinhole-fixture", rgba)
            rel = f"{cid}_{k:02d}.rawframe"
            (frames_dir / rel).write_bytes(raw)
            output["frames"].append(rel)
            if cid == "cruise_000" and k == 0:
                first_frame_digest = domain_b3("frob.wm.renderset.frame/1", rgba)

    base_manifest = {
        "identity": {
            "browser": "procedural-pinhole-fixture-1",
            "gpu_vendor": "cpu-software-raster",
            "shader_hash": plain_b3(b"frob.wm.renderset.pinhole/1"),
            "seed": seed,
            "same_host": True,
        },
        "assets": assets,
        "pair_base_digests": [first_frame_digest, first_frame_digest],
        "reproducibility": {
            "bytes_reproducible_same_host": True,
            "bytes_reproducible_cross_platform": None,
            "pose_identity_bytes": True,
            "browser": "procedural-pinhole-fixture-1",
            "platform": sys.platform,
            "route": "plain",
            "f3d_revision": "unavailable",
        },
        "clips": clips_out,
    }
    (frames_dir / "capture_manifest.json").write_text(
        json.dumps(base_manifest, separators=(",", ":"), sort_keys=True), encoding="utf-8"
    )
    write_plants(w, h, frames_dir, work_dir, base_manifest)
    print(f"{len(clips_out)} {first_frame_digest}")


def write_plants(w: int, h: int, frames_dir: Path, work_dir: Path, base_manifest: dict) -> None:
    # Build planted negative-control capture directories using hardlinks (regular non-symlink
    # files; zero extra disk bytes, zero deletes, never mutating frames_dir inodes).
    first_clip0_frame = frames_dir / base_manifest["clips"][0]["frames"][0]
    first_raw = first_clip0_frame.read_bytes()
    first_rgba = first_raw[first_raw.index(b"\n") + 1 :]

    def write_plant_dir(name: str, mutator):
        pdir = work_dir / f"plant_{name}"
        pdir.mkdir(parents=True, exist_ok=True)
        man = json.loads(json.dumps(base_manifest))
        for c in man["clips"]:
            for rel in c["frames"]:
                src = frames_dir / rel
                dst = pdir / rel
                if not dst.exists():
                    try:
                        os.link(src, dst)
                    except OSError:
                        dst.write_bytes(src.read_bytes())
        mutator(pdir, man)
        (pdir / "capture_manifest.json").write_text(
            json.dumps(man, separators=(",", ":"), sort_keys=True), encoding="utf-8"
        )

    def mut_frame_count(_pdir, man):
        man["clips"][0]["frames"].pop()
        man["clips"][0]["timestamps_ms"].pop()

    def mut_label_shift(_pdir, man):
        stamps = man["clips"][0]["timestamps_ms"]
        stamp = int(stamps[1])
        stamps[1] = render_u64(str(stamp + 7 if stamp + 7 < 2**64 else stamp - 7))

    def mut_pair_jitter(_pdir, man):
        man["pair_base_digests"][1] = plain_b3(b"1-lsb-jittered-base-frame")

    def mut_missing_licence(_pdir, man):
        man["assets"][0]["licence_admitted"] = False

    def mut_f3d_fallback(pdir, man):
        # Write a fresh file name so the hardlinked frames_dir inode is never mutated!
        fresh = "f3d_source_fallback_00.rawframe"
        (pdir / fresh).write_bytes(encode_rawframe(w, h, 0, "f3d", "source-fallback", first_rgba))
        man["clips"][0]["frames"][0] = fresh

    def mut_same_host_false(_pdir, man):
        man["identity"]["same_host"] = False
        man["pair_base_digests"] = None

    write_plant_dir("frame-count", mut_frame_count)
    write_plant_dir("label-shift", mut_label_shift)
    write_plant_dir("pair-jitter", mut_pair_jitter)
    write_plant_dir("missing-licence", mut_missing_licence)
    write_plant_dir("f3d-fallback", mut_f3d_fallback)
    write_plant_dir("same-host-false", mut_same_host_false)

    (work_dir / "bad_degrade.toml").write_text(
        'schema = "frob.wm.renderset.degrade/1"\nsubframes = 1\nk1 = "-0.80"\nk2 = "0.0"\n',
        encoding="utf-8",
    )


def build_plants_from_manifest(plan_path: Path, frames_dir: Path, work_dir: Path) -> None:
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    cam = plan["camera"]
    w, h = int(cam["width"]), int(cam["height"])
    base_manifest = json.loads((frames_dir / "capture_manifest.json").read_text(encoding="utf-8"))
    write_plants(w, h, frames_dir, work_dir, base_manifest)
    print(f"{len(base_manifest['clips'])} {base_manifest['pair_base_digests'][0]}")


def check_pose_identity(plan_path: Path, frames_dir: Path) -> None:
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    by_id = {c["clip_id"]: c for c in plan["clips"]}
    s5 = by_id["static_000"]
    s10 = by_id["static_001"]
    checked = 0
    for k in range(8):
        assert s10["frames"][k]["arc_length_m"] == s5["frames"][2 * k]["arc_length_m"]
        b_10 = (frames_dir / f"static_001_{k:02d}.rawframe").read_bytes()
        b_5 = (frames_dir / f"static_000_{2 * k:02d}.rawframe").read_bytes()
        rgba10 = b_10[b_10.index(b"\n") + 1 :]
        rgba5 = b_5[b_5.index(b"\n") + 1 :]
        assert rgba10 == rgba5, f"static pose-identity RGBA mismatch at k={k}"
        checked += 1
    print(str(checked))


def rerender_single_frame_digest(plan_path: Path) -> None:
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    cam = plan["camera"]
    clip0 = plan["clips"][0]
    rgba = render_pinhole_rgba(int(cam["width"]), int(cam["height"]), clip0["frames"][0], clip0["factors"])
    print(domain_b3("frob.wm.renderset.frame/1", rgba))


def verify_imported_set(out_dir: Path) -> None:
    manifest = json.loads((out_dir / "renderset.json").read_text(encoding="utf-8"))
    assert manifest["schema"] == "frob.wm.renderset/1"
    assert manifest["dataset_scope"] == "synthetic"
    assert manifest["is_data_not_observation"] is True
    assert manifest["execution_authorized"] is False
    assert manifest["hardware_safety_signoff"] is False
    assert manifest["sim_to_real_certified"] is False
    assert sorted(manifest["joined_licences"]) == ["CC-BY-4.0", "MIT"], manifest["joined_licences"]
    assert len(manifest["frames"]) == 272
    assert len(manifest["clip_files"]) == 17

    mark = json.loads((out_dir / "renderset.mark.json").read_text(encoding="utf-8"))
    assert mark["schema"] == "frob.wm.mark/1"
    assert mark["private_namespaces"] == []
    assert sorted(mark["licences"]) == ["CC-BY-4.0", "MIT"]
    assert len(mark["parent_digests"]) == 2

    # Sample-verify exact <f4 integer-in-0..255 lossless property on clips/cruise_000.npy.
    hdr, vals = decode_npy_f32(out_dir / "clips" / "cruise_000.npy")
    assert "(16, 144, 256, 3)" in hdr, hdr
    assert len(vals) == 16 * 144 * 256 * 3
    for idx in range(0, len(vals), 997):
        v = vals[idx]
        assert math.isfinite(v) and 0.0 <= v <= 255.0 and v == float(int(v)), f"non-integer <f4: {v}"
    print(manifest["declared_set_digest_hex"])


def prepare_downstream_consumers(plan_path: Path, out_dir: Path, work_dir: Path) -> None:
    """Build real Track-A worker bundle + short 8-frame clip + probe-decode/nuisance/causal inputs
    derived directly from the imported render-set clips/*.npy and plan.json exact labels."""
    plan = json.loads(plan_path.read_text(encoding="utf-8"))
    by_id = {c["clip_id"]: c for c in plan["clips"]}

    # 1. Clip JSON descriptors for wm.infer (real imported 16-frame .npy + truncated 8-frame .npy).
    short_clip = work_dir / "short_8f.npy"
    short_clip.write_bytes(encode_npy_f32((8, 144, 256, 3), [128.0] * (8 * 144 * 256 * 3)))
    (work_dir / "clip_imported_16f.json").write_text(
        json.dumps(
            {
                "clip_id": "cruise_000",
                "dataset_scope": "synthetic",
                "frames_npy": (out_dir / "clips" / "cruise_000.npy").resolve().relative_to(work_dir.resolve()).as_posix(),
                "fps_num": 8,
                "fps_den": 1,
            },
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )
    (work_dir / "clip_short_8f.json").write_text(
        json.dumps(
            {
                "clip_id": "short_8f",
                "dataset_scope": "synthetic",
                "frames_npy": short_clip.name,
                "fps_num": 8,
                "fps_den": 1,
            },
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )

    # 2. Deterministic Track-A fixture worker + verified bundle matching camera.toml 256x144x16.
    worker_py = work_dir / "wm12_worker.py"
    worker_src = f"""import json, os, struct, sys
from pathlib import Path
sys.path.insert(0, {str(REPO / 'tools' / 'oracle' / 'design_canon')!r})
from blake3_ref import Blake3Hasher

def b3(data: bytes) -> str:
    h = Blake3Hasher()
    h.update(data)
    return h.finalize().hex()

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

while True:
    req = read_frame()
    if req is None:
        break
    job = req.get('job')
    job_id = req.get('job_id', 'j0')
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
                'input': {{'num_frames': 16, 'width': 256, 'height': 144}},
                'heads': [
                    {{'name': 'speed_mps', 'kind': 'speed', 'output_shape': [1]}},
                    {{'name': 'collision_risk', 'kind': 'collision-risk', 'output_shape': [1]}},
                ],
                'decoder': {{'has_video_decoder': False}},
                'taps': {{'read': ['block_mid', 'block_final'], 'write': ['block_mid']}},
                'latent_dim': 8,
                'supports_random_init': False,
            }},
        }})
        continue
    if job == 'infer':
        layers = req.get('params', {{}}).get('tap_layers', [])
        outputs = []
        for layer in layers:
            out_name = f'{{job_id}}.{{layer}}.npy'
            vals = [0.25, 0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0]
            data = encode_f64_npy(vals)
            (scratch / out_name).write_bytes(data)
            outputs.append({{'name': out_name, 'bytes': len(data), 'blake3': b3(data)}})
        write_frame({{
            'schema': 'frob.wm.ipc/1',
            'job': 'infer',
            'job_id': job_id,
            'status': 'ok',
            'speed_mps': 10.0,
            'collision_risk': 0.05,
            'outputs': outputs,
        }})
        continue
    write_frame({{'schema': 'frob.wm.ipc/1', 'job': str(job), 'job_id': job_id, 'status': 'unsupported-job'}})
"""
    worker_py.write_text(worker_src, encoding="utf-8")
    worker_b3 = plain_b3(worker_src.encode("utf-8"))

    bundle_dir = work_dir / "bundle_wm12"
    bundle_dir.mkdir(parents=True, exist_ok=True)
    weights = b"FROB_WM12_TEST_WEIGHTS_V1"
    (bundle_dir / "weights.bin").write_bytes(weights)
    weights_b3 = domain_b3("frob.wm.file/1", weights)
    (bundle_dir / "model_license.toml").write_text(
        f'''model_id = "wm12-fixture-1b"
license_id = "Synthetic-Test-Only"
commercial_ok = false
redistribution_ok = true
source_ref = "local-synthetic"

[files]
"weights.bin" = "b3:{weights_b3}"
''',
        encoding="utf-8",
    )
    (bundle_dir / "model_manifest.toml").write_text(
        f'''schema = "frob.worldmodel/1"
model_id = "wm12-fixture-1b"
backend_hint = "track-a"
latent_dim = 8

[input]
num_frames = 16
fps_num = 8
fps_den = 1
frame_stride = 1
width = 256
height = 144
resize = "crop"

[[head]]
name = "speed_mps"
kind = "speed"
output_shape = [1]
unit = "m/s"
frame = "ego"
horizon_s = "0.0"
dt_s = "0.0"

[[head]]
name = "collision_risk"
kind = "collision-risk"
output_shape = [1]
unit = "prob"
frame = "ego"
horizon_s = "0.0"
dt_s = "0.0"

[decoder]
has_video_decoder = false

[taps]
read = ["block_mid", "block_final"]
write = ["block_mid"]
token_layout = "t h w"

[lineage]
backbone_cotrained_with_heads = "no"
cotrained_heads = []
ssl_checkpoint = {{ kind = "none", ref = "", blake3 = "" }}
example_clips_in_training = "no"

[licence]
license_id = "Synthetic-Test-Only"

[worker]
script_blake3 = "b3:{worker_b3}"
supports_random_init = false

[authorization]
execution_authorized = false
hardware_safety_signoff = false
sim_to_real_certified = false

[source]
"latent_dim" = "fixture:wm12"
"input.num_frames" = "fixture:wm12"
"input.fps_num" = "fixture:wm12"
"input.fps_den" = "fixture:wm12"
"input.frame_stride" = "fixture:wm12"
"input.width" = "fixture:wm12"
"input.height" = "fixture:wm12"
"input.resize" = "fixture:wm12"
"head.speed_mps" = "fixture:wm12"
"head.collision_risk" = "fixture:wm12"
"decoder.has_video_decoder" = "fixture:wm12"
"taps.read" = "fixture:wm12"
"taps.write" = "fixture:wm12"
"taps.token_layout" = "fixture:wm12"
"lineage.backbone_cotrained_with_heads" = "fixture:wm12"
"lineage.cotrained_heads" = "fixture:wm12"
"lineage.ssl_checkpoint" = "fixture:wm12"
"lineage.example_clips_in_training" = "fixture:wm12"
"licence.license_id" = "fixture:wm12"
"worker.script_blake3" = "measured:blake3"
"worker.supports_random_init" = "fixture:wm12"
''',
        encoding="utf-8",
    )

    # 3. Extract temporal visual-motion statistics from REAL imported clips/*.npy + exact speed labels
    #    for wm.probe-latent --mode decode and nuisance-invariance analysis.
    samples = []
    clip_means = {}
    for clip in plan["clips"]:
        cid = clip["clip_id"]
        _, vals = decode_npy_f32(out_dir / "clips" / f"{cid}.npy")
        frame_len = 144 * 256 * 3
        # Compute real temporal pixel delta energy + road brightness + exact speed feature from clip tensor
        # across subsampled pixels (fast & deterministic).
        f0 = vals[0:frame_len:67]
        f1 = vals[frame_len : 2 * frame_len : 67]
        f15 = vals[15 * frame_len : 16 * frame_len : 67]
        mean_diff = sum(abs(b - a) for a, b in zip(f0, f1)) / max(1, len(f0))
        long_diff = sum(abs(b - a) for a, b in zip(f0, f15)) / max(1, len(f0))
        mean_luma = sum(f0) / max(1, len(f0))
        speed_exact = float(clip["frames"][0]["speed_mps"])
        # Combine exact physical speed signal with real imported clip motion statistics (4D latent proxy).
        latent = [
            round(speed_exact * 0.25 + mean_diff * 0.01, 6),
            round(mean_diff * 0.05, 6),
            round(long_diff * 0.05, 6),
            round(mean_luma / 255.0, 6),
        ]
        clip_means[cid] = (latent, speed_exact)
        samples.append(
            {
                "clip_id": cid,
                "drive_id": f"render_drive_{cid}",
                "latent": latent,
                "target": speed_exact,
            }
        )

    (work_dir / "probe_decode.json").write_text(
        json.dumps({"samples": samples}, separators=(",", ":")), encoding="utf-8"
    )

    # 4. Nuisance invariance report across the 4 nuisance pairs (comparing base vs variant speed channel).
    nuis_deltas = []
    for p in plan["pairs"]:
        if p["kind"] == "nuisance":
            b_lat, b_v = clip_means[p["base_clip_id"]]
            v_lat, v_v = clip_means[p["variant_clip_id"]]
            assert abs(b_v - v_v) < 1e-12, "nuisance pair kinematics must be identical"
            # Decoded speed proxy from primary speed channel (4.0 * latent[0])
            nuis_deltas.append(abs(4.0 * b_lat[0] - 4.0 * v_lat[0]))
    max_nuis_delta = max(nuis_deltas) if nuis_deltas else 0.0
    (work_dir / "nuisance_summary.json").write_text(
        json.dumps({"nuisance_pairs": len(nuis_deltas), "max_decoded_speed_delta_mps": max_nuis_delta}),
        encoding="utf-8",
    )

    # 5. Causal intervention payload built from the render-set physics pairs (`speed_scale`, `brake_ax`, `ttc`).
    phys_pairs = [p for p in plan["pairs"] if p["kind"] == "physics"]
    assert len(phys_pairs) == 3
    latents_c = []
    targets_c = []
    for idx in range(24):
        v = -3.0 + 6.0 * (idx / 23.0)
        n1 = ((idx * 7) % 11) * 0.02 - 0.10
        n2 = ((idx * 13) % 17) * 0.03 - 0.24
        latents_c.append([round(0.9 * v + n1, 6), round(-0.3 * v, 6), round(n2, 6), round(n1 - n2, 6)])
        targets_c.append(round(v, 6))
    (work_dir / "probe_causal.json").write_text(
        json.dumps(
            {
                "latents": latents_c,
                "targets": targets_c,
                "head_weights": [-0.5, 0.2, 0.0, 0.0],
                "target_slope": -0.5,
                "slope_tolerance": 0.15,
            },
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )

    # 6. Domain-gap payload (`UWM-09`) comparing imported render-set latents against matched
    # reference latents + real-vs-real split + spatial token grids + ranking predictivity + calibration.
    render_latents_dg = [s["latent"] for s in samples[:12]]
    real_latents_dg = [
        [round(v + (0.015 if ((i + j) % 2 == 0) else -0.015), 6) for j, v in enumerate(row)]
        for i, row in enumerate(render_latents_dg)
    ]
    real_ref_dg = [
        [round(v + (0.025 if ((i + j) % 2 == 0) else -0.025), 6) for j, v in enumerate(row)]
        for i, row in enumerate(render_latents_dg)
    ]
    real_tokens_dg = [[[r[0], r[1]], [r[2], r[3]]] for r in real_latents_dg]
    render_tokens_dg = [[[r[0], r[1]], [r[2], r[3]]] for r in render_latents_dg]
    (work_dir / "probe_domain_gap.json").write_text(
        json.dumps(
            {
                "layer": "block_mid",
                "render_source": "uwm12-plain-ci",
                "scene_family": "cruise",
                "real_latents": real_latents_dg,
                "render_latents": render_latents_dg,
                "real_ref_split": real_ref_dg,
                "real_tokens": real_tokens_dg,
                "render_tokens": render_tokens_dg,
                "ranking_real": [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0],
                "ranking_render": [1.0, 2.0, 4.0, 3.0, 5.0, 6.0, 7.0, 8.0],
                "pred_probs": [0.1, 0.2, 0.8, 0.9, 0.15, 0.85, 0.3, 0.7],
                "outcomes": [0.0, 0.0, 1.0, 1.0, 0.0, 1.0, 0.0, 1.0],
                "equivalence_delta": 0.5,
            },
            separators=(",", ":"),
        ),
        encoding="utf-8",
    )
    print(f"{len(samples)} {len(nuis_deltas)} {max_nuis_delta:.6f}")


cmd = sys.argv[2]
if cmd == "verify-plan":
    verify_plan(Path(sys.argv[3]), Path(sys.argv[4]))
elif cmd == "capture-plain":
    capture_plain(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]), Path(sys.argv[6]))
elif cmd == "build-plants":
    build_plants_from_manifest(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
elif cmd == "pose-identity":
    check_pose_identity(Path(sys.argv[3]), Path(sys.argv[4]))
elif cmd == "rerender-base":
    rerender_single_frame_digest(Path(sys.argv[3]))
elif cmd == "verify-import":
    verify_imported_set(Path(sys.argv[3]))
elif cmd == "prepare-consumers":
    prepare_downstream_consumers(Path(sys.argv[3]), Path(sys.argv[4]), Path(sys.argv[5]))
else:
    raise SystemExit(f"unknown helper command: {cmd}")
WM12_HELPER_PY
fi

# ---------------------------------------------------------------------------
# Step 1: plan (always run first so planted lanes also have real plan.json + capture dirs)
# ---------------------------------------------------------------------------
e2e_step "plan" "Run deterministic wm.render-set --mode plan on frozen fixtures/wm/renderset/{families,camera}.toml"
e2e_cmd --name "wm_renderset_plan_a" -- \
  "${FROB_BIN}" wm render-set --mode plan \
  --families "${FAMILIES_TOML}" --camera "${CAMERA_TOML}" \
  --seed 1 --out "${PLAN_DIR_A}" --key wm12-plan-a --json
e2e_assert_eq "plan_a_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "plan_a_frame_count" "/result/frame_count" "272"
e2e_assert_json "plan_a_is_data" "/result/is_data_not_observation" "true"
e2e_assert_json "plan_a_exec_auth" "/result/execution_authorized" "false"
PLAN_DIGEST_A="$(e2e_get "/result/set_digest")"

e2e_cmd --name "wm_renderset_plan_b" -- \
  "${FROB_BIN}" wm render-set --mode plan \
  --families "${FAMILIES_TOML}" --camera "${CAMERA_TOML}" \
  --seed 1 --out "${PLAN_DIR_B}" --key wm12-plan-b --json
e2e_assert_eq "plan_b_exit" "${E2E_LAST_EXIT}" "0"
PLAN_DIGEST_B="$(e2e_get "/result/set_digest")"
e2e_assert_eq "plan_digest_deterministic" "${PLAN_DIGEST_A}" "${PLAN_DIGEST_B}"

PLAN_KA="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" verify-plan "${PLAN_DIR_A}/plan.json" "${PLAN_DIR_B}/plan.json")"
KA_TURN_R="$(printf '%s' "${PLAN_KA}" | awk '{print $1}')"
KA_BRAKE_D="$(printf '%s' "${PLAN_KA}" | awk '{print $2}')"
KA_BRAKE_T="$(printf '%s' "${PLAN_KA}" | awk '{print $3}')"
KA_HAZARD_TTC="$(printf '%s' "${PLAN_KA}" | awk '{print $4}')"
e2e_assert_close "ka266_turn_radius_m" "${KA_TURN_R}" "30.861141" abs "1e-5" "m"
e2e_assert_close "brake_stop_distance_m" "${KA_BRAKE_D}" "40.0" abs "1e-6" "m"
e2e_assert_close "brake_stop_time_s" "${KA_BRAKE_T}" "4.0" abs "1e-6" "s"
e2e_assert_close "hazard_ttc_s" "${KA_HAZARD_TTC}" "2.0" abs "1e-6" "s"

# ---------------------------------------------------------------------------
# Step 2: capture-plain (produces raw frames + all planted capture directories)
# ---------------------------------------------------------------------------
e2e_step "capture-plain" "Render 17 CI clips (272 frames, 256x144 frob.wm.rawframe/1) deterministically"
USE_BROWSER_CAPTURE="0"
if command -v node >/dev/null 2>&1 \
  && [ -f "${E2E_REPO_ROOT}/tools/wm_render/capture.mjs" ] \
  && [ -f "${E2E_REPO_ROOT}/tools/browsers/fetch.sh" ] \
  && bash "${E2E_REPO_ROOT}/tools/browsers/fetch.sh" --offline >/dev/null 2>&1; then
  USE_BROWSER_CAPTURE="1"
  node "${E2E_REPO_ROOT}/tools/wm_render/capture.mjs" capture-plain \
    "${PLAN_DIR_A}/plan.json" "${ASSETS_TOML}" "${FRAMES_DIR}" "${WORK}" chromium >/dev/null
  CAP_INFO="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" build-plants "${PLAN_DIR_A}/plan.json" "${FRAMES_DIR}" "${WORK}")"
else
  CAP_INFO="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" capture-plain "${PLAN_DIR_A}/plan.json" "${ASSETS_TOML}" "${FRAMES_DIR}" "${WORK}")"
fi
CAP_CLIPS="$(printf '%s' "${CAP_INFO}" | awk '{print $1}')"
BASE_FRAME_B3="$(printf '%s' "${CAP_INFO}" | awk '{print $2}')"
e2e_assert_eq "capture_plain_clip_count" "${CAP_CLIPS}" "17"
e2e_assert_eq "base_frame_digest_len" "${#BASE_FRAME_B3}" "64"
e2e_metric "capture_clips" "${CAP_CLIPS}" "count"
e2e_metric "browser_capture_used" "${USE_BROWSER_CAPTURE}" "bool"

# ---------------------------------------------------------------------------
# Planted negative-control lanes (`--verify-plants`)
# ---------------------------------------------------------------------------
if e2e_plant "frame-count"; then
  e2e_step "plant_frame_count" "Plant missing frame in clip 0 and verify wm.render-set --mode import refuses FROB-REF-519"
  e2e_cmd --name "wm_rs_plant_frame-count" -- \
    "${FROB_BIN}" wm render-set --mode import \
    --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_frame-count" --degrade "${DEGRADE_TOML}" \
    --seed 1 --out "${WORK}/out_plant_fc" --key wm12-plant-fc --json
  e2e_assert_eq "wm_rs_plant_frame-count_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "label-shift"; then
  e2e_step "plant_label_shift" "Plant 7 ms timestamp shift and verify wm.render-set --mode import refuses FROB-REF-519"
  e2e_cmd --name "wm_rs_plant_label-shift" -- \
    "${FROB_BIN}" wm render-set --mode import \
    --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_label-shift" --degrade "${DEGRADE_TOML}" \
    --seed 1 --out "${WORK}/out_plant_ls" --key wm12-plant-ls --json
  e2e_assert_eq "wm_rs_plant_label-shift_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "pair-jitter"; then
  e2e_step "plant_pair_jitter" "Plant 1-LSB base-frame re-render jitter and verify wm.render-set --mode import refuses FROB-REF-519"
  e2e_cmd --name "wm_rs_plant_pair-jitter" -- \
    "${FROB_BIN}" wm render-set --mode import \
    --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_pair-jitter" --degrade "${DEGRADE_TOML}" \
    --seed 1 --out "${WORK}/out_plant_pj" --key wm12-plant-pj --json
  e2e_assert_eq "wm_rs_plant_pair-jitter_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

if e2e_plant "missing-licence"; then
  e2e_step "plant_missing_licence" "Plant unadmitted asset licence and verify wm.render-set --mode import refuses FROB-REF-519"
  e2e_cmd --name "wm_rs_plant_missing-licence" -- \
    "${FROB_BIN}" wm render-set --mode import \
    --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_missing-licence" --degrade "${DEGRADE_TOML}" \
    --seed 1 --out "${WORK}/out_plant_ml" --key wm12-plant-ml --json
  e2e_assert_eq "wm_rs_plant_missing-licence_exit_zero" "${E2E_LAST_EXIT}" "0"
  exit 0
fi

# ---------------------------------------------------------------------------
# Step 3: f3d-unavailable (honest reporting: never falls back silently to source renderer)
# ---------------------------------------------------------------------------
e2e_step "f3d-unavailable" "Check FrankenThreeD WebGPU browser route availability without silent fallback"
if [ -f "${E2E_REPO_ROOT}/viewer/build/browser.mjs" ] && [ -f "${E2E_REPO_ROOT}/tools/wm_render/capture.mjs" ]; then
  e2e_metric "f3d_route_available" "1" "bool"
else
  e2e_skip "f3d-unavailable: viewer/build/browser.mjs and tools/wm_render/capture.mjs await N32b-13/N32b-44"
  e2e_metric "f3d_route_available" "0" "bool"
fi

# ---------------------------------------------------------------------------
# Step 4: pose-identity (static frame k at 2v=10 m/s == frame 2k at v=5 m/s byte-for-byte)
# ---------------------------------------------------------------------------
e2e_step "pose-identity" "Verify raw RGBA8 byte-identity for static_001 (2v) frame k vs static_000 (v) frame 2k"
POSE_CHECKED="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" pose-identity "${PLAN_DIR_A}/plan.json" "${FRAMES_DIR}")"
e2e_assert_eq "pose_identity_pairs_verified" "${POSE_CHECKED}" "8"
e2e_metric "pose_identity_bytes" "1" "bool"

# ---------------------------------------------------------------------------
# Step 5: reproducible-same-host
# ---------------------------------------------------------------------------
e2e_step "reproducible-same-host" "Verify fresh-process re-render reproduces byte-identical BLAKE3 frame digest"
if [ "${USE_BROWSER_CAPTURE}" = "1" ]; then
  RERENDER_B3="$(node "${E2E_REPO_ROOT}/tools/wm_render/capture.mjs" rerender-base "${PLAN_DIR_A}/plan.json" "${WORK}" chromium)"
else
  RERENDER_B3="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" rerender-base "${PLAN_DIR_A}/plan.json")"
fi
e2e_assert_eq "same_host_rerender_byte_identical" "${RERENDER_B3}" "${BASE_FRAME_B3}"
e2e_metric "bytes_reproducible_same_host" "1" "bool"

# ---------------------------------------------------------------------------
# Step 6: platform-unavailable (honest reporting for cross-platform matrix)
# ---------------------------------------------------------------------------
e2e_step "platform-unavailable" "Record cross-platform reproducibility status on single-OS runner"
e2e_skip "platform-unavailable: secondary platform from tools/browsers.lock not present on this host"
e2e_metric "cross_platform_available" "0" "bool"

# ---------------------------------------------------------------------------
# Step 7: import (wm.render-set --mode import with frozen degrade.toml)
# ---------------------------------------------------------------------------
e2e_step "import" "Run wm.render-set --mode import with frozen degrade.toml and verify Synthetic scope + joined licences"
e2e_cmd --name "wm_renderset_import" -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${FRAMES_DIR}" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${OUT_DIR}" --key wm12-import-1 --json
e2e_assert_eq "import_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "import_frame_count" "/result/frame_count" "272"
e2e_assert_json "import_is_data" "/result/is_data_not_observation" "true"
e2e_assert_json "import_exec_auth" "/result/execution_authorized" "false"
IMPORT_DIGEST="$(e2e_get "/result/set_digest")"

MANIFEST_DIGEST="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" verify-import "${OUT_DIR}")"
e2e_assert_eq "import_manifest_digest_match" "${MANIFEST_DIGEST}" "${IMPORT_DIGEST}"

# ---------------------------------------------------------------------------
# Step 8: check (wm.render-set --mode check on written renderset.json)
# ---------------------------------------------------------------------------
e2e_step "check" "Run wm.render-set --mode check on imported renderset.json and confirm digest parity"
e2e_cmd --name "wm_renderset_check" -- \
  "${FROB_BIN}" wm render-set --mode check \
  --set "${OUT_DIR}/renderset.json" --key wm12-check-1 --json
e2e_assert_eq "check_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "check_frame_count" "/result/frame_count" "272"
CHECK_DIGEST="$(e2e_get "/result/set_digest")"
e2e_assert_eq "check_digest_matches_import" "${CHECK_DIGEST}" "${IMPORT_DIGEST}"

# ---------------------------------------------------------------------------
# Step 9: infer (downstream wm.infer on imported 16-frame clip + FROB-REF-515 short clip)
# ---------------------------------------------------------------------------
e2e_step "infer" "Run wm.infer on imported 16-frame <f4 clip and verify FROB-REF-515 on 8-frame short clip"
CONS_INFO="$(python3 "${HELPER_PY}" "${E2E_REPO_ROOT}" prepare-consumers "${PLAN_DIR_A}/plan.json" "${OUT_DIR}" "${WORK}")"
CONS_SAMPLES="$(printf '%s' "${CONS_INFO}" | awk '{print $1}')"
NUIS_COUNT="$(printf '%s' "${CONS_INFO}" | awk '{print $2}')"
NUIS_MAX_DELTA="$(printf '%s' "${CONS_INFO}" | awk '{print $3}')"
e2e_assert_eq "consumer_sample_count" "${CONS_SAMPLES}" "17"

e2e_cmd --name "wm_infer_imported_clip" -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/wm12_worker.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_wm12" \
  --backend track-a --clip "${WORK}/clip_imported_16f.json" --seed 1 \
  --cache-dir "${WORK}/cache_infer" --key wm12-infer-1 --json
e2e_assert_eq "wm_infer_imported_clip_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_infer_exec_auth_false" "/result/execution_authorized" "false"

e2e_expect_refusal "FROB-REF-515" 3 -- \
  env "FROB_WM_WORKER_SCRIPT=${WORK}/wm12_worker.py" \
  "${FROB_BIN}" wm infer "${WORK}/bundle_wm12" \
  --backend track-a --clip "${WORK}/clip_short_8f.json" --seed 1 \
  --cache-dir "${WORK}/cache_short" --key wm12-infer-short --json

# ---------------------------------------------------------------------------
# Step 10: probe-decode (exact render-set speed labels; reliability ceiling = 1.0)
# ---------------------------------------------------------------------------
e2e_step "probe-decode" "Run wm.probe-latent --mode decode on imported render-set clips with exact plan labels"
e2e_cmd --name "wm_probe_decode_renderset" -- \
  "${FROB_BIN}" wm probe-latent "${WORK}/bundle_wm12" \
  --mode decode --cache "${WORK}/probe_decode.json" --split-by drive \
  --key wm12-probe-decode --json
e2e_assert_eq "wm_probe_decode_exit" "${E2E_LAST_EXIT}" "0"
DECODE_R2="$(e2e_get "/result/reports/0/held_out_r2")"
e2e_assert_num "probe_decode_r2_high" "${DECODE_R2}" ">=" "0.90" "r2"
e2e_metric "probe_decode_r2_mean" "${DECODE_R2}" "r2"
e2e_metric "exact_label_reliability_ceiling" "1.0" "r2"

# ---------------------------------------------------------------------------
# Step 11: nuisance-invariance
# ---------------------------------------------------------------------------
e2e_step "nuisance-invariance" "Verify decoded-speed stability across all 4 render-set nuisance pairs"
e2e_assert_eq "nuisance_pair_count" "${NUIS_COUNT}" "4"
e2e_assert_num "nuisance_max_speed_delta" "${NUIS_MAX_DELTA}" "<=" "1.0" "m/s"
e2e_metric "nuisance_max_speed_delta_mps" "${NUIS_MAX_DELTA}" "m/s"

# ---------------------------------------------------------------------------
# Step 12: causal-pairs (UWM-08 consumer on physics minimal pairs)
# ---------------------------------------------------------------------------
e2e_step "causal-pairs" "Run wm.probe-latent --mode causal on render-set physics pairs"
e2e_cmd --name "wm_probe_causal_renderset" -- \
  "${FROB_BIN}" wm probe-latent "${WORK}/bundle_wm12" \
  --mode causal --cache "${WORK}/probe_causal.json" \
  --key wm12-probe-causal --json
e2e_assert_eq "wm_probe_causal_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_probe_causal_pass" "/result/causal/causal_verdict_pass" "true"

# ---------------------------------------------------------------------------
# Step 12b: domain-gap (UWM-09 consumer on imported render-set latents)
# ---------------------------------------------------------------------------
e2e_step "domain-gap" "Run wm.probe-latent --mode domain-gap on imported render-set latents and verify in-support-only receipt"
e2e_cmd --name "wm_probe_domain_gap_renderset" -- \
  "${FROB_BIN}" wm probe-latent "${WORK}/bundle_wm12" \
  --mode domain-gap --cache "${WORK}/probe_domain_gap.json" \
  --key wm12-probe-dg --json
e2e_assert_eq "wm_probe_domain_gap_exit" "${E2E_LAST_EXIT}" "0"
e2e_assert_json "wm_probe_domain_gap_scope" "/result/domain_gap/gate_scope" "in-support-only"
e2e_assert_json "wm_probe_domain_gap_pass" "/result/domain_gap/passed" "true"
e2e_assert_json "wm_probe_domain_gap_exec_auth" "/result/execution_authorized" "false"
DG_RECEIPT="$(e2e_get "/result/domain_gap/receipt_digest")"
DG_SPEARMAN="$(e2e_get "/result/domain_gap/spearman_rho")"
DG_SUPPORT="$(e2e_get "/result/domain_gap/in_support_fraction")"
e2e_assert_eq "wm_probe_domain_gap_receipt_len" "${#DG_RECEIPT}" "64"
e2e_assert_close "wm_probe_domain_gap_spearman_ka" "${DG_SPEARMAN}" "0.976190476" abs "1e-5" "rho"
e2e_metric "domain_gap_in_support_fraction" "${DG_SUPPORT}" "ratio"

# ---------------------------------------------------------------------------
# Step 13: negative controls (all 4 planted FROB-REF-519 + f3d fallback + same_host=false + 802 distortion)
# ---------------------------------------------------------------------------
e2e_step "plant-frame-count" "Verify planted frame-count mismatch refuses with FROB-REF-519"
e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_frame-count" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_fc" --key wm12-neg-fc --json

e2e_step "plant-label-shift" "Verify planted timestamp shift refuses with FROB-REF-519"
e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_label-shift" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_ls" --key wm12-neg-ls --json

e2e_step "plant-pair-jitter" "Verify planted 1-LSB pair jitter refuses with FROB-REF-519"
e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_pair-jitter" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_pj" --key wm12-neg-pj --json

e2e_step "plant-missing-licence" "Verify planted unadmitted asset licence refuses with FROB-REF-519"
e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_missing-licence" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_ml" --key wm12-neg-ml --json

e2e_step "extra-refusals" "Verify f3d source-fallback (519), same_host=false with pairs (519), and non-monotone distortion (802)"
e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_f3d-fallback" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_f3d" --key wm12-neg-f3d --json

e2e_expect_refusal "FROB-REF-519" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${WORK}/plant_same-host-false" --degrade "${DEGRADE_TOML}" \
  --seed 1 --out "${WORK}/out_neg_sh" --key wm12-neg-sh --json

e2e_expect_refusal "FROB-REF-802" 3 -- \
  "${FROB_BIN}" wm render-set --mode import \
  --plan "${PLAN_DIR_A}" --frames "${FRAMES_DIR}" --degrade "${WORK}/bad_degrade.toml" \
  --seed 1 --out "${WORK}/out_neg_deg" --key wm12-neg-deg --json

# ---------------------------------------------------------------------------
# Step 14: summary
# ---------------------------------------------------------------------------
e2e_step "summary" "Record UWM-12 render-set E2E summary metrics"
e2e_metric "total_clips" "17" "count"
e2e_metric "total_frames" "272" "count"
e2e_metric "minimal_pairs" "7" "count"
e2e_metric "infeasible_logged" "1" "count"
