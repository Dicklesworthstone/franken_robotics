#!/usr/bin/env bash
# Exercise the production comparisons without invoking the Cargo suites.
set -euo pipefail
script="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd -P)/ka_constructions_part2.sh"
# shellcheck source=/dev/null
source <(sed -n '/^chapter_hosts() {$/,/^}$/p; /^direct_matches() {$/,/^}$/p' "$script")

records="$(for n in 114 115 119 120 121 122 {132..141}; do
    printf 'test prefix ... KA2_HOST KA-%d value %d\n' "$n" "$n"
done)"
chapter_hosts <(printf '%s\n' "$records") | grep -x 'KA-114 value 114'
for bad in "${records%$'\n'*}" "$records"$'\nKA2_HOST KA-114 duplicate' \
    "${records/KA-132/KA-133}" "${records/KA-132/KA-128}" "${records/ value 132/ }"; do
    if chapter_hosts <(printf '%s\n' "$bad") >/dev/null; then
        printf 'accepted incomplete or duplicate host coverage\n' >&2
        exit 1
    fi
done

registry='{"entries":[
  {"id":"ka:KA-122@host","site":"host","outcome":"obligation","first_diff":"control pending",
   "measured":{"name":"steps","value":"20000000","unit":"exact","threshold":"20000000"},
   "determinism":"D0","synthetic":true},
  {"id":"ka:KA-122@cuda","site":"cuda","outcome":"unbound","synthetic":false}
]}'
direct="$(jq '.entries |= [.[0]] | .entries[0] |= (del(.first_diff) | .outcome="pass")' <<<"$registry")"
compare() {
    direct_matches <(printf '%s\n' "$registry") <(printf '%s\n' "$1")
}
compare "$direct" >/dev/null
for change in '.entries=[]' '.entries+=.entries' '.entries[0].outcome="fail"' \
    '.entries[0].site="cuda"' '.entries[0].id="ka:KA-122@cuda"' \
    '.entries[0].synthetic=false' '.entries[0].determinism="D3"' \
    '.entries[0].reduced={"count":1,"target":2}' '.entries[0].first_diff="mismatch"' \
    '.entries[0].measured.value="1"' '.entries[0].measured.unit="s"' \
    '.entries[0].measured.threshold="0"' 'del(.entries[0].measured.name)'; do
    mutated="$(jq -e "$change" <<<"$direct")"
    status=0
    compare "$mutated" >/dev/null || status=$?
    if [[ $status != 1 ]]; then
        printf 'expected rejection for %s, got status %s\n' "$change" "$status" >&2
        exit 1
    fi
done
printf 'KA2 host and direct receipt comparisons passed\n'
