#!/usr/bin/env bash
# e2e: bead=frob-n13-15-28r4 milestone=M1 labels=marrow,geometry,exact gates=GATE-MARROW-03 seed=0 timeout_s=3500 needs=cpu plants=
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
e2e_init marrow_symmetry_core frob-n13-15-28r4 "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf '%s\n' 'cargo test -p frob-algebra -p frob-conformance --test symmetry_core --test exact_parity'
    exit 77
fi
cd "$E2E_REPO_ROOT"
CARGO_TARGET_DIR="$(frob_target_dir "frob-symmetry-core-$E2E_RUN_ID")"
export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 FROB_TEST_SEED="$E2E_SEED"
frob_disk_preflight "$CARGO_TARGET_DIR" 8
e2e_step discovery "GATE-MARROW-03 synthetic exact trees at $(git rev-parse HEAD)"
e2e_cmd --name mechanical -- cargo test -j 1 --config profile.test.debug=0 \
    --config profile.test.package.frob-algebra.opt-level=1 \
    --config profile.test.package.frob-core.opt-level=1 \
    -p frob-algebra -p frob-conformance --test symmetry_core --test exact_parity \
    -- --nocapture --test-threads=1
e2e_assert_eq suite_exit "$E2E_LAST_EXIT" 0
stats="$(python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" <<'PY'
import pathlib, re, sys
text = "\n".join(pathlib.Path(p).read_text() for p in sys.argv[1:])
expect = {"quad":4, "hex":12, "handed":6, "biped":2, "long-leg":1, "axial":2,
          "free-nine":4, "fixed-nine":2, "long-root":2, "free-eight":4,
          "sole":1, "gear":1, "limits":1, "mass":1, "tiny":1, "tiny-imported":4}
paths = {"sole":"bodies[1].interface", "gear":"coordinates[0].signed_ratio",
         "limits":"coordinates[0].limits[0]", "mass":"bodies[1].inertia[3][3]"}
measured = {}
for m in re.finditer(r"mechanical fixture=([a-z-]+) source=synthetic expected=(\d+) found=(\d+) candidates=(\d+) survivors=(\d+) peak_bits=(\d+) wall_us=(\d+)$",text,re.M):
    name = m[1]
    if name not in expect or name in measured:
        raise ValueError(f"unexpected or duplicate mechanical fixture {name}")
    wanted,found,candidates,survivors,peak,wall = map(int,m.groups()[1:])
    if (wanted != expect[name] or found != wanted or survivors != wanted or
            not 0 < peak <= 4096 or wall < 1 or (candidates == 0 and name != "axial")):
        raise ValueError(f"incorrect mechanical result {m[0]}")
    bound = {"quad":48,"biped":48,"hex":240,"handed":240}.get(name)
    if bound and candidates != bound:
        raise ValueError(f"candidate bound failed {m[0]}")
    measured[name] = (wanted,found,candidates,survivors,peak,wall)
if set(measured) != set(expect):
    raise ValueError(f"missing fixtures {set(expect)-set(measured)}")
changes = {}
for m in re.finditer(r"mechanical_break fixture=([a-z]+) path=(\S+) removed=3$",text,re.M):
    if m[1] in changes or paths.get(m[1]) != m[2]:
        raise ValueError(f"invalid first mismatch {m[0]}")
    changes[m[1]]=m[2]
if changes != paths:
    raise ValueError(f"missing first mismatch {set(paths)-set(changes)}")
runs = re.findall(r"mechanical_parity proper=(\d+) improper=(\d+) peak_relative=(\S+)$",text,re.M)
if len(runs)!=1 or runs[0][:2] != ("500","500") or not 0 <= float(runs[0][2]) < 1e-12:
    raise ValueError(f"invalid parity run {runs}")
for name,values in measured.items():
    print("fixture",name,*values)
for name,path in changes.items():
    print("break",name,path,paths[name])
print("parity", *runs[0])
PY
)"
while read -r kind label a b candidates survivors peak wall; do
    case "$kind" in
        fixture)
            e2e_assert_eq "synthetic_${label}_order" "$b" "$a"
            e2e_metric "synthetic_${label}_candidates" "$candidates" count --observe
            e2e_metric "synthetic_${label}_survivors" "$survivors" count '==' "$a"
            e2e_metric "synthetic_${label}_peak" "$peak" bits '<=' 4096
            e2e_metric "synthetic_${label}_wall" "$wall" us --observe ;;
        break)
            e2e_assert_eq "synthetic_${label}_first_mismatch" "$a" "$b" ;;
        parity)
            e2e_assert_eq proper "$label" 500
            e2e_assert_eq improper "$a" 500
            e2e_metric parity_peak "$b" relative '<' 1e-12 ;;
        *) exit 1 ;;
    esac
done <<<"$stats"
e2e_step summary "GATE-MARROW-03 synthetic core only. Separate real archetypes run through analyze.symmetry."
