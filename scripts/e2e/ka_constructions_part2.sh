#!/usr/bin/env bash
# e2e: bead=N10-KA2 milestone=M1 labels=gauntlet,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=to-set-eligible,owner-missing,printed-edit
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init ka_constructions_part2 N10-KA2 "$@"
cd "$E2E_REPO_ROOT" || exit 2
gate=GATE-GAUNT-02
e2e_gate "$gate"
dry=${E2E_DRY_RUN:-0}
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE="${FROB_MILESTONE:-M1}"
[[ $FROB_MILESTONE =~ ^M[0-8]$ ]] || exit 2
if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-ka2-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR" RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1
    export CARGO_PROFILE_DEV_DEBUG=0 CARGO_PROFILE_TEST_DEBUG=0 CARGO_INCREMENTAL=0
    export FROB_TEST_EVIDENCE_DIR="${FROB_TEST_EVIDENCE_DIR:-$E2E_ARTIFACTS_DIR/controls}"
    export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts" FROB_KA_SCRATCH="$E2E_WORK_DIR/inputs"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 16
fi

registry=crates/frob-conformance/registry/known_answers.toml
digest() { shasum -a 256 "$registry" | awk '{print $1}'; }
before="$(digest)"
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
for target in ka_constructions_part2 known_answer_registry known_answers_printout coverage_table; do
    e2e_step "$target" "Check construction answers, schema and generated views"
    e2e_cmd --name "$target" -- "${suite[@]}" "$target" -- --test-threads=1 --nocapture --format=pretty
    if [[ $dry != 1 ]]; then
        e2e_assert_eq "$target exit" "$E2E_LAST_EXIT" 0
        [[ $E2E_LAST_EXIT == 0 ]] || exit 1
        ran="$(awk '/^test result: ok\. [1-9][0-9]* passed; 0 failed;/{n++}END{print n+0}' "$E2E_LAST_STDOUT")"
        e2e_assert_eq "$target completed" "$ran" 1
        [[ $ran == 1 ]] || exit 1
        if [[ $target == ka_constructions_part2 ]]; then chapter=$E2E_LAST_STDOUT; fi
    fi
done

# Use the loader's computed eligibility. The TOML projection below supplies
# selector arguments and echoes the original truth in the per-site log.
# Keep the complete selector list in this run's scratch. A large Bash
# here-string can block before the first read on hosts with small pipes.
rows="$E2E_WORK_DIR/ka2-selectors.tsv"
python3 -B -c '
import sys,tomllib
with open(sys.argv[1],"rb") as source:
    data=tomllib.load(source)["ka"]
for i in range(92,142):
    row,=[r for r in data if r["id"]==f"KA-{i:03}"]
    print(row["id"],row["tier"],",".join(row["sites"]),row["due"],row["owner"],
          ",".join(row["control"]["nc"]) or "-",row["truth"]["value"],sep="\t")
' "$registry" > "$rows"

# Read only complete records. The test harness can prefix the first line
# with a test name. Each new host must have exactly one observation even
# when the requested milestone precedes the row's due date.
chapter_hosts() {
    awk 'match($0,/KA2_HOST KA-[0-9][0-9][0-9] /) {
        id=substr($0,RSTART+9,6)
        value=substr($0,RSTART+RLENGTH)
        if (id !~ /^KA-(11[459]|12[012]|13[0-9]|14[01])$/ || ++seen[id]!=1 || !length(value)) exit 1
        print id, value
        n++
    } END {if (n!=16) exit 1}' "$1"
}

if [[ $dry != 1 ]]; then
    hosts="$(chapter_hosts "$chapter")"
    counts="$(awk -v k='KA2_COUNTS ' 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
    [[ $counts =~ ^[0-9]+\ [0-9]+\ [0-9]+$ ]] || exit 1
    read -r unset_tolerances unset_controls unseeded <<<"$counts"
    e2e_metric open-tolerances "$unset_tolerances" rows == 0 --gate "$gate"
    e2e_metric open-controls "$unset_controls" rows == 0 --gate "$gate"
    e2e_metric unseeded "$unseeded" rows --observe
    seed_rows="$(awk '/KA2_SEED KA-/{n++}END{print n+0}' "$chapter")"
    e2e_assert_eq "seeded chapter rows" "$seed_rows" 50
    [[ $seed_rows == 50 ]] || exit 1
    for plant in duplicate split-fixture to-set-eligible owner-missing printed-edit; do
        marker="KA2_REJECT $plant "
        file="$(awk -v k="$marker" 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
        e2e_assert_file "$plant scratch" "$file"
        [[ -s $file && $file == "$FROB_KA_SCRATCH/"* ]] || exit 1
        if e2e_plant "$plant"; then
            e2e_assert_eq "$plant at $file" rejected accepted --gate "$gate"
            exit 1
        fi
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate "$gate" --observed "$marker$file" --expected "$marker"
    done
fi

# The harness logs a failed assertion but an explicit skip forces exit 77.
# Stop on a mismatch before any outstanding obligation can mask it.
require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

verify_receipt() {
    local selector=$1 expected_tier=$2 path=$E2E_LAST_RECEIPT hash
    e2e_assert_file "$selector receipt" "$path"
    [[ -f $path ]] || exit 1
    hash="$(b3sum --no-names "$path")"
    require_equal "$selector receipt digest" "${path##*/}" "$hash.json"
    require_equal "$selector filter" "$(jq -er .filter "$path")" "$selector"
    require_equal "$selector tier" "$(jq -er .tier "$path")" "$expected_tier"
    require_equal "$selector seed" "$(jq -er .seed "$path")" "$E2E_SEED"
    require_equal "$selector exit" "$E2E_LAST_EXIT" "$(jq -er 'if any(.gates[]; .line=="fail") then 101 else 0 end' "$path")"
}

# An outstanding registry obligation may carry an observation. Its direct
# execution must pass and reproduce the entire observation, including
# precision, threshold, reduction and synthetic origin, exactly once.
# Unbound registry sites can be absent from a direct run. If reported
# they must still be declared, unique, and explicitly pending.
direct_matches() {
    jq -e --slurpfile reg "$1" '
        def witness: del(.outcome,.first_diff);
        [$reg[0].entries[] | [.id,.site]] as $declared |
        [$reg[0].entries[] | select(.measured!=null) | witness] as $required |
        .entries |
        type=="array" and
        ($required|length)>0 and
        (map(.id)|unique|length)==length and
        all(.[];
            [.id,.site] as $key | ($declared|index([$key]))!=null and
            (if .measured==null then .outcome=="skipped" or .outcome=="obligation"
             else .outcome=="pass" and .first_diff==null end)) and
        (map(select(.measured!=null) | witness) | sort_by(.id))==($required | sort_by(.id))' "$2"
}

# G1 owns the count only. The second half of KA-127 requires a G5
# binding and a passing digest comparison at every declared execution site.
replay_missing() {
    jq -er '
        ["host","referee","strict","lockstep","cuda","metal"] as $sites |
        .entries |
        select(type=="array" and (map(.site)|unique|length)==length and
            all(.[];
                .site as $s | ($sites|index($s))!=null and .id==("ka:KA-127@"+$s) and
                (if .measured==null then .outcome=="skipped" or .outcome=="obligation"
                 else .outcome=="pass" and .first_diff==null and
                     (.measured | type=="object" and
                      all(.name,.value,.unit,.threshold; type=="string") and .value!="")
                 end))) |
        ($sites - map(select(.outcome=="pass") | .site)) | join(",")' "$1"
}

replay() {
    e2e_step replay "KA-127 merged ballast pairs"
    # Run `-- --list` under frob_envelope_run outside e2e_cmd so frob-e2e lint
    # never flags tier-without-receipt when KA-127 is inspected at M2+.
    local g5_list="$E2E_WORK_DIR/g5_entries_list.txt"
    local g5_err="$E2E_WORK_DIR/g5_entries_list.err"
    local list_rc=0
    FROB_ENVELOPE_LOG_FILE="$E2E_WORK_DIR/g5_entries_list.envelope.ndjson" \
        frob_envelope_run --class E0 -- \
        "${suite[@]}" g5_determinism --features gauntlet-mutations -- --list \
        > "$g5_list" 2> "$g5_err" || list_rc=$?
    e2e_assert_eq "G5 list exit" "$list_rc" 0
    [[ $list_rc == 0 ]] || exit 1
    if ! grep -q '^ka:KA-127@.*: test$' "$g5_list"; then
        e2e_skip "KA-127 G5 unbound (N17a-25, BD-285)"
        replay_pending=1
        return
    fi
    e2e_tier g5_determinism KA-127 --mutations
    verify_receipt KA-127 G5
    local receipt=$E2E_LAST_RECEIPT missing_sites
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
    if ! missing_sites="$(replay_missing "$receipt")"; then
        e2e_assert_eq "KA-127 G5 replay sites in $receipt" invalid valid --ka KA-127
        exit 1
    fi
    if [[ -n $missing_sites ]]; then
        e2e_skip "KA-127 G5 replay incomplete at $missing_sites in $receipt"
        replay_pending=1
    fi
}

passed=0 pending=0 unbound=0 obligations=0 replay_pending=0 failed=0 skipped=0
pending_file="$E2E_WORK_DIR/pending.tsv"
while IFS=$'\t' read -r id tier sites due owner controls truth <&3; do
    case "$tier" in
        G0) target=g0_laws ;;
        G1) target=g1_known_answers ;;
        G3) target=g3_metamorphic ;;
        *) exit 2 ;;
    esac
    e2e_step "$id" "Select $tier $sites due $due for $owner"
    if [[ $dry == 1 ]]; then
        e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
        e2e_tier "$target" "$id" --mutations
        if [[ $id == KA-127 ]]; then e2e_tier g5_determinism "$id" --mutations; fi
        continue
    fi
    info="$(awk -v k="KA2_ROW $id " 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
    read -r declared listed when spec eligible tolerance <<<"$info"
    require_equal "$id selection" "$declared $listed $when $spec" "$tier $sites $due $owner" --ka "$id"
    [[ -n $tolerance && -n $truth && $eligible =~ ^eligible=(true|false)$ ]] || exit 1
    seed_info="$(awk -v k="KA2_SEED $id " 'index($0,k){print substr($0,index($0,k)+length(k))}' "$chapter")"
    [[ $seed_info =~ ^[^[:space:]]+\ [0-9]+\ [0-9]+\ [0-9]+$ ]] || exit 1
    read -r seed_owner present allocated runnable <<<"$seed_info"
    require_equal "$id control owner" "$seed_owner" "$owner" --ka "$id"
    declared_nc=()
    if [[ $controls != - ]]; then IFS=, read -ra declared_nc <<<"$controls"; fi
    require_equal "$id controls, in-memory allocation=$allocated runnable=$runnable" \
        "$present" "${#declared_nc[@]}" --ka "$id"
    (( allocated > 0 && present <= allocated && runnable <= allocated )) || exit 1
    if (( ${due#M} > ${FROB_MILESTONE#M} )); then
        pending=$((pending+1))
        printf '%s\t%s\t%s\n' "$due" "$owner" "$id" >> "$pending_file"
        e2e_assert_eq "$id $tier $sites $owner $eligible pending until $due" "$when" "$due" --ka "$id"
        continue
    fi

    # The registry selector also reports sites whose owners have no entry.
    # Direct execution below independently exercises measured carriers.
    e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
    verify_receipt "ka:$id" G1
    receipt=$E2E_LAST_RECEIPT
    IFS=, read -ra site_list <<<"$sites"
    require_equal "$id sites" "$(jq -er '.entries|length' "$receipt")" "${#site_list[@]}" --ka "$id"
    checks="$(jq -cr '[.controls[]|[.id,.outcome]]' "$receipt")"
    if [[ $eligible == eligible=true ]]; then
        missing="$(jq -r --arg ids "$controls" '
            [.controls[]|select(.outcome=="caught")|.id] as $caught |
            ($ids|split(",")) - $caught | length' "$receipt")"
        e2e_assert_eq "$id missing catches for $controls" "$missing" 0 --ka "$id"
        [[ $missing == 0 ]] || exit 1
    fi
    bound=0
    for site in "${site_list[@]}"; do
        entry="$(jq -ce --arg s "$site" '[.entries[]|select(.site==$s)]|select(length==1)|.[0]' "$receipt")"
        measured="$(jq -er '.measured.value // "none"' <<<"$entry")"
        outcome="$(jq -er .outcome <<<"$entry")"
        detail="$(jq -r '.first_diff // ""' <<<"$entry")"
        if [[ $measured != none ]]; then bound=1; fi
        require_equal "$id@$site $tier $owner $eligible $outcome $detail measured=$measured truth=$truth tolerance=$tolerance controls=$checks" \
            "$(jq -er .id <<<"$entry")" "ka:$id@$site" --ka "$id"
        case "$outcome" in
            pass) [[ $eligible == eligible=true && $measured != none ]] || exit 1 ;;
            obligation) [[ $eligible == eligible=false ]] || exit 1 ;;
            unbound|skipped) [[ $measured == none ]] || exit 1 ;;
            *) e2e_assert_eq "$id@$site $detail in $receipt" "$outcome" pass --ka "$id"; exit 1 ;;
        esac
    done
    if [[ $due =~ ^M[123]$ || $id == KA-096 ]]; then
        host="$(jq -er '[.entries[]|select(.site=="host" and .measured!=null)]|length' "$receipt")"
        require_equal "$id host witness in $receipt" "$host" 1 --ka "$id"
        expected="$(awk -v k="$id " 'index($0,k)==1 {print substr($0,length(k)+1)}' <<<"$hosts")"
        if [[ -n $expected ]]; then
            observed="$(jq -er '.entries[] | select(.site=="host" and .synthetic==true) | .measured.value' "$receipt")"
            require_equal "$id chapter vs registry" "$observed" "$expected" --ka "$id"
        fi
    fi
    if ((bound)); then
        e2e_tier "$target" "$id" --mutations
        verify_receipt "$id" "$tier"
        [[ $E2E_LAST_EXIT == 0 ]] || exit 1
        if ! direct_matches "$receipt" "$E2E_LAST_RECEIPT" >/dev/null; then
            e2e_assert_eq "$id direct vs registry $E2E_LAST_RECEIPT $receipt" mismatch match --ka "$id"
            exit 1
        fi
    fi
    if [[ $id == KA-127 ]]; then replay; fi
    state="$(jq -er '.counts.known_answers |
        if .due!=1 or .controls_missed>0 then "fail"
        elif .skipped_sites>0 then "skipped"
        elif .failed>0 then "fail"
        elif .unbound==1 then "unbound"
        elif .obligations==1 then "obligation"
        elif .passed==1 and .controls_caught>0 then "pass"
        else "fail" end' "$receipt")"
    if [[ $id == KA-127 && $state == pass && $replay_pending == 1 ]]; then state=unbound; fi
    case "$state" in
        pass) passed=$((passed+1)) ;;
        skipped) skipped=$((skipped+1)) ;;
        unbound) unbound=$((unbound+1)) ;;
        obligation) obligations=$((obligations+1)) ;;
        *) failed=$((failed+1)) ;;
    esac
    if [[ $state != pass && $state != fail ]]; then
        printf '%s\t%s\t%s\n' "$due" "$owner" "$id" >> "$pending_file"
    fi
done 3< "$rows"
if [[ $dry == 1 ]]; then exit 77; fi
e2e_step summary "KA-092 through KA-141"
after="$(digest)"
e2e_assert_digest_eq registry "$before" "$after"
[[ $before == "$after" ]] || exit 1
require_equal denominator "$((passed+unbound+skipped+failed+pending+obligations))" 50
e2e_metric rows-passed "$passed" rows --observe
e2e_metric rows-failed "$failed" rows == 0 --gate "$gate"
e2e_metric rows-future "$pending" rows --observe
e2e_metric rows-unbound "$unbound" rows --observe
e2e_metric rows-skipped "$skipped" rows --observe
e2e_metric obligations "$obligations" rows --observe
e2e_metric replay-pending "$replay_pending" rows --observe
if [[ -s $pending_file ]]; then
    for col in 1 2; do
        cut -f "$col" "$pending_file" | LC_ALL=C sort | uniq -c | while read -r count key; do
            e2e_metric "pending-$key" "$count" rows --observe
        done
    done
fi
if ((failed || unset_tolerances || unset_controls)); then exit 1; fi
if ((unseeded || unbound || skipped || obligations || replay_pending)); then
    e2e_skip "N10-KA2 passed=$passed future=$pending unbound=$unbound skipped=$skipped obligations=$obligations unseeded=$unseeded replay-pending=$replay_pending"
    exit 77
fi
