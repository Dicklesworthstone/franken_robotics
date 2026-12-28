#!/usr/bin/env python3
"""Independent packet verifier for PILOT-FOUNDRY-02 (N31b-09, KILL-PACKET).

Completely separate from the Rust writer (`tools/pilots/foundry_packet/src/`),
using only Python's standard library. Recomputes every file's BLAKE3 digest,
checks all four no-authorization flags across manifest and every JSON section,
resolves the purchased actuator card with no price, checks harness nets and
schedule joints, independently parses STL/3MF/GLB/STEP from raw bytes, and
compares recomputed mass properties against `mass.json` and the analytic model.
"""

from __future__ import annotations

import argparse
import json
import math
import pathlib
import re
import struct
import sys
import xml.etree.ElementTree as ET
import zipfile
from typing import Any

# ---------------------------------------------------------------------------
# Pure-Python reference BLAKE3 (32-byte default output, RFC/official spec)
# ---------------------------------------------------------------------------

_IV = (
    0x6A09E667,
    0xBB67AE85,
    0x3C6EF372,
    0xA54FF53A,
    0x510E527F,
    0x9B05688C,
    0x1F83D9AB,
    0x5BE0CD19,
)
_MSG_PERM = (2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8)
_CHUNK_START = 1 << 0
_CHUNK_END = 1 << 1
_PARENT = 1 << 2
_ROOT = 1 << 3
_MASK32 = 0xFFFFFFFF


def _rotr32(x: int, n: int) -> int:
    return ((x >> n) | ((x << (32 - n)) & _MASK32)) & _MASK32


def _g(s: list[int], a: int, b: int, c: int, d: int, mx: int, my: int) -> None:
    s[a] = (s[a] + s[b] + mx) & _MASK32
    s[d] = _rotr32(s[d] ^ s[a], 16)
    s[c] = (s[c] + s[d]) & _MASK32
    s[b] = _rotr32(s[b] ^ s[c], 12)
    s[a] = (s[a] + s[b] + my) & _MASK32
    s[d] = _rotr32(s[d] ^ s[a], 8)
    s[c] = (s[c] + s[d]) & _MASK32
    s[b] = _rotr32(s[b] ^ s[c], 7)


def _compress(
    cv: tuple[int, ...],
    block_words: list[int],
    counter: int,
    block_len: int,
    flags: int,
) -> list[int]:
    s = [
        cv[0],
        cv[1],
        cv[2],
        cv[3],
        cv[4],
        cv[5],
        cv[6],
        cv[7],
        _IV[0],
        _IV[1],
        _IV[2],
        _IV[3],
        counter & _MASK32,
        (counter >> 32) & _MASK32,
        block_len,
        flags,
    ]
    m = list(block_words)
    for r in range(7):
        _g(s, 0, 4, 8, 12, m[0], m[1])
        _g(s, 1, 5, 9, 13, m[2], m[3])
        _g(s, 2, 6, 10, 14, m[4], m[5])
        _g(s, 3, 7, 11, 15, m[6], m[7])
        _g(s, 0, 5, 10, 15, m[8], m[9])
        _g(s, 1, 6, 11, 12, m[10], m[11])
        _g(s, 2, 7, 8, 13, m[12], m[13])
        _g(s, 3, 4, 9, 14, m[14], m[15])
        if r < 6:
            m = [m[i] for i in _MSG_PERM]
    for i in range(8):
        s[i] ^= s[i + 8]
        s[i + 8] ^= cv[i]
    return s


def _chunk_output(chunk: bytes, counter: int) -> tuple[tuple[int, ...], list[int], int, int, int]:
    cv = _IV
    if len(chunk) == 0:
        return cv, [0] * 16, counter, 0, _CHUNK_START | _CHUNK_END
    offset = 0
    total = len(chunk)
    blocks_compressed = 0
    while total - offset > 64:
        block = chunk[offset : offset + 64]
        words = list(struct.unpack("<16I", block))
        flags = _CHUNK_START if blocks_compressed == 0 else 0
        cv = tuple(_compress(cv, words, counter, 64, flags)[:8])
        offset += 64
        blocks_compressed += 1
    rem = chunk[offset:]
    padded = rem + b"\x00" * (64 - len(rem))
    words = list(struct.unpack("<16I", padded))
    flags = _CHUNK_END | (_CHUNK_START if blocks_compressed == 0 else 0)
    return cv, words, counter, len(rem), flags


def blake3_hex(data: bytes) -> str:
    """Compute canonical lowercase 64-hex BLAKE3 digest of `data`."""
    if len(data) <= 1024:
        cv, words, counter, blen, flags = _chunk_output(data, 0)
        out = _compress(cv, words, counter, blen, flags | _ROOT)[:8]
        return struct.pack("<8I", *out).hex()

    cv_stack: list[tuple[int, ...]] = []
    chunk_counter = 0
    pos = 0
    n = len(data)
    while pos < n:
        end = min(pos + 1024, n)
        chunk = data[pos:end]
        pos = end
        if pos == n:
            # Final chunk; defer compression until parent stack merges.
            cv, words, counter, blen, flags = _chunk_output(chunk, chunk_counter)
            if not cv_stack:
                out = _compress(cv, words, counter, blen, flags | _ROOT)[:8]
                return struct.pack("<8I", *out).hex()
            right_cv = tuple(_compress(cv, words, counter, blen, flags)[:8])
            while len(cv_stack) > 1:
                left_cv = cv_stack.pop()
                parent_words = list(left_cv) + list(right_cv)
                right_cv = tuple(_compress(_IV, parent_words, 0, 64, _PARENT)[:8])
            left_cv = cv_stack.pop()
            parent_words = list(left_cv) + list(right_cv)
            out = _compress(_IV, parent_words, 0, 64, _PARENT | _ROOT)[:8]
            return struct.pack("<8I", *out).hex()

        cv, words, counter, blen, flags = _chunk_output(chunk, chunk_counter)
        new_cv = tuple(_compress(cv, words, counter, blen, flags)[:8])
        total_chunks = chunk_counter + 1
        while (total_chunks & 1) == 0:
            left_cv = cv_stack.pop()
            parent_words = list(left_cv) + list(new_cv)
            new_cv = tuple(_compress(_IV, parent_words, 0, 64, _PARENT)[:8])
            total_chunks >>= 1
        cv_stack.append(new_cv)
        chunk_counter += 1

    raise AssertionError("unreachable")


# ---------------------------------------------------------------------------
# Independent geometry parsers (STL, 3MF, GLB, STEP Part-21)
# ---------------------------------------------------------------------------

def parse_binary_stl(raw: bytes) -> tuple[list[tuple[float, float, float]], list[tuple[int, int, int]]]:
    if len(raw) < 84:
        raise ValueError(f"STL shorter than 84 bytes ({len(raw)})")
    tri_count = struct.unpack_from("<I", raw, 80)[0]
    expected_len = 84 + 50 * tri_count
    if len(raw) != expected_len:
        raise ValueError(f"binary STL length {len(raw)} != expected {expected_len} for {tri_count} facets")
    vert_map: dict[tuple[float, float, float], int] = {}
    verts: list[tuple[float, float, float]] = []
    tris: list[tuple[int, int, int]] = []
    off = 84
    for _ in range(tri_count):
        # Skip 12-byte normal, read 3 vertices (9 x f32), skip 2-byte attr
        coords = struct.unpack_from("<9f", raw, off + 12)
        off += 50
        ids: list[int] = []
        for c in range(3):
            pt = (float(coords[c * 3]), float(coords[c * 3 + 1]), float(coords[c * 3 + 2]))
            idx = vert_map.get(pt)
            if idx is None:
                idx = len(verts)
                vert_map[pt] = idx
                verts.append(pt)
            ids.append(idx)
        tris.append((ids[0], ids[1], ids[2]))
    return verts, tris


def parse_3mf_to_si(raw: bytes) -> tuple[list[tuple[float, float, float]], list[tuple[int, int, int]], str]:
    import io

    with zipfile.ZipFile(io.BytesIO(raw), "r") as zf:
        if "3D/3dmodel.model" not in zf.namelist():
            raise ValueError("3MF archive missing 3D/3dmodel.model")
        xml_bytes = zf.read("3D/3dmodel.model")
    root = ET.fromstring(xml_bytes)
    unit = root.attrib.get("unit", "")
    scale_map = {"millimeter": 1e-3, "meter": 1.0, "centimeter": 1e-2, "micron": 1e-6}
    if unit not in scale_map:
        raise ValueError(f"unsupported 3MF unit attribute: {unit!r}")
    scale = scale_map[unit]

    verts: list[tuple[float, float, float]] = []
    tris: list[tuple[int, int, int]] = []
    for elem in root.iter():
        tag = elem.tag.rsplit("}", 1)[-1]
        if tag == "vertex":
            verts.append(
                (
                    float(elem.attrib["x"]) * scale,
                    float(elem.attrib["y"]) * scale,
                    float(elem.attrib["z"]) * scale,
                )
            )
        elif tag == "triangle":
            tris.append(
                (
                    int(elem.attrib["v1"]),
                    int(elem.attrib["v2"]),
                    int(elem.attrib["v3"]),
                )
            )
    if not verts or not tris:
        raise ValueError("3MF model contains no geometry")
    return verts, tris, unit


def parse_glb(raw: bytes) -> tuple[list[tuple[float, float, float]], list[tuple[int, int, int]]]:
    if len(raw) < 28 or raw[:4] != b"glTF":
        raise ValueError("invalid GLB magic")
    version, total_len = struct.unpack_from("<II", raw, 4)
    if version != 2 or total_len != len(raw):
        raise ValueError(f"GLB header mismatch version={version} total={total_len} actual={len(raw)}")
    json_len, json_type = struct.unpack_from("<I4s", raw, 12)
    if json_type != b"JSON":
        raise ValueError("GLB first chunk is not JSON")
    doc = json.loads(raw[20 : 20 + json_len].decode("utf-8"))
    bin_off = 20 + json_len
    bin_len, bin_type = struct.unpack_from("<I4s", raw, bin_off)
    if bin_type != b"BIN\x00":
        raise ValueError("GLB second chunk is not BIN")
    buf = raw[bin_off + 8 : bin_off + 8 + bin_len]

    prim = doc["meshes"][0]["primitives"][0]
    pos_acc = doc["accessors"][prim["attributes"]["POSITION"]]
    idx_acc = doc["accessors"][prim["indices"]]
    if pos_acc["componentType"] != 5126 or pos_acc["type"] != "VEC3":
        raise ValueError("GLB POSITION accessor is not f32 VEC3")
    if idx_acc["componentType"] != 5125 or idx_acc["type"] != "SCALAR":
        raise ValueError("GLB indices accessor is not u32 SCALAR")

    pos_bv = doc["bufferViews"][pos_acc["bufferView"]]
    idx_bv = doc["bufferViews"][idx_acc["bufferView"]]
    pos_start = pos_bv.get("byteOffset", 0) + pos_acc.get("byteOffset", 0)
    idx_start = idx_bv.get("byteOffset", 0) + idx_acc.get("byteOffset", 0)

    v_count = pos_acc["count"]
    i_count = idx_acc["count"]
    if i_count % 3 != 0:
        raise ValueError(f"GLB index count {i_count} not divisible by 3")

    verts = [
        tuple(float(v) for v in struct.unpack_from("<3f", buf, pos_start + i * 12))
        for i in range(v_count)
    ]
    tris = [
        struct.unpack_from("<3I", buf, idx_start + t * 12)
        for t in range(i_count // 3)
    ]
    return verts, tris


_STEP_INST_RE = re.compile(r"#(\d+)\s*=\s*([A-Z0-9_]+)\s*\((.*)\)\s*;\s*$")
_REF_RE = re.compile(r"#(\d+)")
_CART_RE = re.compile(r"\(\s*([^,]+)\s*,\s*([^,]+)\s*,\s*([^)]+)\s*\)\s*$")


def parse_faceted_step(raw: bytes) -> tuple[list[tuple[float, float, float]], list[tuple[int, int, int]], int]:
    text = raw.decode("ascii")
    if "ISO-10303-21;" not in text or "DATA;" not in text or "END-ISO-10303-21;" not in text:
        raise ValueError("STEP missing ISO-10303-21 envelope")
    data_section = text.split("DATA;", 1)[1].split("ENDSEC;", 1)[0]

    points: dict[int, tuple[float, float, float]] = {}
    loops: dict[int, list[int]] = {}
    bounds: dict[int, tuple[int, bool]] = {}
    faces: dict[int, list[int]] = {}
    shells: dict[int, list[int]] = {}
    breps: dict[int, int] = {}
    instance_count = 0

    for raw_line in data_section.splitlines():
        line = raw_line.strip()
        if not line:
            continue
        m = _STEP_INST_RE.match(line)
        if not m:
            raise ValueError(f"unrecognized STEP DATA line: {line[:80]}")
        instance_count += 1
        inst_id = int(m.group(1))
        entity = m.group(2)
        body = m.group(3)
        if entity == "CARTESIAN_POINT":
            cm = _CART_RE.search(body)
            if not cm:
                raise ValueError(f"malformed CARTESIAN_POINT #{inst_id}")
            points[inst_id] = (float(cm.group(1)), float(cm.group(2)), float(cm.group(3)))
        elif entity == "POLY_LOOP":
            loops[inst_id] = [int(r) for r in _REF_RE.findall(body)]
        elif entity == "FACE_OUTER_BOUND":
            refs = [int(r) for r in _REF_RE.findall(body)]
            if len(refs) != 1:
                raise ValueError(f"malformed FACE_OUTER_BOUND #{inst_id}")
            orient_t = ".T." in body
            orient_f = ".F." in body
            if orient_t == orient_f:
                raise ValueError(f"ambiguous FACE_OUTER_BOUND orientation #{inst_id}")
            bounds[inst_id] = (refs[0], orient_t)
        elif entity == "FACE":
            faces[inst_id] = [int(r) for r in _REF_RE.findall(body)]
        elif entity == "CLOSED_SHELL":
            shells[inst_id] = [int(r) for r in _REF_RE.findall(body)]
        elif entity == "FACETED_BREP":
            refs = [int(r) for r in _REF_RE.findall(body)]
            if len(refs) != 1:
                raise ValueError(f"malformed FACETED_BREP #{inst_id}")
            breps[inst_id] = refs[0]

    if len(breps) != 1:
        raise ValueError(f"expected 1 FACETED_BREP root, found {len(breps)}")
    shell_id = next(iter(breps.values()))
    face_ids = shells[shell_id]

    id_to_idx: dict[int, int] = {}
    verts: list[tuple[float, float, float]] = []
    tris: list[tuple[int, int, int]] = []
    for fid in face_ids:
        b_refs = faces[fid]
        if len(b_refs) != 1:
            raise ValueError(f"FACE #{fid} has {len(b_refs)} bounds (expected 1)")
        loop_id, orient_t = bounds[b_refs[0]]
        pt_refs = loops[loop_id]
        if len(pt_refs) != 3:
            raise ValueError(f"POLY_LOOP #{loop_id} has {len(pt_refs)} vertices (expected 3)")
        if not orient_t:
            pt_refs = [pt_refs[0], pt_refs[2], pt_refs[1]]
        tri_idx: list[int] = []
        for pid in pt_refs:
            idx = id_to_idx.get(pid)
            if idx is None:
                idx = len(verts)
                id_to_idx[pid] = idx
                verts.append(points[pid])
            tri_idx.append(idx)
        tris.append((tri_idx[0], tri_idx[1], tri_idx[2]))
    return verts, tris, instance_count


# ---------------------------------------------------------------------------
# Independent exact polyhedral mass, CoM, and centroidal inertia calculator
# ---------------------------------------------------------------------------

def polyhedral_mass_props(
    verts: list[tuple[float, float, float]],
    tris: list[tuple[int, int, int]],
    density: float,
) -> dict[str, Any]:
    vol6 = 0.0
    cx_num = cy_num = cz_num = 0.0
    c_xx = c_yy = c_zz = c_xy = c_xz = c_yz = 0.0
    for i0, i1, i2 in tris:
        ax, ay, az = verts[i0]
        bx, by, bz = verts[i1]
        cx, cy, cz = verts[i2]
        det = ax * (by * cz - bz * cy) + ay * (bz * cx - bx * cz) + az * (bx * cy - by * cx)
        vol6 += det
        cx_num += det * (ax + bx + cx)
        cy_num += det * (ay + by + cy)
        cz_num += det * (az + bz + cz)
        w = det / 120.0
        c_xx += w * (2.0 * (ax * ax + bx * bx + cx * cx + ax * bx + ax * cx + bx * cx))
        c_yy += w * (2.0 * (ay * ay + by * by + cy * cy + ay * by + ay * cy + by * cy))
        c_zz += w * (2.0 * (az * az + bz * bz + cz * cz + az * bz + az * cz + bz * cz))
        c_xy += w * (
            2.0 * (ax * ay + bx * by + cx * cy)
            + ax * by + bx * ay + ax * cy + cx * ay + bx * cy + cx * by
        )
        c_xz += w * (
            2.0 * (ax * az + bx * bz + cx * cz)
            + ax * bz + bx * az + ax * cz + cx * az + bx * cz + cx * bz
        )
        c_yz += w * (
            2.0 * (ay * az + by * bz + cy * cz)
            + ay * bz + by * az + ay * cz + cy * az + by * cz + cy * bz
        )

    vol = vol6 / 6.0
    mass = density * vol
    if abs(vol6) > 0.0:
        com = [cx_num / (4.0 * vol6), cy_num / (4.0 * vol6), cz_num / (4.0 * vol6)]
    else:
        com = [0.0, 0.0, 0.0]

    cxx = c_xx - vol * com[0] * com[0]
    cyy = c_yy - vol * com[1] * com[1]
    czz = c_zz - vol * com[2] * com[2]
    cxy = c_xy - vol * com[0] * com[1]
    cxz = c_xz - vol * com[0] * com[2]
    cyz = c_yz - vol * com[1] * com[2]

    inertia = [
        density * (cyy + czz),
        density * (cxx + czz),
        density * (cxx + cyy),
        -density * cxy,
        -density * cxz,
        -density * cyz,
    ]
    return {
        "volume_m3": vol,
        "mass_kg": mass,
        "com_m": com,
        "inertia_kgm2": inertia,
    }


def _is_finite_number(val: Any) -> bool:
    return isinstance(val, (int, float)) and not isinstance(val, bool) and math.isfinite(val)


def _props_finite(props: Any) -> bool:
    if not isinstance(props, dict):
        return False
    if not _is_finite_number(props.get("mass_kg")):
        return False
    if not _is_finite_number(props.get("volume_m3")):
        return False
    com = props.get("com_m")
    inertia = props.get("inertia_kgm2")
    if not isinstance(com, (list, tuple)) or len(com) != 3 or not all(_is_finite_number(v) for v in com):
        return False
    if not isinstance(inertia, (list, tuple)) or len(inertia) != 6 or not all(_is_finite_number(v) for v in inertia):
        return False
    return True


def _max_rel(a: float, b: float) -> float:
    if not (math.isfinite(a) and math.isfinite(b)):
        return math.inf
    return a if a >= b else b


def _json_safe(obj: Any) -> Any:
    if isinstance(obj, float):
        return obj if math.isfinite(obj) else None
    if isinstance(obj, dict):
        return {k: _json_safe(v) for k, v in obj.items()}
    if isinstance(obj, list):
        return [_json_safe(v) for v in obj]
    if isinstance(obj, tuple):
        return [_json_safe(v) for v in obj]
    return obj


def compare_props(ref: dict[str, Any], cand: dict[str, Any], length_ref: float) -> dict[str, float]:
    if (
        not _props_finite(ref)
        or not _props_finite(cand)
        or not _is_finite_number(length_ref)
        or length_ref <= 0.0
        or abs(ref["mass_kg"]) == 0.0
        or abs(ref["volume_m3"]) == 0.0
        or any(abs(ref["inertia_kgm2"][i]) == 0.0 for i in range(3))
    ):
        return {
            "volume_rel_diff": math.inf,
            "mass_rel_diff": math.inf,
            "com_abs_diff_m": math.inf,
            "com_rel_diff": math.inf,
            "inertia_rel_diff": math.inf,
            "max_rel_diff": math.inf,
        }
    volume_rel = abs(cand["volume_m3"] - ref["volume_m3"]) / abs(ref["volume_m3"])
    mass_rel = abs(cand["mass_kg"] - ref["mass_kg"]) / abs(ref["mass_kg"])
    com_abs = math.sqrt(sum((a - b) ** 2 for a, b in zip(cand["com_m"], ref["com_m"])))
    ref_com_norm = math.sqrt(sum(v * v for v in ref["com_m"]))
    com_rel = com_abs / max(ref_com_norm, length_ref)

    inertia_rel = 0.0
    for i in range(3):
        term = abs(cand["inertia_kgm2"][i] - ref["inertia_kgm2"][i]) / abs(ref["inertia_kgm2"][i])
        inertia_rel = _max_rel(inertia_rel, term)
    off_scale = abs(ref["inertia_kgm2"][2])
    for i in range(3, 6):
        term = abs(cand["inertia_kgm2"][i] - ref["inertia_kgm2"][i]) / off_scale
        inertia_rel = _max_rel(inertia_rel, term)
    max_rel = _max_rel(_max_rel(_max_rel(mass_rel, volume_rel), com_rel), inertia_rel)
    return {
        "volume_rel_diff": volume_rel,
        "mass_rel_diff": mass_rel,
        "com_abs_diff_m": com_abs,
        "com_rel_diff": com_rel,
        "inertia_rel_diff": inertia_rel,
        "max_rel_diff": max_rel,
    }


# ---------------------------------------------------------------------------
# Strict packet, authorization-flag, card, and cross-export verification
# ---------------------------------------------------------------------------

REQUIRED_FLAGS = (
    "execution_authorized",
    "hardware_safety_signoff",
    "sim_to_real_certified",
    "fabrication_released",
)
FORBIDDEN_PRICE_KEYS = {"price", "unit_price", "cost_usd", "price_usd", "currency"}


def check_four_flags(obj: Any, where: str, errors: list[str]) -> bool:
    if not isinstance(obj, dict):
        errors.append(f"{where}: flag-missing (authorization is not an object)")
        return False
    keys = set(obj.keys())
    req = set(REQUIRED_FLAGS)
    missing = sorted(req - keys)
    extra = sorted(keys - req)
    ok = True
    for k in missing:
        errors.append(f"{where}: flag-missing ({k})")
        ok = False
    for k in extra:
        errors.append(f"{where}: flag-extra-key ({k})")
        ok = False
    for k in REQUIRED_FLAGS:
        if k in obj:
            v = obj[k]
            if type(v) is not bool:
                errors.append(f"{where}: flag-not-literal ({k}={v!r})")
                ok = False
            elif v is True:
                errors.append(f"{where}: flag-true ({k}=true)")
                ok = False
    return ok


def has_price_key(obj: Any, prefix: str = "") -> str | None:
    if isinstance(obj, dict):
        for k, v in obj.items():
            kl = k.lower()
            p = f"{prefix}.{k}" if prefix else k
            if kl in FORBIDDEN_PRICE_KEYS:
                return p
            nested = has_price_key(v, p)
            if nested is not None:
                return nested
    elif isinstance(obj, list):
        for i, item in enumerate(obj):
            nested = has_price_key(item, f"{prefix}[{i}]")
            if nested is not None:
                return nested
    return None


def verify_packet(packet_dir: pathlib.Path, cards_dir: pathlib.Path, threshold: float = 1e-6) -> dict[str, Any]:
    errors: list[str] = []
    first_mismatch: dict[str, Any] | None = None

    def record_mismatch(file_rel: str, quantity: str, observed: Any, expected: Any, paths: list[str]) -> None:
        nonlocal first_mismatch
        if first_mismatch is None:
            first_mismatch = {
                "file": file_rel,
                "quantity": quantity,
                "observed": observed,
                "expected": expected,
                "paths": paths,
            }

    manifest_path = packet_dir / "manifest.json"
    if not manifest_path.is_file():
        return {"ok": False, "errors": [f"missing manifest.json at {manifest_path}"], "first_mismatch": None}

    manifest_bytes = manifest_path.read_bytes()
    manifest_blake3 = blake3_hex(manifest_bytes)
    manifest = json.loads(manifest_bytes.decode("utf-8"))

    if manifest.get("schema") != "frob.build/1":
        errors.append(f"manifest.json: schema-unknown ({manifest.get('schema')!r})")
    if manifest.get("units") != "SI":
        errors.append(f"manifest.json: units must be 'SI' (observed {manifest.get('units')!r})")
    if manifest.get("reality") != "no-claim":
        errors.append(f"manifest.json: reality must be 'no-claim' (observed {manifest.get('reality')!r})")
    if manifest.get("review") != "no-claim":
        errors.append(f"manifest.json: review must be 'no-claim' (observed {manifest.get('review')!r})")
    if manifest.get("exploratory") is not False:
        errors.append(f"manifest.json: exploratory must be false (observed {manifest.get('exploratory')!r})")
    if manifest.get("pilot_artifact") is not True:
        errors.append("manifest.json: pilot_artifact must be true for N31b-09 pilot artifacts")

    flags_ok = check_four_flags(manifest.get("authorization"), "manifest.json", errors)

    # Verify every listed file's path hygiene, size, and freshly recomputed BLAKE3 hash.
    listed = manifest.get("files", [])
    listed_paths: set[str] = set()
    file_digests: dict[str, str] = {}
    for entry in listed:
        rel = entry.get("path", "")
        if not rel or rel.startswith("/") or ".." in pathlib.PurePosixPath(rel).parts:
            errors.append(f"manifest.json: path-not-normalized ({rel!r})")
            continue
        listed_paths.add(rel)
        full = packet_dir / rel
        if not full.is_file():
            errors.append(f"{rel}: missing-file")
            continue
        raw = full.read_bytes()
        if len(raw) != entry.get("size"):
            errors.append(f"{rel}: size-mismatch (observed={len(raw)}, expected={entry.get('size')})")
            record_mismatch(rel, "size", len(raw), entry.get("size"), [str(full), str(manifest_path)])
        digest = blake3_hex(raw)
        file_digests[rel] = digest
        if digest != entry.get("blake3"):
            errors.append(f"{rel}: hash-mismatch (observed={digest}, expected={entry.get('blake3')})")
            record_mismatch(rel, "blake3", digest, entry.get("blake3"), [str(full), str(manifest_path)])

    # Check for unlisted files in the packet directory.
    for path in sorted(packet_dir.rglob("*")):
        if path.is_file():
            rel = path.relative_to(packet_dir).as_posix()
            if rel != "manifest.json" and rel not in listed_paths:
                errors.append(f"{rel}: unlisted-file")

    # Parse all required JSON sections and enforce the four flags on every section.
    sections: dict[str, dict[str, Any]] = {}
    for sec in ("parts.json", "mass.json", "tolerances.json", "harness.json", "schedule.json", "fab.json"):
        sec_path = packet_dir / sec
        if not sec_path.is_file():
            errors.append(f"{sec}: missing required section")
            continue
        sec_obj = json.loads(sec_path.read_text(encoding="utf-8"))
        sections[sec] = sec_obj
        if not check_four_flags(sec_obj.get("authorization"), sec, errors):
            flags_ok = False

    # Check purchased part card resolution and no-price invariant.
    card_resolved = False
    resolved_cards: dict[str, dict[str, Any]] = {}
    parts = sections.get("parts.json", {})
    price_hit = has_price_key(parts)
    if price_hit is not None:
        errors.append(f"parts.json: forbidden price key at {price_hit}")
    purchased = parts.get("purchased_parts", [])
    if len(purchased) != 1:
        errors.append(f"parts.json: expected 1 purchased part, found {len(purchased)}")
    cards_root = cards_dir.resolve()
    packet_root = packet_dir.resolve()
    for p in purchased:
        card_ref = p.get("card_ref", "")
        if (
            not isinstance(card_ref, str)
            or not card_ref
            or "/" in card_ref
            or "\\" in card_ref
            or ".." in pathlib.PurePosixPath(card_ref).parts
        ):
            errors.append(f"parts.json: invalid card_ref {card_ref!r}")
            continue
        card_path = (cards_dir / f"{card_ref}.fcard").resolve()
        if not card_path.is_relative_to(cards_root):
            errors.append(f"parts.json: card_ref escapes cards_dir ({card_ref!r})")
            continue
        if p.get("quantity") != 1:
            errors.append(f"parts.json: purchased part {p.get('id')} quantity != 1")
        if not card_path.is_file():
            errors.append(f"parts.json: unresolved card_ref {card_ref!r} (expected {card_path})")
            continue
        card_obj = json.loads(card_path.read_text(encoding="utf-8"))
        card_price = has_price_key(card_obj)
        if card_price is not None:
            errors.append(f"{card_path.name}: forbidden price key at {card_price}")
        if (
            card_obj.get("schema") != "frob.card/1"
            or card_obj.get("id") != card_ref
            or card_obj.get("kind") != "actuator"
            or not card_obj.get("provenance")
        ):
            errors.append(f"{card_path.name}: invalid frob.card/1 actuator card")
        else:
            resolved_cards[card_ref] = card_obj
            card_resolved = True

    # Check harness net has exactly 2 distinct ends.
    nets = sections.get("harness.json", {}).get("nets", [])
    net_ends_ok = len(nets) >= 1 and all(
        isinstance(n.get("ends"), list) and len(n["ends"]) == 2 and len(set(n["ends"])) == 2
        for n in nets
    )
    if not net_ends_ok:
        errors.append("harness.json: net must have exactly two distinct ends")

    # Check schedule joint references a resolved actuator card.
    joints = sections.get("schedule.json", {}).get("joints", [])
    schedule_card_ok = len(joints) >= 1 and all(
        j.get("actuator_card") in resolved_cards and j.get("quantity") == 1 for j in joints
    )
    if not schedule_card_ok:
        errors.append("schedule.json: joint actuator_card does not resolve to an actuator card")

    # Check tolerances and fab sections.
    if len(sections.get("tolerances.json", {}).get("features", [])) < 1:
        errors.append("tolerances.json: must list at least one toleranced feature")
    if sections.get("fab.json", {}).get("feasible") is not True:
        errors.append("fab.json: manufacturability report is not feasible")

    # Independent analytic model & cross-export geometry mass-property check.
    made_parts = parts.get("made_parts", [])
    if len(made_parts) != 1:
        errors.append(f"parts.json: expected 1 made part, found {len(made_parts)}")
        return {"ok": False, "errors": errors, "first_mismatch": first_mismatch}

    mp = made_parts[0]
    r_o = float(mp["r_outer_m"])
    r_i = float(mp["r_inner_m"])
    length_m = float(mp["length_m"])
    sides = int(mp["sides"])
    density = float(mp["density_kg_m3"])
    expected_tris = int(mp["triangles"])

    # Independent analytic faceted prism volume, mass, and inertia.
    dtheta = 2.0 * math.pi / sides
    area_fac = 0.5 * sides * math.sin(dtheta) * (r_o * r_o - r_i * r_i)
    vol_fac = area_fac * length_m
    mass_fac = density * vol_fac
    j_z = sides * (1.0 / 12.0) * math.sin(dtheta) * (2.0 + math.cos(dtheta)) * (r_o**4 - r_i**4)
    izz_fac = density * length_m * j_z
    # For regular N-gon (N divisible by 4), I_xx_2d = I_yy_2d = J_z / 2.
    ixx_fac = 0.5 * izz_fac + mass_fac * (length_m**2) / 12.0
    analytic_ref = {
        "volume_m3": vol_fac,
        "mass_kg": mass_fac,
        "com_m": [0.0, 0.0, 0.0],
        "inertia_kgm2": [ixx_fac, ixx_fac, izz_fac, 0.0, 0.0, 0.0],
    }

    if not _is_finite_number(threshold) or threshold < 0.0:
        errors.append(f"invalid non-finite or negative threshold: {threshold!r}")
    mass_sec = sections.get("mass.json", {})
    recorded_model_mass = mass_sec.get("model_mass")
    mass_rel_diff_max = 0.0
    if recorded_model_mass is not None:
        m_diff = compare_props(analytic_ref, recorded_model_mass, length_m)
        mass_rel_diff_max = _max_rel(mass_rel_diff_max, m_diff["max_rel_diff"])
        if (not math.isfinite(m_diff["max_rel_diff"])) or m_diff["max_rel_diff"] > threshold:
            errors.append(
                f"mass.json: model_mass differs from analytic model by {m_diff['max_rel_diff']:.3e} > {threshold:.1e}"
            )
            record_mismatch(
                "mass.json",
                "model_mass_rel_diff",
                m_diff["max_rel_diff"],
                threshold,
                [str(packet_dir / "mass.json")],
            )
    else:
        errors.append("mass.json: missing model_mass")

    geom_map = mp.get("geometry", {})
    format_results: dict[str, dict[str, Any]] = {}
    for fmt in ("stl", "3mf", "glb", "step"):
        rel = geom_map.get(fmt)
        if not isinstance(rel, str) or not rel:
            errors.append(f"parts.json: missing geometry entry for {fmt}")
            continue
        if rel.startswith("/") or "\\" in rel or ".." in pathlib.PurePosixPath(rel).parts:
            errors.append(f"parts.json: geometry path not normalized for {fmt} ({rel!r})")
            record_mismatch(rel, "path_not_normalized", rel, "normalized packet-relative path", [str(packet_dir / "parts.json")])
            continue
        if rel not in file_digests:
            errors.append(f"{rel}: geometry file not listed in manifest.json")
            record_mismatch(rel, "unmanifested_geometry", rel, "listed in manifest.json", [str(packet_dir / "manifest.json"), str(packet_dir / "parts.json")])
            continue
        fpath = (packet_dir / rel).resolve()
        if not fpath.is_relative_to(packet_root):
            errors.append(f"{rel}: geometry path escapes packet directory")
            record_mismatch(rel, "path_escapes_packet", str(fpath), str(packet_root), [str(packet_dir / "parts.json")])
            continue
        if not fpath.is_file():
            errors.append(f"{rel}: geometry file missing")
            continue
        raw = fpath.read_bytes()
        step_instances: int | None = None
        unit_attr: str | None = None
        try:
            if fmt == "stl":
                verts, tris = parse_binary_stl(raw)
            elif fmt == "3mf":
                verts, tris, unit_attr = parse_3mf_to_si(raw)
            elif fmt == "glb":
                verts, tris = parse_glb(raw)
            elif fmt == "step":
                verts, tris, step_instances = parse_faceted_step(raw)
            else:
                raise AssertionError(fmt)
        except (ValueError, TypeError, KeyError, IndexError, struct.error, zipfile.BadZipFile, ET.ParseError, OSError) as exc:
            errors.append(f"{rel}: failed to parse {fmt} geometry ({exc})")
            record_mismatch(rel, f"{fmt}_parse_error", str(exc), f"valid {fmt} geometry", [str(fpath)])
            continue

        props = polyhedral_mass_props(verts, tris, density)
        vol_ratio = props["volume_m3"] / vol_fac
        diff_vs_analytic = compare_props(analytic_ref, props, length_m)
        diff_vs_recorded = (
            compare_props(recorded_model_mass, props, length_m)
            if recorded_model_mass is not None
            else diff_vs_analytic
        )
        fmt_max_rel = _max_rel(diff_vs_analytic["max_rel_diff"], diff_vs_recorded["max_rel_diff"])
        mass_rel_diff_max = _max_rel(mass_rel_diff_max, fmt_max_rel)

        if len(tris) != expected_tris:
            errors.append(f"{rel}: triangle count {len(tris)} != expected {expected_tris}")
            record_mismatch(rel, "triangles", len(tris), expected_tris, [str(fpath)])
        if (not _props_finite(props)) or (not math.isfinite(fmt_max_rel)) or fmt_max_rel > threshold:
            errors.append(
                f"{rel}: mass-property relative diff {fmt_max_rel:.6e} > {threshold:.1e} (volume_ratio={vol_ratio:.6e})"
            )
            record_mismatch(
                rel,
                "mass_rel_diff",
                {"max_rel_diff": fmt_max_rel, "volume_ratio": vol_ratio, "mass_kg": props["mass_kg"]},
                {"threshold": threshold, "expected_mass_kg": analytic_ref["mass_kg"]},
                [str(fpath), str(packet_dir / "mass.json")],
            )
        if fmt == "step":
            expected_inst = 3 * len(tris) + len(verts) + 2
            if step_instances != expected_inst:
                errors.append(
                    f"{rel}: STEP instance count {step_instances} != formula 3F+V+2={expected_inst}"
                )

        # Compare against per-format entry stored in mass.json.
        formats_map = mass_sec.get("formats")
        rec_fmt = formats_map.get(fmt) if isinstance(formats_map, dict) else None
        if rec_fmt is None:
            errors.append(f"mass.json: missing formats[{fmt}] entry")
            record_mismatch(
                rel,
                f"mass.json[{fmt}]_missing",
                None,
                fmt,
                [str(packet_dir / "mass.json")],
            )
        else:
            rec_diff = compare_props(rec_fmt, props, length_m)
            mass_rel_diff_max = _max_rel(mass_rel_diff_max, rec_diff["max_rel_diff"])
            if (not math.isfinite(rec_diff["max_rel_diff"])) or rec_diff["max_rel_diff"] > threshold:
                errors.append(
                    f"{rel}: independent recomputation differs from mass.json[{fmt}] by {rec_diff['max_rel_diff']:.6e}"
                )
                record_mismatch(
                    rel,
                    f"mass.json[{fmt}]_rel_diff",
                    rec_diff["max_rel_diff"],
                    threshold,
                    [str(fpath), str(packet_dir / "mass.json")],
                )

        format_results[fmt] = {
            "path": rel,
            "blake3": file_digests[rel],
            "bytes": len(raw),
            "vertices": len(verts),
            "triangles": len(tris),
            "volume_m3": props["volume_m3"],
            "volume_ratio": vol_ratio,
            "mass_kg": props["mass_kg"],
            "com_m": props["com_m"],
            "inertia_kgm2": props["inertia_kgm2"],
            "max_rel_diff": fmt_max_rel,
            "step_instances": step_instances,
            "unit_attr": unit_attr,
        }

    return {
        "ok": len(errors) == 0,
        "manifest_blake3": manifest_blake3,
        "verified_file_count": len(listed_paths),
        "flags_all_false": flags_ok,
        "card_resolved": card_resolved,
        "net_ends_ok": net_ends_ok,
        "schedule_card_ok": schedule_card_ok,
        "mass_rel_diff_max": mass_rel_diff_max,
        "threshold": threshold,
        "analytic_model": analytic_ref,
        "formats": format_results,
        "first_mismatch": first_mismatch,
        "errors": errors,
    }


def main() -> int:
    parser = argparse.ArgumentParser(description="Independent verifier for PILOT-FOUNDRY-02 build packet")
    parser.add_argument("--packet-dir", required=True, type=pathlib.Path)
    parser.add_argument("--cards-dir", required=True, type=pathlib.Path)
    parser.add_argument("--threshold", type=float, default=1e-6)
    args = parser.parse_args()

    result = verify_packet(args.packet_dir, args.cards_dir, args.threshold)
    print(json.dumps(_json_safe(result), sort_keys=True, allow_nan=False))
    return 0 if result["ok"] else 1


if __name__ == "__main__":
    sys.exit(main())
