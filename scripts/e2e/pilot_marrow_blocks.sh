#!/usr/bin/env bash
# e2e: bead=N13-23 milestone=M1 labels=marrow,frob-algebra,pilot seed=0 timeout_s=60 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT"
script=tools/pilots/marrow_blocks/rank.py
registry=crates/frob-conformance/registry/pilots.toml
doc=docs/delivery/pilots/marrow-blocks.md
frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 2
export FROB_PILOTS_ROOT="$E2E_REPO_ROOT"
e2e_init pilot_marrow_blocks N13-23 tool=host evidence=none \
    "scope=precedes the mechanism, no frob command" "script=$(b3sum --no-names "$script")" "$@"
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
# e2e_init enters a scratch directory. The frozen paths and git history
# below are relative to the working tree containing the registry.
cd "$E2E_REPO_ROOT"
# Use the register's own RCH-built example, with the live root. Building
# the example is separate from the one-core, one-minute measurement.
pilots="${FROB_PILOTS_TOOL:-target/debug/examples/pilots}"
if [ ! -x "$pilots" ]; then
    echo 'Set FROB_PILOTS_TOOL to the RCH-built frob-conformance example pilots' >&2
    exit 2
fi
e2e_step registration "Check the committed experiment before evaluating any rank"
python3 -IB "$script" --check
# Both files and the actual registration must already exist in history.
# Allow the first result to be appended locally for the post-run check.
prior="$(python3 -IB - "$registry" "$doc" "$script" <<'PY'
from pathlib import Path
import subprocess
import sys
import tomllib

def head(path):
    return subprocess.check_output(["git", "show", "HEAD:"+path])

def read(data):
    row, = [r for r in tomllib.loads(data.decode())["pilot"] if r["id"]=="PILOT-MARROW-01"]
    return row, row.pop("result", [])

reg = sys.argv[1]
for path in sys.argv[2:]:
    if Path(path).read_bytes() != head(path):
        raise ValueError("uncommitted pilot input "+path)
before,old = read(head(reg))
current,results = read(Path(reg).read_bytes())
if current!=before or results[:len(old)]!=old:
    raise ValueError("uncommitted or rewritten pilot")
print(results[0]["receipt"] if results else "registered")
PY
)"
e2e_cmd --name coverage -- "$pilots" complete --json
e2e_assert_json complete /ok true
e2e_cmd --name funding -- "$pilots" fundable --bead BD-325 --json
e2e_assert_json mechanism /bead BD-325
e2e_assert_eq registered_row "$(jq -r '[.mechanisms[] | select(.pilot_ids | index("PILOT-MARROW-01"))] | length' "$E2E_LAST_STDOUT")" 1
if [ "$prior" = registered ]; then
    e2e_assert_json pending /fundable false
    jq -e 'any(.mechanisms[]; (.pilot_ids | index("PILOT-MARROW-01")) != null and .fundable == false)' "$E2E_LAST_STDOUT"
fi

e2e_step ranks "Compute rational image bases before comparing with the hand counts"
e2e_cmd --name exact -- python3 -IB "$script"
e2e_assert_eq clean_exit "$E2E_LAST_EXIT" 0
data="$E2E_LAST_STDOUT"
digest="blake3:$(b3sum --no-names "$data")"
printf 'receipt=%s output=%s\n' "$digest" "$data"
if [ "$prior" != registered ]; then
    e2e_assert_eq immutable_first_receipt "$digest" "$prior"
fi
e2e_assert_json identity /pilot PILOT-MARROW-01
e2e_assert_json verdict /verdict falsifier-rejected
expected=(3 4 4 12 4 2)
for i in "${!expected[@]}"; do
    name="$(jq -r ".cases[$i].name" "$data")"
    actual="$(jq -r ".cases[$i].rank" "$data")"
    e2e_assert_json "${name}_hand" "/cases/$i/predicted" "${expected[$i]}"
    e2e_metric "${name}_rank" "$actual" count "==" "${expected[$i]}"
done
for test in idempotent c3_member d3_excluded wrong_type wrong_parity cross_axes polar_diagonal two_copies; do
    e2e_assert_json "$test" "/controls/$test" true
done
e2e_assert_json multiplicity /sixty_four_copy_dimension 16384
e2e_assert_json wrong_dimension /wrong_parity_rank 3
e2e_cmd --name exact_laws -- python3 -IB "$script" --test
e2e_assert_eq laws_exit "$E2E_LAST_EXIT" 0

e2e_step eligibility "Recheck both dependencies of the layer"
e2e_cmd --name result_funding -- "$pilots" fundable --bead BD-325 --json
if [ "$prior" = registered ]; then
    e2e_assert_json blocked /fundable false
else
    e2e_assert_json fundable /fundable true
    e2e_assert_eq both_pilots "$(jq -r '[.mechanisms[]|select(.fundable)|.pilot_ids[]]|sort|join(",")' "$E2E_LAST_STDOUT")" PILOT-EQUIV-01,PILOT-MARROW-01
fi
