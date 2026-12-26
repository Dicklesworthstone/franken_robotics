#!/usr/bin/env bash
# Unit test: populations P1/P2/P3, reproduced_by detection (22/12/10/8),
# bedrock-direct membership checks, and dirty --working-tree tree_hash.

set -euo pipefail
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/coupling_fixture_lib.sh"

SCRATCH="$(coupling_make_scratch "test-populations-reproduced")"
REPO="$SCRATCH/frankensim"
mkdir -p "$REPO/crates"

# Construct a synthetic workspace whose P3 reproduces 22 / 12 / 10 / 8 exactly:
# - Target: fs-qty (not counted in C)
# - Direct (12):
#   * fs-evidence -> fs-qty (freed by removing fs-evidence -> fs-qty: 1)
#   * fs-runtime, fs-ir and d01..d09 -> fs-qty (11 stay coupled after the cut)
# - Indirect (10):
#   * fs-ivl -> fs-evidence (freed: +1 -> 2)
#   * fs-mbd -> helper-m1 -> fs-evidence (both in P2 M1 closure; freed: +2 -> 4)
#   * i01..i04 -> fs-evidence (freed: +4 -> 8 total freed!)
#   * i05..i07 -> d01 (stay coupled via d01 -> fs-qty: 3 indirect stay coupled)
# - Uncoupled bedrock-direct crates: fs-ga, fs-math, fs-rand, fs-blake3, fs-simd, fs-exec, fs-ad
# Total P3 coupled = 12 + 10 = 22; direct = 12; indirect = 10; freed = 8; still = 14.

cat > "$REPO/Cargo.toml" <<'EOF'
[workspace]
resolver = "2"
members = ["crates/*"]
EOF

python3 - "$REPO" <<'PY'
import sys
from pathlib import Path

repo = Path(sys.argv[1])
crates = {
    "fs-qty": [],
    "fs-evidence": ["fs-qty"],
    "fs-ivl": ["fs-evidence"],
    "fs-mbd": ["helper-m1"],
    "fs-runtime": ["fs-qty"],
    "fs-ir": ["fs-qty"],
    "helper-m1": ["fs-evidence"],
    "fs-ga": [],
    "fs-math": [],
    "fs-rand": [],
    "fs-blake3": [],
    "fs-simd": [],
    "fs-exec": [],
    "fs-ad": [],
}
for k in range(1, 10):
    crates[f"d{k:02d}"] = ["fs-qty"]
for k in range(1, 5):
    crates[f"i{k:02d}"] = ["fs-evidence"]
for k in range(5, 8):
    crates[f"i{k:02d}"] = ["d01"]

for name, deps in crates.items():
    cdir = repo / "crates" / name
    (cdir / "src").mkdir(parents=True)
    dep_lines = "\n".join(f'{d} = {{ path = "../{d}" }}' for d in deps)
    (cdir / "Cargo.toml").write_text(
        f'[package]\nname = "{name}"\nversion = "0.0.1"\nedition = "2021"\n\n[dependencies]\n{dep_lines}\n',
        encoding="utf-8",
    )
    (cdir / "src" / "lib.rs").write_text(f'pub fn id() -> &\'static str {{ "{name}" }}\n', encoding="utf-8")
PY

CARGO_TARGET_DIR="$SCRATCH/cargo-target" \
  cargo generate-lockfile --offline --manifest-path "$REPO/Cargo.toml"

git -C "$REPO" init -q
git -C "$REPO" config user.name "CopperDove Test"
git -C "$REPO" config user.email "copperdove@test.local"
git -C "$REPO" add Cargo.toml Cargo.lock crates
git -C "$REPO" commit -q -m "reproduced 22/12/10/8 fixture"
SHA="$(git -C "$REPO" rev-parse HEAD)"

WORK="$SCRATCH/work"
mkdir -p "$WORK"
OUT="$(cd "$WORK" && "$QTY_COUPLING_SCRIPT" --repo "$REPO" --rev "$SHA")"
REC="$WORK/$(coupling_extract_kv "$OUT" "record_path")"

python3 - "$REC" <<'PY'
import json, sys
from pathlib import Path

data = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
assert data["reproduced_by"] == "P3", data["reproduced_by"]

for m in data["modes"]:
    assert m["reproduced_by"] == "P3"
    pops = {p["name"]: p for p in m["populations"]}

    # P3 reproduces 22 / 12 / 10 / 8.
    p3 = pops["P3"]
    assert p3["coupled_count"] == 22, p3
    assert p3["direct_count"] == 12, p3
    assert p3["indirect_count"] == 10, p3
    assert p3["freed_count"] == 8, p3
    assert len(p3["still_coupled_after_31"]) == 14, p3

    # Referee contributes both fs-mbd (and its closure) and fs-runtime.
    # The harness-only fs-ir belongs in P1, not in the M1 closure.
    p2 = pops["P2"]
    assert p2["size"] == 5, p2
    assert p2["direct"] == ["fs-evidence", "fs-runtime"], p2
    assert [x["crate"] for x in p2["indirect"]] == ["fs-mbd", "helper-m1"], p2
    assert p2["freed_by_fd_fsim_31"] == ["fs-evidence", "fs-mbd", "helper-m1"], p2

    # P1 includes the ten bedrock crates and all three airlock crates.
    p1 = pops["P1"]
    assert p1["size"] == 13, p1
    assert p1["direct"] == ["fs-evidence", "fs-ir", "fs-runtime"], p1
    p1_coupled = set(p1["direct"]) | {x["crate"] for x in p1["indirect"]}
    assert "fs-evidence" in p1_coupled
    assert "fs-ivl" in p1_coupled
    for uncoupled in ("fs-ga", "fs-math", "fs-rand", "fs-blake3", "fs-simd", "fs-exec", "fs-ad"):
        assert uncoupled not in p1_coupled, f"unexpected coupling for {uncoupled}"
PY

# Keep the same workspace and change only the consuming contract. The script
# must follow its own repository's contract even when run from another cwd.
CONSUMER="$SCRATCH/franken_robotics"
mkdir -p "$CONSUMER/scripts/admission" "$CONSUMER/crates/frob-fsim"
cp "$QTY_COUPLING_SCRIPT" "$CONSUMER/scripts/admission/qty_coupling.sh"
CONTRACT="$CONSUMER/crates/frob-fsim/contract.toml"
cat > "$CONTRACT" <<'EOF'
[bedrock_direct]
crates = ["fs-qty", "fs-evidence", "d02"]
[features.referee]
crates = ["d01"]
[features.geometry]
crates = ["fs-ivl"]
[features.ledger]
crates = ["fs-ir"]
[features.harness]
crates = ["d03"]
EOF
OUT_ALT="$(cd "$WORK" && "$CONSUMER/scripts/admission/qty_coupling.sh" --repo "$REPO" --rev "$SHA")"
REC_ALT="$WORK/$(coupling_extract_kv "$OUT_ALT" "record_path")"
python3 - "$REC" "$REC_ALT" <<'PY'
import json, sys
from pathlib import Path

original, alternate = [json.loads(Path(p).read_text())["modes"] for p in sys.argv[1:]]
assert len(original) == len(alternate) == 2
for old, new in zip(original, alternate):
    assert old["feature_mode"] == new["feature_mode"]
    p1, p2, p3 = new["populations"]
    assert p1["size"] == 7 and p1["direct"] == ["d01", "d02", "d03", "fs-evidence", "fs-ir"], p1
    assert p2["size"] == 5 and p2["direct"] == ["d01", "fs-evidence", "fs-ir"], p2
    assert p2["indirect"] == [{"crate": "fs-ivl", "carriers": ["fs-evidence"]}], p2
    assert p3 == old["populations"][2], p3
PY

# A single string must not be treated as a list of one-character crate names.
cat >> "$CONTRACT" <<'EOF'
[features.invalid]
crates = "d04"
EOF
rc=0
"$CONSUMER/scripts/admission/qty_coupling.sh" --repo "$REPO" --rev "$SHA" \
  --out-dir "$WORK/invalid" || rc=$?
if [[ "$rc" != 2 || -e "$WORK/invalid" ]]; then
  echo "Malformed feature list should exit 2 without writing a record (exit $rc)" >&2
  exit 1
fi

# Test --working-tree on a dirty modification (modifies tracked file without committing).
printf '\n// dirty edit\n' >> "$REPO/crates/fs-ga/src/lib.rs"
OUT_DIRTY1="$(cd "$WORK" && "$QTY_COUPLING_SCRIPT" --repo "$REPO" --rev "$SHA" --working-tree)"
REC_DIRTY1="$WORK/$(coupling_extract_kv "$OUT_DIRTY1" "record_path")"

printf '\n// second dirty edit\n' >> "$REPO/crates/fs-ga/src/lib.rs"
OUT_DIRTY2="$(cd "$WORK" && "$QTY_COUPLING_SCRIPT" --repo "$REPO" --rev "$SHA" --working-tree)"
REC_DIRTY2="$WORK/$(coupling_extract_kv "$OUT_DIRTY2" "record_path")"

python3 - "$REC_DIRTY1" "$REC_DIRTY2" <<'PY'
import json, re, sys
from pathlib import Path

d1 = json.loads(Path(sys.argv[1]).read_text(encoding="utf-8"))
d2 = json.loads(Path(sys.argv[2]).read_text(encoding="utf-8"))
assert d1["status"] == "ok-dirty"
assert d1["source_tree"] == "working-tree"
assert d1["dirty"] is True
assert re.match(r"^[0-9a-f]{64}$", d1["tree_hash"])
assert d2["status"] == "ok-dirty"
assert d2["dirty"] is True
assert re.match(r"^[0-9a-f]{64}$", d2["tree_hash"])
assert d1["tree_hash"] != d2["tree_hash"], "tree_hash must change when a tracked file changes"
PY

echo "PASS: coupling_reproduced_and_populations"
