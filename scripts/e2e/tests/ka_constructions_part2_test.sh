#!/usr/bin/env bash
# Exercise the production comparisons without invoking the Cargo suites.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
script=scripts/e2e/ka_constructions_part2.sh
# shellcheck source=/dev/null
source <(sed -n '/^chapter_hosts() {$/,/^}$/p; /^direct_matches() {$/,/^}$/p; /^replay_missing() {$/,/^}$/p' "$script")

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
reject() {
    local mutated status=0
    mutated="$(jq -e "$2" <<<"$1")"
    compare "$mutated" >/dev/null || status=$?
    if [[ $status != 1 ]]; then
        printf 'expected rejection for %s, got status %s\n' "$2" "$status" >&2
        exit 1
    fi
}
compare "$direct" >/dev/null
mixed="$(jq -c --argjson reg "$registry" '.entries += [$reg.entries[1] | .outcome="skipped"]' <<<"$direct")"
compare "$mixed" >/dev/null
compare "$(jq '.entries[1].outcome="obligation" | .entries |= reverse' <<<"$mixed")" >/dev/null
# The measured host must not hide a second, contradictory site. Keep
# these changes separate from the host mutations below.
for change in '.entries[1].outcome="pass"' '.entries[1].outcome="fail"' \
    '.entries[1].outcome="unbound"' 'del(.entries[1].outcome)' \
    '.entries += [ .entries[1] ]' '.entries += [ .entries[1] | .outcome="pass" ]' \
    '.entries[1].site="other"' '.entries[1].id="ka:KA-122@other"' \
    '.entries[1] |= (.site="other" | .id="ka:KA-122@other")' \
    '.entries[1].measured=.entries[0].measured' 'del(.entries[0])'; do
    reject "$mixed" "$change"
done
for change in '.entries=[]' '.entries+=.entries' '.entries[0].outcome="fail"' \
    '.entries[0].site="cuda"' '.entries[0].id="ka:KA-122@cuda"' \
    '.entries[0].synthetic=false' '.entries[0].determinism="D3"' \
    '.entries[0].reduced={"count":1,"target":2}' '.entries[0].first_diff="mismatch"' \
    '.entries[0].measured.value="1"' '.entries[0].measured.unit="s"' \
    '.entries[0].measured.threshold="0"' 'del(.entries[0].measured.name)'; do
    reject "$direct" "$change"
done
# Binding the second site makes both measurements mandatory, in either order.
registry="$(jq '.entries[1].measured=.entries[0].measured | .entries[1].outcome="obligation"' <<<"$registry")"
both="$(jq '.entries |= (map(del(.first_diff) | .outcome="pass") | reverse)' <<<"$registry")"
compare "$both" >/dev/null
reject "$both" 'del(.entries[0])'
reject "$both" '.entries[0].measured.value="0"'

# G5 has six fixed sites, independently of the G1 count. Distinguish an
# unavailable site (pending) from extra or contradictory entries (error).
g5="$(jq -nc '{entries: ["host","referee","strict","lockstep","cuda","metal"] |
    map({id:("ka:KA-127@"+.),site:.,outcome:"pass",measured:{name:"digest",value:"equal",threshold:"equal",unit:"bits"}})}')"
missing="$(replay_missing <(printf '%s\n' "$g5"))"
[[ -z $missing ]]
partial="$(jq 'del(.entries[5]) | .entries[4] |= (del(.measured) | .outcome="skipped")' <<<"$g5")"
missing="$(replay_missing <(printf '%s\n' "$partial"))"
[[ $missing == cuda,metal ]]
for change in '.entries += [ .entries[0] | .outcome="fail" ]' '.entries[2].id="other"' \
    '.entries += [ .entries[1] | .id="ka:KA-127@other" | .site="other" ]' \
    '.entries[3].first_diff="different"' 'del(.entries[3].measured)' '.entries[4].outcome="fail"' \
    '.entries[2].measured={}' '.entries[1].measured.value=""'; do
    altered="$(jq -ce "$change" <<<"$g5")"
    if replay_missing <(printf '%s\n' "$altered") >/dev/null; then
        printf 'accepted malformed replay for %s\n' "$change" >&2
        exit 1
    fi
done
printf 'KA2 host, direct and G5 receipt comparisons passed\n'
