#!/usr/bin/env bash
# Build-free checks for the Phylum entry point and the missing-seed refusal.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
driver="$here/../phylum_negative_controls.sh"
# shellcheck source=scripts/e2e/phylum_negative_controls.sh
source "$driver"

rc=0
dry=$(bash "$driver" --dry-run) || rc=$?
[[ $rc == 77 ]]
for name in phylum_counterexamples seed_controls seeded_controls_pass_bd025_loader \
  kill_decisions_survive_seeding_without_becoming_pass_gates seed_join registry_allocations; do
  [[ $dry == *"$name"* ]]
done
root="$(cd "$here/../../.." && pwd -P)"
scratch=$(mktemp -d "${BIG_SCRATCH:-${TMPDIR:-/tmp}}/phylum-report.XXXXXXXX")
reg=crates/frob-conformance/registry
mkdir -p "$scratch/$reg"
for file in allocations.toml counterexamples.toml seed_findings.toml control_history.ndjson controls.toml; do
  cp "$root/$reg/$file" "$scratch/$reg/$file"
done
# With the index absent, a plant must never be paired by row position.
printf 'schema = "frob.gauntlet.seed-map/1"\n' > "$scratch/$reg/seed_map.toml"
rc=0
diagnostic=$(phylum_report "$scratch" 2>&1) || rc=$?
if [[ $rc != 1 || $diagnostic != *"CX-153 "* || ( $diagnostic != *"wrong control count"* && $diagnostic != *"no unique NC"* ) ]]; then
  printf 'unexpected missing-seed outcome (%s) %s\n' "$rc" "$diagnostic" >&2
  exit 1
fi

# Synthetic seeded Phylum controls: verify strict two-way state check (missing plant marked
# runnable fails; planted defect left obligation fails; matching states pass).
syn=$(mktemp -d "${BIG_SCRATCH:-${TMPDIR:-/tmp}}/phylum-two-way.XXXXXXXX")
mkdir -p "$syn/$reg"
for file in allocations.toml counterexamples.toml seed_findings.toml control_history.ndjson; do
  cp "$root/$reg/$file" "$syn/$reg/$file"
done
python3 -B - "$syn" <<'PY'
import pathlib, tomllib, sys

syn = pathlib.Path(sys.argv[1])
reg = syn / "crates/frob-conformance/registry"
blocks = [b for b in tomllib.loads((reg / "allocations.toml").read_text())["block"]
          if b["registry"] == "cx" and b["owner"] == "N17-CX"]
blk = blocks[0]
ids = [f"CX-{n:03}" for n in [*range(153, 167), blk["first"], blk["last"]]]
cases = {c["id"]: c for c in tomllib.loads((reg / "counterexamples.toml").read_text())["cx"]}

def esc(s: str) -> str:
    return '"' + s.replace("\\", "\\\\").replace('"', '\\"').replace("\n", "\\n") + '"'

ctrls_out = ['schema = "frob.gauntlet.controls/1"\n']
map_out = ['schema = "frob.gauntlet.seed-map/1"\n']
seq = 9100
for cx in ids:
    row = cases[cx]
    for plant in row["plant"]:
        nc = f"NC-{seq}"
        seq += 1
        name = plant["id"]
        kind = plant.get("kind", row["control_kind"])
        field = "feature" if kind == "mutation" else "fixture"
        val = plant.get(field, name.split(":", 1)[1])
        target = plant.get("target", name)
        gates = ", ".join(esc(g) for g in plant["gates"])
        lines = [
            "[[control]]",
            f'id = "{nc}"',
            f'seed = "{cx}"',
            f"gate = [{gates}]",
            f'kind = "{kind}"',
            f"target = {esc(target)}",
            f"defect = {esc(plant.get('defect', name))}",
            f"expect = {esc(plant['expect'])}",
            f"{field} = {esc(val)}",
            f"due = {esc(row['due'])}",
            'state = "obligation"',
        ]
        if plant.get("removed_check") is not None:
            lines.append(f"removed_check = {esc(plant['removed_check'])}")
        ctrls_out.append("\n".join(lines) + "\n")
        map_out.append(
            f'[[entry]]\nseed = "{cx}"\nplant = {esc(name)}\nnc = "{nc}"\n'
        )
(reg / "controls.toml").write_text("\n".join(ctrls_out), encoding="utf-8")
(reg / "seed_map.toml").write_text("\n".join(map_out), encoding="utf-8")
PY

# All 19 unplanted controls marked obligation -> passes cleanly.
phylum_report "$syn" "$root" >"$syn/ok.out"
grep -Fq 'summary 16 19 0 19 0 0' "$syn/ok.out"

# Direction 1: marking an unplanted mutation control (CX-154) runnable MUST fail.
cp "$syn/$reg/controls.toml" "$syn/controls.base.toml"
python3 -B - "$syn/$reg/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
idx = txt.index('seed = "CX-154"')
st = txt.index('state = "obligation"', idx)
p.write_text(txt[:st] + 'state = "runnable"' + txt[st + len('state = "obligation"'):], encoding="utf-8")
PY
rc=0
diag=$(phylum_report "$syn" "$root" 2>&1) || rc=$?
[[ $rc == 1 && $diag == *"CX-154 "* && $diag == *"expected obligation, got runnable"* ]]

# Direction 2: planting CX-154 in a synthetic crate catalog while leaving it obligation MUST fail.
cp "$syn/controls.base.toml" "$syn/$reg/controls.toml"
mkdir -p "$syn/crates/frob-phylum/src"
cat >"$syn/crates/frob-phylum/Cargo.toml" <<'TOML'
[package]
name = "frob-phylum"
version = "0.1.0"

[features]
planted = []
TOML
cat >"$syn/crates/frob-phylum/src/planted.rs" <<'RS'
pub const CATALOG: Catalog = Catalog::new("frob-phylum", &["cx-154"], &[]);
RS
python3 -B - "$syn/$reg/controls.toml" "$syn/$reg/counterexamples.toml" <<'PY'
import pathlib, sys
cp, cxp = map(pathlib.Path, sys.argv[1:3])
ct = cp.read_text(encoding="utf-8")
idx = ct.index('seed = "CX-154"')
ct = ct[:idx] + ct[idx:].replace('feature = "cx-154"', 'feature = "frob-phylum/cx-154"', 1)
cp.write_text(ct, encoding="utf-8")
cxt = cxp.read_text(encoding="utf-8")
cidx = cxt.index('id = "CX-154"')
cxt = cxt[:cidx] + cxt[cidx:].replace('id = "N17a-26:cx-154"', 'id = "N17a-26:cx-154", feature = "frob-phylum/cx-154"', 1)
cxp.write_text(cxt, encoding="utf-8")
PY
rc=0
diag=$(phylum_report "$syn" "$root" 2>&1) || rc=$?
[[ $rc == 1 && $diag == *"CX-154 "* && $diag == *"expected runnable, got obligation"* ]]

# Promoting that planted control to runnable -> passes cleanly!
python3 -B - "$syn/$reg/controls.toml" <<'PY'
import pathlib, sys
p = pathlib.Path(sys.argv[1])
txt = p.read_text(encoding="utf-8")
idx = txt.index('seed = "CX-154"')
st = txt.index('state = "obligation"', idx)
p.write_text(txt[:st] + 'state = "runnable"' + txt[st + len('state = "obligation"'):], encoding="utf-8")
PY
phylum_report "$syn" "$root" >"$syn/promoted.out"
grep -Fq 'summary 16 19 0 18 1 0' "$syn/promoted.out"

printf 'Phylum dry run, missing-seed rejection, and two-way catalog state audit passed\n'
