#!/usr/bin/env bash
# e2e: bead=N10-KA3 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=to-set-eligible,owner-missing,printed-edit
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then export E2E_DRY_RUN=1; shift; fi
e2e_init ka_constructions_part3 N10-KA3 "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-02
e2e_gate "$gate"
dry=${E2E_DRY_RUN:-0}
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE="${FROB_MILESTONE:-M1}"
[[ $FROB_MILESTONE =~ ^M[0-8]$ ]] || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-ka3-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR" RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
    export FROB_TEST_EVIDENCE_DIR="${FROB_TEST_EVIDENCE_DIR:-$E2E_ARTIFACTS_DIR/controls}"
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts" FROB_KA_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 16
fi

require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

verify_receipt() {
    local selector=$1 tier=$2 path=$E2E_LAST_RECEIPT
    e2e_assert_file "$selector receipt" "$path"
    require_equal "$selector digest" "${path##*/}" "$(b3sum --no-names "$path").json"
    require_equal "$selector tier/filter/seed" "$(jq -er '[.tier,.filter,.seed]|join(" ")' "$path")" "$tier $selector $E2E_SEED"
    require_equal "$selector exit" "$E2E_LAST_EXIT" "$(jq -er 'if any(.gates[];.line=="fail") then 101 else 0 end' "$path")"
}

# A measured obligation can be observed without earning gate credit.
# Require all bound sites to reproduce their full measurements exactly.
ka3_compare() {
    jq -e --slurpfile registry "$1" '
        def observation: del(.outcome,.first_diff);
        [$registry[0].entries[] | [.id,.site]] as $declared |
        [$registry[0].entries[] | select(.measured!=null) | observation] as $bound |
        ($bound|length)>0 and
        ((.entries|map(.id)|unique|length)==(.entries|length)) and
        all(.entries[];
            [.id,.site] as $key | ($declared|index([$key]))!=null and
            (if .measured==null then (.outcome=="skipped" or .outcome=="obligation")
             else .outcome=="pass" and .first_diff==null end)) and
        ($bound|sort_by(.id))==([.entries[]|select(.measured!=null)|observation]|sort_by(.id))
    ' "$2"
}

registry=crates/frob-conformance/registry/known_answers.toml
digest() { shasum -a 256 "$registry" | awk '{print $1}'; }
before="$(digest)"
for target in ka_constructions_part3 known_answer_registry known_answers_printout coverage_table; do
    e2e_step "$target" "Check the registry and generated views"
    e2e_cmd --name "$target" -- cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test "$target" -- --test-threads=1 --nocapture --format=pretty
    if [[ $dry != 1 ]]; then
        require_equal "$target exit" "$E2E_LAST_EXIT" 0
        require_equal "$target completed" "$(awk '/^test result: ok\. [1-9][0-9]* passed; 0 failed;/{n++}END{print n+0}' "$E2E_LAST_STDOUT")" 1
        if [[ $target == ka_constructions_part3 ]]; then chapter=$E2E_LAST_STDOUT; fi
    fi
done

marker() {
    awk -v key="$1 " 'index($0,key){n++; print substr($0,index($0,key)+length(key))} END{if(n!=1)exit 1}' "$chapter"
}
if [[ $dry != 1 ]]; then
    require_equal "distinct chapter witnesses" "$(awk '/KA3_OBS / {
        for(i=1;i<NF;i++) if($i=="KA3_OBS" && !seen[$(i+1)]++) n++
    } END{print n+0}' "$chapter")" 15
    counts="$(marker KA3_COUNTS)"
    [[ $counts =~ ^[0-9]+\ [0-9]+\ [0-9]+$ ]] || exit 1
    read -r tolerances empty unseeded <<<"$counts"
    e2e_metric open-tolerances "$tolerances" rows == 0 --gate "$gate"
    e2e_metric open-controls "$empty" rows == 0 --gate "$gate"
    e2e_metric unseeded "$unseeded" rows --observe
    (( tolerances==0 && empty==0 )) || exit 1
    for plant in duplicate to-set-eligible owner-missing printed-edit; do
        file="$(marker "KA3_REJECT $plant")"
        e2e_assert_file "$plant scratch" "$file"
        [[ -s $file && $file == "$FROB_KA_SCRATCH/"* ]] || exit 1
        if e2e_plant "$plant"; then
            e2e_assert_eq "$plant at $file" rejected accepted --gate "$gate"
            exit 1
        fi
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate "$gate" --observed "$file" --expected rejected
    done
fi

rows="$E2E_WORK_DIR/ka3-selectors.tsv"
python3 -B -c '
import sys,tomllib
with open(sys.argv[1],"rb") as f:
    records=tomllib.load(f)["ka"]
for i in range(142,191):
    r,=[r for r in records if r["id"]==f"KA-{i}"]
    print(r["id"],r["tier"],",".join(r["sites"]),r["due"],r["owner"],
          ",".join(r["control"]["nc"]) or "-",r["truth"]["value"],sep="\t")
' "$registry" > "$rows"

passed=0 future=0 obligations=0 unbound=0 skipped=0
pending="$E2E_WORK_DIR/ka3-pending.tsv"
while IFS=$'\t' read -r id tier sites due owner controls truth <&3; do
    case $tier in
        G0) target=g0_laws ;;
        G1) target=g1_known_answers ;;
        G3) target=g3_metamorphic ;;
        G5) target=g5_determinism ;;
        *) exit 2 ;;
    esac
    e2e_step "$id" "$tier $sites due $due for $owner"
    if [[ $dry == 1 ]]; then
        e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
        e2e_tier "$target" "$id" --mutations
        continue
    fi
    data="$(marker "KA3_ROW $id")"
    read -r declared listed when carrier eligible tolerance <<<"$data"
    require_equal "$id selection" "$declared $listed $when $carrier" "$tier $sites $due $owner" --ka "$id"
    [[ $eligible =~ ^eligible=(true|false)$ && -n $tolerance && -n $truth ]] || exit 1
    if (( ${due#M} > ${FROB_MILESTONE#M} )); then
        future=$((future+1))
        printf '%s\t%s\t%s\n' "$due" "$owner" "$id" >> "$pending"
        require_equal "$id $eligible pending until $due" "$when" "$due" --ka "$id"
        continue
    fi
    e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
    verify_receipt "ka:$id" G1
    receipt=$E2E_LAST_RECEIPT
    IFS=, read -ra site_list <<<"$sites"
    require_equal "$id site count" "$(jq -er '.entries|length' "$receipt")" "${#site_list[@]}" --ka "$id"
    checks="$(jq -cr '[.controls[]|[.id,.outcome]]' "$receipt")"
    if [[ $eligible == eligible=true ]]; then
        missing="$(jq -er --arg nc "$controls" '($nc|split(","))-[.controls[]|select(.outcome=="caught")|.id]|length' "$receipt")"
        require_equal "$id missing controls" "$missing" 0 --ka "$id"
    fi
    bound=0
    for site in "${site_list[@]}"; do
        key="$id@$site"
        entry="$(jq -ce --arg s "$site" '[.entries[]|select(.site==$s)]|select(length==1)|.[0]' "$receipt")"
        value="$(jq -er '.measured.value // "none"' <<<"$entry")"
        outcome="$(jq -er .outcome <<<"$entry")"
        detail="$(jq -r '.first_diff // ""' <<<"$entry")"
        require_equal "$key $eligible $outcome $detail observed=$value truth=$truth tolerance=$tolerance controls=$checks" "$(jq -er .id <<<"$entry")" "ka:$key" --ka "$id"
        case $outcome in
            pass) [[ $eligible == eligible=true && $value != none ]] || exit 1 ;;
            obligation) [[ $eligible == eligible=false ]] || exit 1 ;;
            skipped|unbound) [[ $value == none ]] || exit 1 ;;
            *) e2e_assert_eq "$key $detail in $receipt" "$outcome" pass --ka "$id"; exit 1 ;;
        esac
        case "$key" in
            KA-149@host|KA-15[01259]@host|KA-15[34678]@auditor|KA-160@auditor|KA-172@host|KA-176@host|KA-180@host)
                expected="$(marker "KA3_OBS $key")"
                [[ -n $expected && $value != none && $(jq -r .synthetic <<<"$entry") == true ]] || exit 1
                require_equal "$key chapter vs registry" "$value" "$expected" --ka "$id" ;;
        esac
        if [[ $value != none ]]; then bound=1; fi
    done
    if ((bound)); then
        e2e_tier "$target" "$id" --mutations
        verify_receipt "$id" "$tier"
        [[ $E2E_LAST_EXIT == 0 ]] || exit 1
        if ! ka3_compare "$receipt" "$E2E_LAST_RECEIPT" >/dev/null; then
            e2e_assert_eq "$id receipts $receipt $E2E_LAST_RECEIPT" mismatch match --ka "$id"
            exit 1
        fi
    fi
    state="$(jq -er '.counts.known_answers |
        if .due!=1 or .controls_missed>0 then "fail"
        elif .skipped_sites>0 then "skipped"
        elif .failed>0 then "fail"
        elif .unbound==1 then "unbound"
        elif .obligations==1 then "obligation"
        elif .passed==1 and .controls_caught>0 then "pass"
        else "fail" end' "$receipt")"
    case "$state" in
        pass) passed=$((passed+1)); continue ;;
        unbound) unbound=$((unbound+1)) ;;
        skipped) skipped=$((skipped+1)) ;;
        obligation) obligations=$((obligations+1)) ;;
        *) e2e_assert_eq "$id counts in $receipt" "$state" pass --ka "$id"; exit 1 ;;
    esac
    printf '%s\t%s\t%s\n' "$due" "$owner" "$id" >> "$pending"
done 3< "$rows"
if [[ $dry == 1 ]]; then exit 77; fi
e2e_step summary "KA-142 through KA-190"
after="$(digest)"
e2e_assert_digest_eq registry "$before" "$after"
[[ $before == "$after" ]] || exit 1
require_equal denominator "$((passed+future+obligations+unbound+skipped))" 49
e2e_metric rows-passed "$passed" rows --observe
e2e_metric rows-future "$future" rows --observe
e2e_metric rows-unbound "$unbound" rows --observe
e2e_metric rows-skipped "$skipped" rows --observe
e2e_metric obligations "$obligations" rows --observe
if [[ -s $pending ]]; then
    for col in 1 2; do
        cut -f "$col" "$pending" | LC_ALL=C sort | uniq -c | while read -r count label; do
            e2e_metric "pending-$label" "$count" rows --observe
        done
    done
fi
if ((unseeded || unbound || skipped || obligations)); then
    e2e_skip "N10-KA3 passed=$passed future=$future unbound=$unbound skipped=$skipped obligations=$obligations unseeded=$unseeded"
    exit 77
fi
