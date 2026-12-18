#!/usr/bin/env bash
# e2e: bead=N17-CX milestone=M2 labels=phylum,registry,frob-conformance gates=GATE-GAUNT-01,GATE-PHYLUM-01,GATE-PHYLUM-03,GATE-PHYLUM-05,GATE-PHYLUM-06,GATE-PHYLUM-07,GATE-PHYLUM-09,KILL-QUOTIENT,KILL-PHYLUM,KILL-FAMILYLANE,KILL-SPECIALIZE,KILL-LIMBKERNEL,KILL-FDGRAD seed=0 timeout_s=1800 needs=cpu plants=plant-bead,empty-kind,boundary-not-control,fact-without-rerun,unallocated-number
# Only the seed_controls driver writes controls, on an isolated registry copy.
# The chapter's planting Beads run each mutation against the simulator.
set -euo pipefail

phylum_digest() {
  python3 -IB -c 'import hashlib, pathlib, sys
print(hashlib.sha256(pathlib.Path(sys.argv[1]).read_bytes()).hexdigest())' "$1"
}

phylum_report() {
  python3 -IB - "$1" <<'PY'
from pathlib import Path
import collections, json, sys, tomllib

reg = Path(sys.argv[1]) / "crates/frob-conformance/registry"
def table(file, name):
    with (reg / (file + ".toml")).open("rb") as f:
        return tomllib.load(f).get(name, [])

def check(ok, msg):
    if not ok:
        raise SystemExit(msg)

blocks = [b for b in table("allocations", "block") if b["registry"] == "cx" and b["owner"] == "N17-CX"]
check(len(blocks) == 1 and "first" in blocks[0] and blocks[0]["count"] == 2, "unallocated-number N17-CX")
block = blocks[0]
ids = [f"CX-{n:03}" for n in [*range(153,167), block["first"], block["last"]]]
cases = {c["id"]: c for c in table("counterexamples", "cx")}
mapping = collections.defaultdict(list)
for e in table("seed_map", "entry"):
    mapping[e["seed"], e["plant"]].append(e["nc"])
controls = table("controls", "control")
latest = {}
for line in (reg / "control_history.ndjson").read_text().splitlines():
    if line.strip():
        h = json.loads(line)
        latest[h["id"], h["gate"]] = h["outcome"]
findings = [f for f in table("seed_findings", "finding") if f["entry"] in ids and not f.get("disposition")]
for f in findings:
    print(f'finding {f["entry"]} {f["reason"]} {f["rule"]} {f["dispositions"]}')
states = collections.Counter()
seen = set()
misses = []
for cx in ids:
    check(cx in cases, "missing " + cx)
    row = cases[cx]
    entries = [c for c in controls if c["seed"] == cx]
    check(len(row["plant"]) == len(entries) > 0, f"{cx} wrong control count")
    for plant in row["plant"]:
        name = plant["id"]
        nc = mapping[cx, name]
        check(len(nc) == 1 and nc[0] not in seen, f"{cx} {name} no unique NC")
        seen.add(nc[0])
        matches = [c for c in entries if c["id"] == nc[0]]
        check(len(matches) == 1, f"{cx} {name} missing {nc[0]}")
        c = matches[0]
        kind = plant.get("kind", row["control_kind"])
        check(c["kind"] == kind, f"{cx} {name} wrong kind")
        field = "feature" if kind == "mutation" else "fixture"
        check(c.get(field) == plant.get(field, name.split(":", 1)[1]), f"{cx} {name} {field} mismatch")
        check(c.get("due") == row["due"], f"{cx} {name} wrong milestone")
        check(c["target"] == plant.get("target", name), f"{cx} {name} wrong target")
        check(c["expect"] == plant["expect"], f"{cx} {name} expectation drift")
        check(c.get("removed_check") == plant.get("removed_check"), f"{cx} {name} removed_check drift")
        check(c["gate"] and sorted(c["gate"]) == sorted(plant["gates"]), f"{cx} {name} unresolved gate")
        obligation = row["label"] == "FACT" and not row["rerun"]
        expected = "obligation" if obligation else "runnable"
        # The canonical serializer omits the default runnable state.
        check(c.get("state", "runnable") == expected, f"{cx} {name} expected {expected}")
        outcomes = {gate:latest.get((nc[0],gate),"never-run") for gate in c["gate"]}
        stale = "never-run" in outcomes.values()
        state = "stale" if stale and not obligation else expected
        states[state] += 1
        for gate, outcome in outcomes.items():
            print("plant", cx, nc[0], name, gate, state, outcome)
            if outcome not in ("caught", "never-run"):
                misses.append((nc[0], gate, outcome))
print("summary",len(ids),len(seen),states["runnable"],states["obligation"],states["stale"],len(findings))
check(len(seen) == 19, "expected 19 distinct Phylum controls")
check(not misses, f"missed controls {misses}")
check(not findings, "unresolved Phylum findings")
PY
}

phylum_main() {
  local here root scratch rel before first second tag cx nc name gate state last support
  here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
  # shellcheck source=scripts/e2e/lib.sh
  source "$here/lib.sh"
  cd "$E2E_REPO_ROOT" || return 1
  local -a cargo_cmd=(cargo test -j 1 --config profile.dev.debug=0 --config profile.test.debug=0 -p frob-conformance)
  if [[ ${1:-} == --dry-run ]]; then
    printf '[dry-run] %s --test %s\n' "${cargo_cmd[*]}" phylum_counterexamples
    printf '[dry-run] FROB_SEED_ROOT=<scratch> %s --test seed_controls -- --ignored --exact seed (twice)\n' "${cargo_cmd[*]}"
    printf '[dry-run] seed_controls -- --exact seeded_controls_pass_bd025_loader kill_decisions_survive_seeding_without_becoming_pass_gates\n'
    printf '[dry-run] seed_join, registry_allocations, per-plant history and five rejection checks\n'
    return 77
  fi
  E2E_SCRATCH_ROOT="${E2E_SCRATCH_ROOT:-$(frob_scratch_dir phylum-negative-controls)}"
  e2e_init phylum_negative_controls N17-CX "$@"
  export FROB_TEST_SEED="$E2E_SEED"
  CARGO_TARGET_DIR="$(frob_target_dir "phylum-cx-${E2E_RUN_ID}")"
  export CARGO_TARGET_DIR
  mkdir -p "$CARGO_TARGET_DIR"
  frob_disk_preflight "$CARGO_TARGET_DIR" 8
  root="$E2E_REPO_ROOT"
  scratch="$E2E_SCRATCH_DIR/phylum"
  rel=crates/frob-conformance/registry
  mkdir -p "$scratch/crates/frob-conformance"
  cp -R "$root/$rel" "$scratch/$rel"
  cp -R "$root/registries" "$scratch/registries"
  cp "$root/franken-stack.lock" "$root/Cargo.toml" "$scratch/"
  # The validator resolves fixture and receipt references relative to the seed root.
  for support in docs fixtures receipts; do
    if [[ -d "$root/$support" ]]; then
      ln -s "$root/$support" "$scratch/$support"
    fi
  done
  before=$(phylum_digest "$root/$rel/controls.toml")
  e2e_step arithmetic "Check orbit counts, counterexamples, plant identities and rejection cases"
  e2e_cmd --name phylum -- "${cargo_cmd[@]}" --test phylum_counterexamples
  e2e_step seed "Run the seeder twice on an isolated copy"
  e2e_cmd --name first -- env FROB_SEED_ROOT="$scratch" "${cargo_cmd[@]}" --test seed_controls -- --ignored --exact seed
  first=$(phylum_digest "$scratch/$rel/controls.toml")
  e2e_cmd --name second -- env FROB_SEED_ROOT="$scratch" "${cargo_cmd[@]}" --test seed_controls -- --ignored --exact seed
  second=$(phylum_digest "$scratch/$rel/controls.toml")
  e2e_assert_digest_eq seed_replay "$first" "$second" --gate GATE-GAUNT-01
  e2e_step validate "Check the seeded controls with the BD-025 loader and test kill decisions"
  e2e_cmd --name validate -- env FROB_SEED_ROOT="$scratch" "${cargo_cmd[@]}" --test seed_controls -- --exact \
    seeded_controls_pass_bd025_loader kill_decisions_survive_seeding_without_becoming_pass_gates
  e2e_step history "Resolve every Phylum control and read its latest per-gate outcome"
  local report="$E2E_ARTIFACTS_DIR/phylum-controls.txt" report_rc=0
  phylum_report "$scratch" > "$report" 2>&1 || report_rc=$?
  if [[ $report_rc != 0 ]]; then
    cat "$report" >&2
    e2e_step rejection "$(tail -n 1 "$report")"
  fi
  while read -r tag cx nc name gate state last; do
    case "$tag" in
      plant) e2e_step "$cx-$nc-$gate" "$cx $nc $name $gate state=$state last=$last" ;;
      summary)
        e2e_step totals "entries=$cx controls=$nc runnable=$name obligations=$gate stale=$state findings=$last"
        e2e_metric entries "$cx" entries "==" 16
        e2e_metric plants "$nc" controls "==" 19 ;;
      finding) e2e_step "finding-$cx" "$cx $nc $name $gate $state $last" ;;
    esac
  done < "$report"
  e2e_assert_eq control_coverage "$report_rc" 0 --gate GATE-GAUNT-01
  e2e_step join "Check the seeded join and the allocation ledger"
  e2e_cmd --name join -- env FROB_SEED_ROOT="$scratch" "${cargo_cmd[@]}" --test seed_join
  e2e_cmd --name ledger -- "${cargo_cmd[@]}" --test registry_allocations
  e2e_assert_digest_eq live_unchanged "$before" "$(phylum_digest "$root/$rel/controls.toml")" --gate GATE-GAUNT-01
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
  phylum_main "$@"
fi
