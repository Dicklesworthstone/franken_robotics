#!/usr/bin/env bash
# Exercise the production comparisons without invoking the Cargo suites.
set -euo pipefail
cd "$(dirname "${BASH_SOURCE[0]}")/../../.." || exit 2
script=scripts/e2e/ka_constructions_part2.sh
SCRATCH="${BIG_SCRATCH:-${TMPDIR:-/tmp}}/frob-ka2-test-$$"
mkdir -p "$SCRATCH"
HELPERS_SH="$SCRATCH/ka2_helpers.sh"
sed -n '/^chapter_hosts() {$/,/^}$/p; /^direct_matches() {$/,/^}$/p; /^replay_missing() {$/,/^}$/p' "$script" > "$HELPERS_SH"
# shellcheck source=/dev/null
source "$HELPERS_SH"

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

# Static structural checks for N10-KA2 plant ordering, --gate tagging, and lint hygiene.
grep -Fq 'for plant in duplicate split-fixture to-set-eligible owner-missing printed-edit;' "$script"
# shellcheck disable=SC2016
grep -Fq 'e2e_assert_eq "$plant at $file" rejected accepted --gate "$gate"' "$script"
if grep -Fq 'e2e_cmd --name g5-entries' "$script"; then
    printf 'g5_determinism --list must not run inside e2e_cmd (tier-without-receipt lint)\n' >&2
    exit 1
fi

dry_rc=0
E2E_LOGS_ROOT="$SCRATCH/dry-logs" E2E_SCRATCH_ROOT="$SCRATCH/dry-scratch" \
    /bin/bash "$script" --dry-run > "$SCRATCH/dry.out" 2> "$SCRATCH/dry.err" || dry_rc=$?
if [[ $dry_rc != 77 ]]; then
    printf 'expected --dry-run exit 77, got %s\n' "$dry_rc" >&2
    exit 1
fi

# Behavioral --verify-plants replay for all three header plants with real frob-e2e lint.
FROB_E2E_BIN=""
for _cand in \
    "${E2E_BIN:-}" \
    "/Volumes/SANDISK_SSD/build/rch-target/frob-e2e/debug/frob-e2e" \
    "$PWD/target/debug/frob-e2e"; do
    if [[ -n $_cand && -x $_cand ]]; then
        FROB_E2E_BIN="$_cand"
        break
    fi
done

if [[ -n $FROB_E2E_BIN ]]; then
    STUB_BIN="$SCRATCH/stub-bin"
    mkdir -p "$STUB_BIN"
    cat > "$STUB_BIN/cargo" <<'STUBEOF'
#!/usr/bin/env bash
set -euo pipefail
test_target=""
prev=""
for arg in "$@"; do
    if [[ $prev == --test ]]; then
        test_target="$arg"
    fi
    prev="$arg"
done
if [[ $test_target == ka_constructions_part2 ]]; then
    mkdir -p "${FROB_KA_SCRATCH:?missing FROB_KA_SCRATCH}"
    for n in 114 115 119 120 121 122 132 133 134 135 136 137 138 139 140 141; do
        printf 'KA2_HOST KA-%d value %d\n' "$n" "$n"
    done
    printf 'KA2_COUNTS 0 0 50\n'
    for n in $(seq 92 141); do
        printf 'KA2_SEED KA-%03d GATE-TEST 0 1 0\n' "$n"
    done
    for p in duplicate split-fixture to-set-eligible owner-missing printed-edit; do
        f="${FROB_KA_SCRATCH}/${p}.toml"
        printf '# scratch plant %s\n' "$p" > "$f"
        printf 'KA2_REJECT %s %s\n' "$p" "$f"
    done
fi
printf 'test result: ok. 11 passed; 0 failed; 0 ignored\n'
exit 0
STUBEOF
    chmod +x "$STUB_BIN/cargo"

    for plant in to-set-eligible owner-missing printed-edit; do
        plogs="$SCRATCH/plant-${plant}-logs"
        pscratch="$SCRATCH/plant-${plant}-scratch"
        prc=0
        PATH="$STUB_BIN:$PATH" \
            E2E_BIN="$FROB_E2E_BIN" \
            E2E_PLANT_FAILURE="$plant" \
            E2E_LOGS_ROOT="$plogs" \
            E2E_SCRATCH_ROOT="$pscratch" \
            /bin/bash "$script" > "$SCRATCH/plant-${plant}.out" 2> "$SCRATCH/plant-${plant}.err" || prc=$?
        if [[ $prc != 1 ]]; then
            printf 'plant %s expected exit 1, got %s\n' "$plant" "$prc" >&2
            exit 1
        fi
        pndjson="$(find "$plogs" -maxdepth 3 -name '*.ndjson' | head -n 1)"
        if [[ -z $pndjson || ! -f $pndjson ]]; then
            printf 'plant %s produced no NDJSON log\n' "$plant" >&2
            exit 1
        fi
        if ! grep -Fq "${plant} at " "$pndjson"; then
            printf 'plant %s did not fire its exact plant arm in %s\n' "$plant" "$pndjson" >&2
            exit 1
        fi
        if ! "$FROB_E2E_BIN" lint "$pndjson" > "$SCRATCH/lint-${plant}.out" 2>&1; then
            printf 'plant %s failed frob-e2e lint:\n' "$plant" >&2
            cat "$SCRATCH/lint-${plant}.out" >&2
            exit 1
        fi
        caught_n="$(tail -n 1 "$pndjson" | jq -er '.gates[] | select(.id=="GATE-GAUNT-02") | .controls_caught')"
        measured_ok="$(tail -n 1 "$pndjson" | jq -r '.gates[] | select(.id=="GATE-GAUNT-02") | .measured_ok')"
        if [[ $caught_n -lt 2 || $measured_ok != false ]]; then
            printf 'plant %s expected controls_caught>=2 and measured_ok=false on GATE-GAUNT-02, got caught=%s measured_ok=%s\n' \
                "$plant" "$caught_n" "$measured_ok" >&2
            exit 1
        fi
    done
    printf 'KA2 --verify-plants replay and frob-e2e lint passed (3/3 plants, 0 findings)\n'
fi
