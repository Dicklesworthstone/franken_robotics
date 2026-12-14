#!/usr/bin/env bash
# Exercise the real D-2 scratch plants and summary reader without building.
# Receipt inputs here are synthetic parser cases, never gate evidence.
set -euo pipefail
# shellcheck source=scripts/e2e/doctrine_d2_register.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)/doctrine_d2_register.sh"
E2E_WORK_DIR="$(mktemp -d "$(frob_scratch_dir d2-test.XXXXXXXX)")"

tree="$(_make_scratch_tree history)"
for previous in absent true false; do
  for plant in empty-verb uncaught-control; do
    python3 - "$E2E_REPO_ROOT" "$tree" "$previous" <<'PY'
import pathlib, re, sys
path = "crates/frob-conformance/registry/controls.toml"
text = (pathlib.Path(sys.argv[1]) / path).read_text()
prefix, first, rest = text.split("[[control]]", 2)
first = re.sub(r"(?m)^last_seen = .*\n", "", first)
if sys.argv[3] != "absent":
    first += 'last_seen = { caught = %s, session = "prior", date = "2026-12-13" }\n' % sys.argv[3]
(pathlib.Path(sys.argv[2]) / path).write_text("[[control]]".join((prefix, first, rest)))
PY
    _apply_plant_python "$tree" "$plant"
    python3 - "$E2E_REPO_ROOT" "$tree" "$plant" <<'PY'
import pathlib, sys, tomllib
repo, tree = map(pathlib.Path, sys.argv[1:3])
def rows(root, table):
    path = root / f"crates/frob-conformance/registry/{table}s.toml"
    return tomllib.loads(path.read_text())[table]
before = rows(repo, "control")
after = rows(tree, "control")
assert after[0]["id"] == "NC-0001" and after[1:] == before[1:]
seen = after[0].pop("last_seen", None)
before[0].pop("last_seen", None)
assert after == before
if sys.argv[3] == "empty-verb":
    assert seen["caught"] is True
else:
    assert seen is None
PY
  done
done

for plant in empty-verb uncaught-control verified-class unlabeled-threshold foundation-missing-pin; do
  _apply_plant_python "$(_make_scratch_tree "$plant")" "$plant"
done
python3 -B - "$E2E_REPO_ROOT" "$E2E_WORK_DIR" <<'PY'
import json, sys, tomllib
from pathlib import Path
repo, work = map(Path, sys.argv[1:])
sys.path.insert(0, str(repo / "tools/oracle/design_canon"))
from blake3_ref import hash_hex

reg = Path("crates/frob-conformance/registry/constructions.toml")
controls = tomllib.loads((repo / reg.with_name("controls.toml")).read_text())["control"]
fixtures = {c["id"]: repo / c["fixture"] for c in controls if "fixture" in c}
original = (repo / reg).read_bytes()
clean = tomllib.loads(original.decode())["construction"]
hashes = {hash_hex(original)}
for nc, mode, index in (
    ("NC-0449", "empty-verb", 0), ("NC-0450", "uncaught-control", 0),
    ("NC-0451", "verified-class", 0), ("NC-0452", "unlabeled-threshold", 1),
    ("NC-0453", "foundation-missing-pin", 2),
):
    tree = work / f"tree_{mode}"
    data = (tree / reg).read_bytes()
    hashes.add(hash_hex(data))
    rows = tomllib.loads(data.decode())["construction"]
    assert len(rows) == 40 and [i for i in range(40) if rows[i] != clean[i]] == [index]
    if fixtures[nc].suffix == ".toml":
        assert [rows[index]] == tomllib.loads(fixtures[nc].read_text())["construction"]
    else:
        assert (tree / rows[index]["contract"]).read_bytes() == fixtures[nc].read_bytes()
assert len(hashes) == 6

directory = work / "receipts with spaces"
directory.mkdir()
for case in ("clean", "planted", "wrong-outcome", "tampered"):
    failing = int(case == "planted")
    digest = hash_hex((work / "tree_history" / reg).read_bytes() if failing else original)
    entry = dict(id="doctrine:d2", outcome="fail" if failing or case == "wrong-outcome" else "pass",
                 measured=dict(name="constructions_register_blake3", value=digest))
    raw = json.dumps(dict(tier="G0", filter="d2", entries=[entry])).encode()
    path = directory / (hash_hex(raw) + ".json")
    if case == "tampered":
        path = directory / ("0" * 64 + ".json")
    path.write_bytes(raw)
    (work / case).write_text(
        f"d2_summary: milestone=M0 rows=40 active=0 pending={40-failing} inactive=0 failing={failing} "
        f"register_blake3={digest}\nreceipt: {path}\n")
PY

receipts="$E2E_WORK_DIR/receipts with spaces"
for case in clean planted; do
  root="$E2E_REPO_ROOT"
  if [ "$case" = planted ]; then root="$tree"; fi
  read -r ms rows _ _ _ failing digest measured < <(
    _extract_summary_fields "$E2E_WORK_DIR/$case" "$receipts" "$root")
  [[ "$ms" = M0 && "$rows" = 40 && "$digest" = "$measured" && -n "$digest" ]]
  if [ "$case" = planted ]; then [[ "$failing" = 1 ]]; else [[ "$failing" = 0 ]]; fi
done
expect_rejection() {
  if "$@"; then
    printf 'Unexpected success: %s\n' "$*" >&2
    exit 1
  fi
}
expect_rejection _extract_summary_fields "$E2E_WORK_DIR/clean" "$receipts" "$tree"
expect_rejection _extract_summary_fields "$E2E_WORK_DIR/clean" "$tree" "$E2E_REPO_ROOT"
for case in wrong-outcome tampered; do
  expect_rejection _extract_summary_fields "$E2E_WORK_DIR/$case" "$receipts" "$E2E_REPO_ROOT"
done
missing="$(_make_scratch_tree missing)"
controls=crates/frob-conformance/registry/controls.toml
sed 's/^id = "NC-0001"$/id = "NC-0000"/' "$E2E_REPO_ROOT/$controls" > "$missing/$controls"
expect_rejection _apply_plant_python "$missing" uncaught-control
cmp "$E2E_REPO_ROOT/crates/frob-conformance/registry/constructions.toml" \
    "$missing/crates/frob-conformance/registry/constructions.toml"
printf '%s\n' '  FAIL [uncaught-control] C-01 (failing_test.control): synthetic' \
  'panic in /tmp/unlabeled-threshold' > "$E2E_WORK_DIR/finding"
_has_finding "$E2E_WORK_DIR/finding" uncaught-control C-01 'failing_test\.control'
expect_rejection _has_finding "$E2E_WORK_DIR/finding" uncaught-control C-02 'failing_test\.control'
expect_rejection _has_finding "$E2E_WORK_DIR/finding" uncaught-control C-01 verb
expect_rejection _has_finding "$E2E_WORK_DIR/finding" unlabeled-threshold C-02 'threshold:L[0-9]+'
printf 'PASS D-2 history (6), missing control (1), plants (5), hashes (6), receipt cases (6), diagnostic cases (4)\n'
