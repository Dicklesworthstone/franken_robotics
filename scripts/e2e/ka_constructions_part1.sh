#!/usr/bin/env bash
# e2e: bead=N10-KA1 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=boundary-control,printed-edit,renumber
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init ka_constructions_part1 N10-KA1 "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-02
e2e_gate "$gate"
# An outstanding obligation exits 77. Never let it hide a failed assertion.
require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

verify_receipt() {
    local selector=$1 expected_tier=$2 path=$E2E_LAST_RECEIPT hash
    e2e_assert_file "$selector receipt" "$path"
    [[ -f $path ]] || exit 1
    hash="$(b3sum --no-names "$path")"
    require_equal "$selector digest" "${path##*/}" "$hash.json"
    require_equal "$selector filter" "$(jq -er .filter "$path")" "$selector"
    require_equal "$selector tier" "$(jq -er .tier "$path")" "$expected_tier"
    require_equal "$selector seed" "$(jq -er .seed "$path")" "$E2E_SEED"
    require_equal "$selector exit" "$E2E_LAST_EXIT" "$(jq -er 'if any(.gates[]; .line=="fail") then 101 else 0 end' "$path")"
}
dry=${E2E_DRY_RUN:-0}
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE="${FROB_MILESTONE:-M1}"
[[ $FROB_MILESTONE =~ ^M[0-9]+$ ]] || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-ka1-$E2E_RUN_ID")"
    # Each selector still executes its own controls. Only their compiled
    # dependencies persist under this run's separate control-runner target.
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR" RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
    export FROB_TEST_EVIDENCE_DIR="${FROB_TEST_EVIDENCE_DIR:-$E2E_ARTIFACTS_DIR/controls}"
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts" FROB_KA_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    # The verifier measured about 4 GiB per cold target before debug stripping.
    # Budget for the main and mutation targets plus distinct feature variants.
    frob_disk_preflight "$CARGO_TARGET_DIR" 16
fi
registry=crates/frob-conformance/registry/known_answers.toml
digest() { shasum -a 256 "$registry" | awk '{print $1}'; }
before="$(digest)"
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
e2e_step registry "Load the construction rows, seed in memory and reject four scratch edits"
e2e_cmd --name chapter -- "${suite[@]}" ka_constructions_part1 -- --test-threads=1 --nocapture --format=pretty
if [[ $dry != 1 ]]; then
    chapter=$E2E_LAST_STDOUT
    require_equal chapter "$E2E_LAST_EXIT" 0
    for label in KA1_ROW KA1_SEED; do
        require_equal "$label" "$(awk -v k="$label KA-" 'index($0,k){n++}END{print n+0}' "$chapter")" 55
    done
    require_equal "distinct mechanics hosts" "$(awk 'match($0,/KA1_HOST KA-[0-9][0-9][0-9] /){
        id=substr($0,RSTART+9,6); if(seen[id]++) duplicate=1; n++
    } END{print duplicate ? "duplicate" : n+0}' "$chapter")" 30
    for plant in boundary-control printed-edit renumber duplicate; do
        marker="KA1_REJECT $plant KA-059 "
        evidence="$(awk -v k="$marker" 'index($0,k){print substr($0,index($0,k))}' "$chapter")"
        seen="$(awk -v k="$marker" 'index($0,k){n++}END{print n+0}' "$chapter")"
        if [[ $plant != duplicate ]] && e2e_plant "$plant"; then
            e2e_assert_eq "planted invalid input $evidence" "$seen" 0
            exit 1
        fi
        require_equal "reject $plant exactly once" "$seen" 1
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate "$gate" --observed "$evidence" --expected "$marker"
    done
fi
for target in known_answer_registry known_answers_printout; do
    e2e_step "$target" "Validate the registry and its committed views"
    e2e_cmd --name "$target" -- "${suite[@]}" "$target" -- --test-threads=1 --format=pretty
    if [[ $dry != 1 ]]; then
        require_equal "$target" "$E2E_LAST_EXIT" 0
        require_equal "$target ran tests" "$(awk '/^test .* \.\.\. ok$/{n++}END{print (n>0)}' "$E2E_LAST_STDOUT")" 1
    fi
done

# Read actual tier, site and milestone declarations. A corrupt or missing
# declaration must not silently shorten the loop.
rows="$(python3 -B -c '
import sys,tomllib
with open(sys.argv[1],"rb") as source:
    data=tomllib.load(source)["ka"]
for i in range(37,92):
    row,=[r for r in data if r["id"]==f"KA-{i:03}"]
    print(row["id"],row["tier"],",".join(row["sites"]),row["due"],
          ",".join(row["control"]["nc"]) or "-",row["tolerance"]["kind"],row["truth"]["value"],sep="\t")
' "$registry")"
passed=0 unbound=0 failed=0 pending=0 obligations=0 unseeded=0 unset_tolerances=0
pending_by_milestone=()
while IFS=$'\t' read -r id tier sites due controls kind truth; do
    case "$tier" in
        G0) target=g0_laws ;;
        G1) target=g1_known_answers ;;
        G2) target=g2_parity ;;
        G3) target=g3_metamorphic ;;
        *) exit 2 ;;
    esac
    e2e_step "$id" "Select $tier $sites due $due"
    if [[ $dry == 1 ]]; then
        e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
        e2e_tier "$target" "$id" --mutations
        continue
    fi
    info="$(awk -v k="KA1_ROW $id " 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
    read -r declared listed when spec eligible tolerance <<<"$info"
    require_equal "$id selection" "$declared $listed $when" "$tier $sites $due" --ka "$id"
    [[ -n $spec && -n $truth && -n $tolerance ]] || exit 2
    if [[ $controls == - ]]; then unseeded=$((unseeded+1)); fi
    if [[ $kind == to-set ]]; then unset_tolerances=$((unset_tolerances+1)); fi
    if (( ${due#M} > ${FROB_MILESTONE#M} )); then
        pending=$((pending+1))
        index=${due#M}
        pending_by_milestone[index]=$(("${pending_by_milestone[index]:-0}"+1))
        require_equal "$id $spec $eligible pending until $due" "$when" "$due" --ka "$id"
        continue
    fi
    # Registry dispatch visits even sites with no direct entry. A missing
    # binding on an eligible row fails G1. Require its actual failure receipt.
    e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
    verify_receipt "ka:$id" G1
    receipt=$E2E_LAST_RECEIPT
    IFS=, read -ra site_list <<<"$sites"
    require_equal "$id sites" "$(jq -er '.entries|length' "$receipt")" "${#site_list[@]}" --ka "$id"
    checks="$(jq -cr '[.controls[]|[.id,.outcome]]' "$receipt")"
    if jq -e 'any(.controls[]; .outcome=="stale")' "$receipt" >/dev/null; then
        printf '%s stale control in %s, see observations in %s\n' "$id" "$receipt" "$FROB_TEST_EVIDENCE_DIR" >&2
    fi
    if [[ $eligible == eligible=true ]]; then
        caught="$(jq -r --arg ids "$controls" '
            [.controls[] | select(.outcome=="caught") | .id] as $caught |
            ($ids|split(",")) - $caught | length' "$receipt")"
        require_equal "$id missing catches for $controls" "$caught" 0 --ka "$id"
    fi
    # All declared host sites now have computations. A row can remain
    # ineligible for its missing control even after that computation runs.
    witness="$(awk -v k="KA1_HOST $id " 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
    bound=0
    for site in "${site_list[@]}"; do
        entry="$(jq -ce --arg site "$site" '[.entries[]|select(.site==$site)]|select(length==1)|.[0]' "$receipt")"
        measured="$(jq -er '.measured.value // "none"' <<<"$entry")"
        outcome="$(jq -er '.outcome' <<<"$entry")"
        if [[ $measured != none ]]; then bound=1; fi
        require_equal "$id@$site $spec $eligible $outcome observed=$measured expected=$truth tolerance=$tolerance controls=$checks" \
            "$(jq -er '.id' <<<"$entry")" "ka:$id@$site" --ka "$id"
        if [[ $site == host ]]; then
            require_equal "$id host measurement in $receipt" \
                "$(jq -r '(.measured.value | strings | length) > 0' <<<"$entry")" true --ka "$id"
            if [[ -n $witness ]]; then
                require_equal "$id chapter vs registry" "$measured" "$witness" --ka "$id"
            fi
        fi
        case "$outcome" in
            pass) [[ $eligible == eligible=true && $measured != none ]] || exit 1 ;;
            unbound) [[ $measured == none ]] || exit 1 ;;
            obligation) [[ $eligible == eligible=false ]] || exit 1 ;;
            *) e2e_assert_eq "$id@$site $(jq -r '.first_diff' <<<"$entry")" "$outcome" pass --ka "$id"; exit 1 ;;
        esac
    done
    if ((bound)); then
        e2e_tier "$target" "$id" --mutations
        verify_receipt "$id" "$tier"
        require_equal "$id direct exit" "$E2E_LAST_EXIT" 0 --ka "$id"
        missing="$(jq -er --slurpfile reg "$receipt" '
          [.entries[] | select(.outcome=="pass") | [.id,.site,.measured]] as $observed |
          [$reg[0].entries[] | select(.measured!=null) | [.id,.site,.measured]] - $observed | length' "$E2E_LAST_RECEIPT")"
        require_equal "$id missing or changed direct measurements" "$missing" 0 --ka "$id"
    fi
    state="$(jq -er '.counts.known_answers |
        if .due!=1 or .controls_missed>0 or .failed>0 or .skipped_sites>0 then "fail"
        elif .unbound==1 then "unbound"
        elif .obligations==1 then "obligation"
        elif .passed==1 and .controls_caught>0 then "pass"
        else "fail" end' "$receipt")"
    case "$state" in
        pass) passed=$((passed+1)) ;;
        unbound) unbound=$((unbound+1)) ;;
        obligation) obligations=$((obligations+1)) ;;
        *) failed=$((failed+1)) ;;
    esac
done <<<"$rows"
if [[ $dry == 1 ]]; then exit 77; fi
after="$(digest)"
e2e_assert_digest_eq registry "$before" "$after"
[[ $before == "$after" ]] || exit 1
require_equal denominator "$((passed+unbound+failed+pending+obligations))" 55
e2e_metric rows-passed "$passed" rows --observe
e2e_metric rows-failed "$failed" rows == 0 --gate "$gate"
e2e_metric rows-pending "$pending" rows --observe
if ((pending)); then
    for index in "${!pending_by_milestone[@]}"; do
        e2e_metric "pending-M$index" "${pending_by_milestone[index]}" rows --observe
    done
fi
e2e_metric rows-unbound "$unbound" rows --observe
e2e_metric obligations "$obligations" rows --observe
e2e_metric open-tolerances "$unset_tolerances" rows == 0 --gate "$gate"
e2e_metric unseeded "$unseeded" rows --observe
if ((failed || unset_tolerances)); then exit 1; fi
if ((unseeded || unbound || obligations)); then
    e2e_skip "N10-KA1 passed=$passed pending=$pending unbound=$unbound obligations=$obligations unseeded=$unseeded"
    exit 77
fi
