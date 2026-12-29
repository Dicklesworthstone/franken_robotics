#!/usr/bin/env bash
# Self-test for the independent reference canonicalizer (`tools/oracle/design_canon/`, N14a-26).
# Verifies:
#   1. Published BLAKE3 standard hash and derive_key test vectors.
#   2. `shortest_decimal` on 1/8, 1/3, 1/40, 7/6, 3/1, -0, 420/1000, 0.30000000000000001.
#   3. `format_turn_ratio` / angle conversion on 45 deg, 360 deg, -30 deg, -160 deg, 0.125 turn, 1.5708 rad.
#   4. Duplicate-key refusal on `{"a":1,"a":2}` and escaped depth-8 duplicates.
#   5. Minimal string escaping (`\n` -> `\u000a`, U+007F and non-ASCII raw) and code-point key sorting.
#
# Never deletes files or directories (COMMON.md 9b).

set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"

# Invoke embedded Python via file read instead of a >16 KiB heredoc pipe
# (avoids macOS Homebrew GNU bash 5.3 heredoc_write pipe deadlock).
python3 -B -c '
import pathlib, sys
src = pathlib.Path(sys.argv[1]).read_text(encoding="utf-8")
body = src.split(": <<\x27DESIGN_CANON_SELFTEST_PY\x27\n", 1)[1].split("\nDESIGN_CANON_SELFTEST_PY\n", 1)[0] + "\n"
sys.argv = [sys.argv[1], *sys.argv[2:]]
exec(compile(body, sys.argv[0], "exec"), {"__name__": "__main__", "__file__": sys.argv[0]})
' "${BASH_SOURCE[0]}" "${SCRIPT_DIR}"
exit $?
if false; then : <<'DESIGN_CANON_SELFTEST_PY'
from fractions import Fraction
import json
import sys

sys.path.insert(0, sys.argv[1])

import blake3_ref
import canon
import units

# 1. BLAKE3 published vectors (hash + derive_key + domain separation)
blake3_ref.run_blake3_vectors()

# 2. shortest_decimal known answers (N14a-26 test plan + N14a-01)
assert units.shortest_decimal(Fraction(1, 8)) == "0.125"
assert units.shortest_decimal(Fraction(1, 3)) == "1/3"
assert units.shortest_decimal(Fraction(1, 40)) == "0.025"
assert units.shortest_decimal(Fraction(7, 6)) == "7/6"
assert units.shortest_decimal(Fraction(3, 1)) == "3"
assert units.shortest_decimal(Fraction(0, 1)) == "0"
assert units.shortest_decimal(units.parse_exact_magnitude("-0")) == "0"
assert units.canonicalize_quantity_string("420 mm", "length")[0] == "0.42 m"
assert units.canonicalize_quantity_string("2.5 mm", "length")[0] == "0.0025 m"
assert units.canonicalize_quantity_string("1/3 m", "length")[0] == "1/3 m"
assert units.canonicalize_quantity_string("1e-3 m", "length")[0] == "0.001 m"
assert units.canonicalize_quantity_string("-0 m", "length")[0] == "0 m"
assert (
    units.canonicalize_quantity_string("0.30000000000000001 m", "length")[0]
    == "0.30000000000000001 m"
)
assert units.canonicalize_quantity_string("29.97 Hz", "frequency")[0] == "29.97 Hz"
assert units.canonicalize_quantity_string("4000 USD", "currency")[0] == "4000 USD"

# 3. turn_ratio known answers (45 deg, 360 deg, -30 deg, -160 deg, 0.125 turn, 1.5708 rad)
assert units.canonicalize_quantity_string("45 deg", "angle")[0] == "1/8 turn"
assert units.canonicalize_quantity_string("0.125 turn", "angle")[0] == "1/8 turn"
assert units.canonicalize_quantity_string("360 deg", "angle")[0] == "1 turn"
assert units.canonicalize_quantity_string("0 deg", "angle")[0] == "0 turn"
assert units.canonicalize_quantity_string("-30 deg", "angle")[0] == "-1/12 turn"
assert units.canonicalize_quantity_string("-160 deg", "angle")[0] == "-4/9 turn"
assert units.canonicalize_quantity_string("150 deg", "angle")[0] == "5/12 turn"
assert units.canonicalize_quantity_string("1.5708 rad", "angle")[0] == "1.5708 rad"

# 4. Duplicate-key detection on {"a":1,"a":2} and escaped depth-8 duplicates
try:
    canon.parse_raw_json(b'{"a":1,"a":2}')
    raise AssertionError('{"a":1,"a":2} must be refused')
except canon.CanonRefusal as exc:
    assert exc.reason == "duplicate-key", f"expected duplicate-key, got {exc.reason}"

try:
    canon.parse_raw_json(b'{"k1":{"k2":{"k3":{"k4":{"k5":{"k6":{"k7":{"a":1,"\\u0061":2}}}}}}}}')
    raise AssertionError("escaped depth-8 duplicate must be refused")
except canon.CanonRefusal as exc:
    assert exc.reason == "duplicate-key", f"expected duplicate-key, got {exc.reason}"

# BOM and invalid UTF-8 and null refused
for bad_bytes, exp_reason in [
    (b'\xef\xbb\xbf{"a":1}', "bom-forbidden"),
    (b'\xff\xfe', "invalid-utf8"),
    (b'{"a":null}', "null-value"),
]:
    try:
        canon.parse_raw_json(bad_bytes)
        raise AssertionError(f"expected {exp_reason} refusal")
    except canon.CanonRefusal as exc:
        assert exc.reason == exp_reason, f"expected {exp_reason}, got {exc.reason}"

# 5. Minimal escaping (\n -> \u000a, U+007F raw, non-ASCII raw) and code-point vs UTF-16 order
esc = canon.serialize_canonical({"s": "a\nb\x01\x7fé\"\\"}, mode="ref")
assert esc == '{"s":"a\\u000ab\\u0001\x7fé\\"\\\\"}'.encode("utf-8"), f"bad escape: {esc!r}"

obj_cp = {"\U00010000": 1, "\uE000": 2}
bytes_cp = canon.serialize_canonical(obj_cp, mode="ref")
bytes_u16 = canon.serialize_canonical(obj_cp, mode="utf16-keys")
assert bytes_cp != bytes_u16
assert bytes_cp.index("\uE000".encode("utf-8")) < bytes_cp.index("\U00010000".encode("utf-8"))
assert bytes_u16.index("\U00010000".encode("utf-8")) < bytes_u16.index("\uE000".encode("utf-8"))

# Format registry known answer: {"b":1,"a":2} == {"a":2,"b":1}
b1 = canon.serialize_canonical({"b": 1, "a": 2}, mode="ref")
b2 = canon.serialize_canonical({"a": 2, "b": 1}, mode="ref")
assert b1 == b2 == b'{"a":2,"b":1}'
assert blake3_ref.design_id(b1) == blake3_ref.design_id(b2)

# Wire types and dimensions from §14.4 must hold all the way to the DesignId.
def design(**blocks):
    document = {"schema": "frob.design/1", "name": "wire-types", **blocks}
    return canon.canonicalize_bytes(json.dumps(document).encode())


def refused(reason, **blocks):
    try:
        design(**blocks)
    except canon.CanonRefusal as exc:
        assert exc.reason == reason, (exc.reason, exc.detail)
    else:
        raise AssertionError(f"expected {reason} for {blocks}")


def axis(x):
    return {"chain": [{"joint": {"class": "R", "axis": [x, 0, 0], "limits": "unbounded"}}]}


for equivalent in ["1", "+01.00", "2/2"]:
    assert design(limbs=axis(equivalent)) == design(limbs=axis(1))
assert design(limbs=axis("0.25")) == design(limbs=axis("1/4"))
for key in ["serial", "radial"]:
    attrs = {"of": {"chain": []}}
    if key == "radial":
        attrs["axis"] = "z"
    def count(value):
        return {key: value, **attrs}
    assert design(limbs=count("7")) == design(limbs=count(7))
    a = design(limbs=count("9007199254740992"))
    b = design(limbs=count("9007199254740993"))
    assert a[1] != b[1]
    assert json.loads(b[0])["limbs"][key] == "9007199254740993"
    assert canon.canonicalize_bytes(b[0]) == b
    refused("wide-integer-as-number", limbs=count(9007199254740992))
    refused("invalid-value", limbs=count("3/2"))

def gearing(**settings):
    return {"chain": [{"transmission": {"gear": settings}}]}


assert design(limbs=gearing(ratio="0.5")) == design(limbs=gearing(ratio="1/2"))
for settings in [
    {"ratio": "2 m"},
    {"ratio": {"value": "2", "uncertainty": "1 m"}},
    {"efficiency": "1 W"},
    {"efficiency": ["0.9", "0.8 N"]},
]:
    refused("unknown-unit", limbs=gearing(**settings))
refused("unknown-unit", root={"fill": {"lattice": "1/2 m"}})
refused("unknown-unit", limbs={"scale": "2 m", "of": {"chain": []}})
# Lever bounds can still be lengths, and an annotated ratio can have scalar uncertainty.
assert design(levers=[{"bounds": ["1 cm", "2 cm"]}]) == design(levers=[{"bounds": ["0.01 m", "0.02 m"]}])
assert design(limbs=gearing(ratio={"value": "2", "uncertainty": "1/8"})) == design(
    limbs=gearing(ratio={"value": "2", "uncertainty": "0.125"})
)

# Finite ranges follow the coordinate order of each joint class in N14a-04.
def joint(jclass, **fields):
    return {"chain": [{"joint": {"class": jclass, **fields}}]}


distance = ["-2 mm", "5 cm"]
angle = ["-90 deg", "45 deg"]
metres = ["-0.002 m", "0.05 m"]
turns = ["-1/4 turn", "1/8 turn"]
for jclass, authored, expected in [
    ("P", distance, metres),
    ("H", angle, turns),
    ("R", angle, turns),
    ("C", [distance, angle], [metres, turns]),
    ("E", [distance, distance, angle], [metres, metres, turns]),
    ("S", {"swing": "45 deg", "twist": angle}, {"swing": "1/8 turn", "twist": turns}),
]:
    actual = design(limbs=joint(jclass, limits=authored))
    assert json.loads(actual[0])["limbs"]["chain"][0]["joint"]["limits"] == expected
    assert actual == design(limbs=joint(jclass, limits=expected))
    assert actual == canon.canonicalize_bytes(actual[0])
for jclass in ("R", "P", "H", "S", "free"):
    assert design(limbs=joint(jclass, limits="unbounded"))
    refused("missing-field", limbs=joint(jclass))
assert design(limbs=joint("fixed"))
refused("unknown-field", limbs=joint("fixed", limits="unbounded"))
refused("invalid-value", limbs=joint("free", limits=[distance, angle]))
refused("invalid-type", limbs=joint("C", limits=[distance]))
refused("unknown-unit", limbs=joint("E", limits=[distance, angle, distance]))
refused("invalid-type", limbs=joint("P", limits=["5 cm"]))
refused("missing-field", limbs=joint("S", limits={"swing": "45 deg"}))
refused("invalid-type", limbs=joint("S", limits={"swing": "45 deg", "twist": ["0 deg"]}))

# N14a-03's named drop and lifted-angle initial conditions, through the CLI.
import subprocess

def run_init(conditions):
    raw = json.dumps({"schema": "frob.design/1", "name": "init-oracle", "init": conditions})
    p = subprocess.run([sys.executable, canon.__file__], input=raw, text=True, capture_output=True)
    assert p.returncode in (0, 3), p.stderr
    return p.returncode, json.loads(p.stdout)

def init_pair(variant):
    xyz = ["0 mm", "0.0 m", {"param": "30 cm"}] if variant else ["0 m", "0 m", {"param": "0.3 m"}]
    rot = {"axis": [0, 0, "2/2" if variant else 1], "angle": "90 deg" if variant else "1/4 turn"}
    return [
        {"id": "drop", "param": {"dimension": "length", "domain": ["0 cm", "100 cm"] if variant else ["0 m", "1 m"],
                                 "default": "5 mm" if variant else "0.005 m"},
         "base": {"pose": {"xyz": xyz}, "twist": {"angular": ["0 rad/s"] * 3,
                  "linear": ["1 mm/s" if variant else "0.001 m/s"] * 3}}},
        {"id": "wound", "q": {"joint": ["360 deg" if variant else "1 turn"], "ball": rot,
                             "floating": {"xyz": ["10 cm" if variant else "0.1 m"] * 3, "rot": rot}},
         "qd": {"slide": ["500 mm/s" if variant else "0.5 m/s"]}},
    ]

rc, reply = run_init(init_pair(False))
assert rc == 0, reply
assert (rc, reply) == run_init(init_pair(True))
states = json.loads(bytes.fromhex(reply["canon_hex"]))["init"]
assert states[0]["base"]["pose"]["xyz"][2] == {"param": "0.3 m"}
assert states[0]["base"]["pose"]["rot"] == {"angle": "0 turn", "axis": [0, 0, 1]}
assert states[1]["q"]["joint"] == ["1 turn"]
assert states[1]["q"]["ball"]["angle"] == "1/4 turn"
assert (rc, reply) == run_init(states)
states[1]["q"]["joint"] = ["0 turn"]
assert run_init(states)[1]["design_id"] != reply["design_id"]
param = {"dimension": "length", "domain": ["0 m", "1 m"]}
for invalid in (
    [{"id": "a", "q": {}}, {"id": "a", "qd": {}}],
    [{"id": "a", "base": {"pose": {}}}],
    [{"id": "a", "q": {"j": ["1 kg"]}}],
    [{"id": "a", "qd": {"j": ["1 m"]}}],
    [{"id": "a", "q": {"ball": {"axis": [1, 0, 0]}}}],
    [{"id": "a", "q": {"j": [1]}}],
    [{"id": "a", "q": {"j": [{"param": "0 m"}]}}],
    [{"id": "a", "q": {}, "param": param}],
    [{"id": "a", "q": {"j": [{"param": "0 m"}, {"param": "0 m"}]}, "param": param}],
    [{"id": "a", "q": {"j": [{"param": "0 turn"}]}, "param": param}],
    [{"id": "a", "qd": {"j": [{"param": "0 m"}]}, "param": param}],
):
    status, bad = run_init(invalid)
    assert status == 3 and bad["status"] == "refused", (invalid, bad)

# attach + serial / use constructors are no longer shadowed, no-defaults omits frame xyz,
# and missing required keys return structured missing-field refusals (exit 3) rather than KeyError.
attached_serial = design(limbs={"attach": "hip", "serial": "3", "of": {"chain": []}})
assert json.loads(attached_serial[0])["limbs"] == {"attach": "hip", "of": {"chain": []}, "serial": 3}
attached_use = design(limbs={"attach": "hip", "use": {"module": "leg-v1", "bind": {"len": "200 mm"}}})
assert json.loads(attached_use[0])["limbs"] == {"attach": "hip", "use": {"bind": {"len": "0.2 m"}, "module": "leg-v1"}}

frame_doc = json.dumps({"schema": "frob.design/1", "name": "nd", "root": {"ports": {"p0": {}}}}).encode()
nd_bytes, _ = canon.canonicalize_bytes(frame_doc, mode="no-defaults")
assert json.loads(nd_bytes)["root"]["ports"]["p0"] == {}
ref_bytes, _ = canon.canonicalize_bytes(frame_doc, mode="ref")
assert json.loads(ref_bytes)["root"]["ports"]["p0"]["xyz"] == ["0 m", "0 m", "0 m"]

for missing_blocks in (
    {"limbs": {"mirror": "xz"}},
    {"limbs": {"radial": 4, "of": {"chain": []}}},
    {"limbs": {"serial": 2}},
    {"limbs": {"attach": "hip", "serial": 2}},
    {"limbs": {"scale": "2"}},
    {"limbs": {"replace": "a", "of": {"chain": []}}},
    {"limbs": {"closure": ["a", "b"]}},
    {"limbs": {"chain": [{"actuator": {}}]}},
    {"root": {"region": {"union": [{}]}}},
    {"power_bus": {"sink": {}}},
):
    raw = json.dumps({"schema": "frob.design/1", "name": "missing-key", **missing_blocks})
    p = subprocess.run([sys.executable, canon.__file__], input=raw, text=True, capture_output=True)
    assert p.returncode == 3, (missing_blocks, p.returncode, p.stderr)
    reply_missing = json.loads(p.stdout)
    assert reply_missing["status"] == "refused" and reply_missing["reason"] == "missing-field", (
        missing_blocks,
        reply_missing,
    )

# Trailing newlines in hashes/numbers/ratios must be refused (no `$` regex bypass).
for bad_nl_doc in (
    {"schema": "frob.design/1", "name": "nl-hash", "root": {"visual": "b3:" + "a" * 64 + "\n"}},
    {"schema": "frob.design/1", "name": "nl-qty", "root": {"region": {"sphere": "1\n m"}}},
    {"schema": "frob.design/1", "name": "nl-axis", "root": {"ports": {"p0": {"rot": {"axis": ["1\n", 0, 0], "angle": "0 turn"}}}}},
    {"schema": "frob.design/1", "name": "nl-ratio", "transmissions": [{"id": "t0", "kind": "gear", "matrix": [["1/2\n"]]}]},
):
    try:
        canon.canonicalize_bytes(json.dumps(bad_nl_doc).encode("utf-8"), mode="ref")
        raise AssertionError(f"trailing newline must be refused: {bad_nl_doc}")
    except canon.CanonRefusal:
        pass

# Bare dimensionless numeric/ratio bindings must match annotated designed bindings (Rule 2).
b_bare = design(limbs={"use": {"module": "leg-v1", "bind": {"k": "0.50", "r": "2/4", "tag": "qdd-l"}}})
b_ann = design(limbs={"use": {"module": "leg-v1", "bind": {"k": {"value": "0.50", "provenance": "designed"}, "r": {"value": "1/2", "provenance": "designed"}, "tag": "qdd-l"}}})
assert b_bare == b_ann, (b_bare, b_ann)
assert json.loads(b_bare[0])["limbs"]["use"]["bind"] == {"k": "0.5", "r": "0.5", "tag": "qdd-l"}

# regenerate.sh: tomllib parsing (comments/inline [[case]]), same_id_as enforcement, and no partial writes on failure.
from pathlib import Path
import tempfile

regen_sh = Path(sys.argv[1]) / "regenerate.sh"
with tempfile.TemporaryDirectory(prefix="design_canon_regen_") as td:
    tmp_root = Path(td)
    corpus = tmp_root / "corpus"
    out = tmp_root / "out"
    corpus.mkdir()
    out.mkdir()
    (corpus / "01_a.fbot").write_text('{"name":"pair","schema":"frob.design/1"}\n', encoding="utf-8")
    (corpus / "02_b.fbot").write_text('{"schema":"frob.design/1","name":"pair"}\n', encoding="utf-8")
    (corpus / "manifest.toml").write_text(
        '# comment mentioning [[case]] must not confuse tomllib\n'
        'schema = "frob.design.golden-manifest/1"\n\n'
        '[[case]]\n'
        'id = "01_a"\n'
        'group = "key_order"\n'
        'input = "01_a.fbot"\n'
        'purpose = "pair a # inline"\n'
        'expect = "accept"\n'
        'same_id_as = "02_b"\n\n'
        '[[case]]\n'
        'id = "02_b"\n'
        'group = "key_order"\n'
        'input = "02_b.fbot"\n'
        'purpose = "pair b"\n'
        'expect = "accept"\n'
        'same_id_as = ""\n',
        encoding="utf-8",
    )
    ok_res = subprocess.run(
        ["/bin/bash", str(regen_sh), "--corpus-dir", str(corpus), "--out-dir", str(out)],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert ok_res.returncode == 0, ok_res.stderr
    orig_a = (out / "01_a.canon").read_bytes()
    orig_manifest = (out / "manifest.toml").read_bytes()

    # Mutate 01_a so its canonical output would change, and break 02_b so regeneration fails late:
    # 01_a.canon and manifest.toml in out must remain completely untouched (atomic buffering).
    (corpus / "01_a.fbot").write_text('{"name":"changed","schema":"frob.design/1"}\n', encoding="utf-8")
    (corpus / "02_b.fbot").write_text('{"a":1,"a":2}\n', encoding="utf-8")
    fail_late = subprocess.run(
        ["/bin/bash", str(regen_sh), "--corpus-dir", str(corpus), "--out-dir", str(out)],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert fail_late.returncode != 0, "broken 02_b must fail regeneration"
    assert (out / "01_a.canon").read_bytes() == orig_a, "partial .canon write leaked on failure"
    assert (out / "manifest.toml").read_bytes() == orig_manifest, "manifest.toml altered on failure"

    # Both inputs valid, but same_id_as mismatch must fail closed without writing any outputs.
    (corpus / "02_b.fbot").write_text('{"name":"different","schema":"frob.design/1"}\n', encoding="utf-8")
    fail_same = subprocess.run(
        ["/bin/bash", str(regen_sh), "--corpus-dir", str(corpus), "--out-dir", str(out)],
        capture_output=True,
        text=True,
        timeout=30,
        check=False,
    )
    assert fail_same.returncode != 0 and "same_id_as" in fail_same.stderr, (fail_same.returncode, fail_same.stderr)
    assert (out / "01_a.canon").read_bytes() == orig_a, "partial .canon write leaked on same_id_as mismatch"
    assert (out / "manifest.toml").read_bytes() == orig_manifest

print("design_canon selftest: PASS (hash vectors, exact quantities, wire integers, dimensions, joint limits, named initial states, JSON, key order, and atomic regenerate)")
DESIGN_CANON_SELFTEST_PY
fi
