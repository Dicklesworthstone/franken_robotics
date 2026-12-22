#!/usr/bin/env bash
# e2e: bead=BD-047 milestone=M1 labels=marrow,frob-lie gates=GATE-MARROW-01 seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/marrow_laws.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/marrow_laws.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init marrow_frames BD-047 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
marrow_setup

e2e_step types "Compile the well-typed example and require all five E0308 diagnostics"
e2e_cmd --name doctests -- cargo test -j 2 -p frob-lie --doc -- --test-threads=1
e2e_assert_eq doctests_exit "$E2E_LAST_EXIT" 0
# Use source positions, since rustdoc's test names contain line numbers.
# An unrelated failing doctest cannot stand in for any of the five cases.
checks="$(python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" <<'PY'
from pathlib import Path
import sys
source=Path("crates/frob-lie/src/frames.rs").read_text().splitlines()
output=[line for p in sys.argv[1:] for line in Path(p).read_text().splitlines()
        if "src/frames.rs" in line and line.startswith("test ")]
marker="//! "+chr(96)*3+"compile_fail,E0308"
locations=[i for i,line in enumerate(source,1) if line==marker]
labels=["compose","add","pair","twist_on_load","wrong_variance"]
if len(locations)!=len(labels):
    raise ValueError("the five E0308 tests must remain distinct")
for label,i in zip(labels,locations):
    seen=[s for s in output if "(line %d)"%i in s and s.endswith("... ok")]
    print(label, int(len(seen)==1 and "compile fail" in seen[0]))
print("well_typed",int(any("compile fail" not in s and s.endswith("... ok") for s in output)))
PY
)"
while read -r name observed; do
    e2e_assert_eq "frame_$name" "$observed" 1
done <<<"$checks"

e2e_step laws "Check power, momentum and transform identities through the typed API"
e2e_cmd --name frames -- cargo test -j 2 -p frob-lie --test frames -- --nocapture --test-threads=1
e2e_assert_eq frames_exit "$E2E_LAST_EXIT" 0
receipt="$E2E_WORK_DIR/frames.jsonl"
names=pairing_invariant,pushforward_pullback_inverse,twist_map_functor,transform_loop_identity
marrow_measurements frame_law se3 "$names" "$receipt"
marrow_record "$receipt"

e2e_step planar "KA-228. Read the two-link torques, velocities and three powers from the test"
fixture="$(python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" <<'PY'
import math,pathlib,sys
marker="planar_2r "
rows=[s.split(marker,1)[1] for p in sys.argv[1:] for s in pathlib.Path(p).read_text().splitlines()
      if marker in s]
if len(rows)!=1:
    raise ValueError("expected one planar_2r in crates/frob-lie/tests/frames.rs")
pairs=rows[0].split()
row=dict(kv.split("=",1) for kv in pairs)
expected={"tau1":(-3.,"N*m"),"tau2":(-3.,"N*m"),"vx":(-.03,"m/s"),"vy":(.08,"m/s"),
          "point":(-.3,"W"),"screw":(-.3,"W"),"joint":(-.3,"W")}
if len(row)!=len(pairs) or row.keys()!=expected.keys():
    raise ValueError("missing, extra or duplicate planar_2r fields")
for key,(value,unit) in expected.items():
    actual=float(row[key])
    if not math.isfinite(actual):
        raise ValueError(f"nonfinite {key} in crates/frob-lie/tests/frames.rs")
    print(key,actual,unit,abs(actual-value)/math.ulp(value))
PY
)"
while read -r name value unit error; do
    e2e_metric "$name" "$value" "$unit" --observe
    e2e_metric "${name}_error" "$error" ulp "<=" 4 --gate GATE-MARROW-01
done <<<"$fixture"

frame_control() {
    local feature="$1" test="$2" diagnostic="$3"
    e2e_cmd --name "$feature" --expect-exit 101 -- env "FROB_PLANTED=frob-lie/$feature" \
        cargo test -j 2 -p frob-lie --features planted --test frames -- "$test" --exact
    e2e_assert_libtest_control "CX-${feature#cx-}" GATE-MARROW-01 --exact "$test"
    e2e_assert_eq "${feature}_reason" "$(grep -Fc "BD-047:$feature $diagnostic" "$E2E_LAST_STDOUT")" 1
}
e2e_step mutants "Require the missing point offset and the lost moment arm to fail by value"
frame_control cx-117 planar_2r_lower_rows_shortcut_is_wrong "missing angular contribution"
frame_control cx-099 wrench_pushforward_hand_check "lost moment arm"

e2e_step capability "Require the frame capability to report its actual qualification"
e2e_cmd --name capabilities -- "${FROB_BIN:-frob}" capabilities --json
e2e_assert_eq capabilities_exit "$E2E_LAST_EXIT" 0
entry="$(jq -ce '[.result.capabilities[] | select(.id=="cap:frame-typing")] |
    if length==1 then .[0] else error("expected one frame-typing capability") end' "$E2E_LAST_STDOUT")"
e2e_assert_eq frame_gate "$(jq -r '(.gates|index("GATE-MARROW-01")) != null' <<<"$entry")" true
if [ "$(jq -r .status <<<"$entry")" = implemented ]; then
    e2e_assert_eq passed_gate "$(jq -r 'any(.result.gates[]; .id=="GATE-MARROW-01" and
        .status=="pass" and (.measured|length)>0)' "$E2E_LAST_STDOUT")" true
fi

e2e_step proof "Require the exact pairing identity, then reject each independent fault"
marrow_proof accept-T-05 accept
marrow_proof reject-T-05-twist reject
marrow_proof reject-T-05-coefficient reject
marrow_proof reject-T-05-rotation reject
