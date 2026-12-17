#!/usr/bin/env bash
# Build-free regression checks for KA3 selectors and receipt comparison.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
script=scripts/e2e/ka_constructions_part3.sh
# shellcheck source=/dev/null
source <(sed -n '/^ka3_compare() {$/,/^}$/p' "$script")
row='{"id":"ka:KA-172@host","site":"host","outcome":"obligation","first_diff":"pending",
      "determinism":"D3","synthetic":true,
      "measured":{"name":"residual","value":"1e-9","unit":"component","threshold":"<= 1e-7"}}'
registry="$(jq -c '{entries:[.]}' <<<"$row")"
direct="$(jq -c '.entries[0]|=(del(.first_diff)|.outcome="pass")' <<<"$registry")"
compare() {
    ka3_compare <(printf '%s\n' "$registry") <(printf '%s\n' "$1")
}
compare "$direct" >/dev/null
# One measured host can coexist with an unavailable referee. An unknown
# site, a failed site or an empty pass cannot hide behind the host result.
registry="$(jq -c '.entries[0].id="ka:KA-176@host" | .entries+=[{id:"ka:KA-176@referee",site:"referee",outcome:"obligation"}]' <<<"$registry")"
direct="$(jq -c '.entries[0].id="ka:KA-176@host"' <<<"$direct")"
mixed="$(jq -c '.entries+=[{id:"ka:KA-176@referee",site:"referee",outcome:"skipped"}]' <<<"$direct")"
compare "$mixed" >/dev/null
compare "$direct" >/dev/null
for change in '.entries=[]' '.entries+=.entries' '.entries[0].outcome="fail"' \
    '.entries[0].synthetic=false' '.entries[0].determinism="D0"' '.entries[0].site="referee"' \
    '.entries[0].measured.threshold="<= 1"' '.entries[0].measured.value="0"' \
    '.entries[0].first_diff="different"' 'del(.entries[0].measured)' \
    '.entries[1].site="device"' '.entries[1].id="other"' '.entries[1].outcome="pass"' \
    '.entries[1].outcome="fail"'; do
    changed="$(jq -ce "$change" <<<"$mixed")"
    status=0
    compare "$changed" >/dev/null || status=$?
    if [[ $status != 1 ]]; then
        printf 'expected rejection of %s, status %s\n' "$change" "$status" >&2
        exit 1
    fi
done

# An explicit dry run uses only the existing log writer. Compare exact
# order and targets, including both G5 rows and the peer G0 lookup.
export FROB_E2E_TOOL="${FROB_E2E_TOOL:-$PWD/target/debug/frob-e2e}"
[[ -x $FROB_E2E_TOOL ]] || { printf 'prebuilt frob-e2e unavailable\n' >&2; exit 77; }
status=0
output="$(bash "$script" --dry-run)" || status=$?
[[ $status == 77 ]] || { printf 'dry-run exit %s\n' "$status" >&2; exit 1; }
printf '%s\n' "$output" | python3 -B -c '
import sys,tomllib
from itertools import zip_longest
with open("crates/frob-conformance/registry/known_answers.toml","rb") as f:
    data=tomllib.load(f)["ka"]
targets={"G0":"g0_laws","G1":"g1_known_answers","G3":"g3_metamorphic","G5":"g5_determinism"}
want=[]
for n in range(142,191):
    key=f"KA-{n}"
    row,=[r for r in data if r["id"]==key]
    want.extend([("g1_known_answers","ka:"+key),(targets[row["tier"]],key)])
seen=[]
for line in sys.stdin:
    if line.startswith("[dry-run tier] "):
        args=line.split()
        seen.append((args[args.index("--test")+1],args[-1]))
for i,(a,b) in enumerate(zip_longest(seen,want)):
    if a!=b:
        raise SystemExit(f"selector {i}: observed {a}, expected {b}")
print(f"KA3 verified {len(seen)} ordered selectors and 14 receipt negatives")
'
