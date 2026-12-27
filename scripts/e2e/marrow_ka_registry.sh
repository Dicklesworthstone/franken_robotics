#!/usr/bin/env bash
# e2e: bead=N13-KA milestone=M1 labels=marrow,registry gates=GATE-GAUNT-02 seed=0 timeout_s=3300 needs=cpu plants=unset-tolerance-at-gate,tag-past-due,uncaught-control
set -euo pipefail
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$SCRIPT_DIR/lib.sh"
if [[ ${1:-} == --dry-run ]]; then
    export E2E_DRY_RUN=1
    shift
fi
e2e_init marrow_ka_registry N13-KA "$@"
cd "$E2E_REPO_ROOT" || exit 2
e2e_gate GATE-GAUNT-02
dry=${E2E_DRY_RUN:-0}
export FROB_TEST_SEED="$E2E_SEED" FROB_MILESTONE="${FROB_MILESTONE:-M1}"
through=$FROB_MILESTONE
[[ $through =~ ^M[0-8]$ ]] || exit 2
registry=crates/frob-conformance/registry
answers=$registry/known_answers.toml
alloc=$registry/allocations.toml

require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}
digest() { shasum -a 256 "$1" | awk '{print $1}'; }
check_receipt() {
    local path=$E2E_LAST_RECEIPT selector=$1 tier=$2
    e2e_assert_file "$selector receipt" "$path"
    [[ -f $path ]] || exit 1
    require_equal "$selector digest" "${path##*/}" "$(b3sum --no-names "$path").json"
    require_equal "$selector filter" "$(jq -er .filter "$path")" "$selector"
    require_equal "$selector tier" "$(jq -er .tier "$path")" "$tier"
    require_equal "$selector seed" "$(jq -er .seed "$path")" "$E2E_SEED"
}

# The direct runner may omit an unavailable site. Every measurement must
# agree in both directions, including precision, determinism and origin.
marrow_compare() {
    jq -e --slurpfile registry "$1" '
        def observations: [.entries[] | select(.measured!=null) | del(.outcome,.first_diff)] | sort_by(.id);
        $registry[0] as $reg |
        ($reg|observations) as $expected |
        ($expected|length)>0 and
        ((.entries|map(.id)|unique|length)==(.entries|length)) and
        all(.entries[]; . as $e |
            any($reg.entries[]; .id==$e.id and .site==$e.site) and
            (if .measured==null then .outcome=="skipped" or .outcome=="obligation"
             else .outcome=="pass" and .first_diff==null and
                (.measured.value|type=="string" and length>0) and
                (.measured.threshold|type=="string" and length>0) end)) and
        observations==$expected
    ' "$2"
}

if [[ $dry != 1 ]]; then
    CARGO_TARGET_DIR="$(frob_target_dir "frob-marrow-ka-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR CARGO_BUILD_JOBS=1 RCH_REQUIRE_REMOTE=1
    export FROB_KA_SCRATCH="$E2E_WORK_DIR/inputs" FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
    mkdir -p "$CARGO_TARGET_DIR"
    frob_disk_preflight "$CARGO_TARGET_DIR" 5
    before="$(digest "$answers")"
    blocks="$(digest "$alloc")"
fi

chapter=
suite=(cargo test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" -j 1 -p frob-conformance --test)
for test in ka_marrow known_answer_registry registry_allocations; do
    e2e_step "$test" "Run $test against the live registries"
    e2e_cmd --name "$test" -- "${suite[@]}" "$test" -- --test-threads=1 --nocapture --format=pretty
    if [[ $dry == 1 ]]; then continue; fi
    require_equal "$test exit" "$E2E_LAST_EXIT" 0
    case "$test" in
        ka_marrow)
            chapter=$E2E_LAST_STDOUT
            require_equal 'Marrow tests ran' "$(grep -c 'test result: ok. 11 passed; 0 failed' "$chapter")" 1
            for plant in unset-tolerance-at-gate tag-past-due uncaught-control; do
                evidence="$(awk -v p="KA_REJECT $plant " 'index($0,p){print substr($0,index($0,p))}' "$chapter")"
                require_equal "$plant observed once" "$(grep -c "KA_REJECT $plant " "$chapter")" 1
                if e2e_plant "$plant"; then
                    require_equal "rejected planted input $plant" "$evidence" accepted
                fi
                _e2e_emit_assert "$plant" negative-control pass --caught true --gate GATE-GAUNT-02 \
                    --observed "$evidence" --expected "KA_REJECT $plant"
            done ;;
        known_answer_registry)
            require_equal loader-ran "$(grep -c 'test row_roundtrip .*ok' "$E2E_LAST_STDOUT")" 1 ;;
        registry_allocations)
            require_equal allocator-ran "$(grep -c 'test first_blocks_exact .*ok' "$E2E_LAST_STDOUT")" 1 ;;
    esac
done
# A future row gets an empty selection at M1. Inspect it at its own due
# milestone, but never award current credit for a future measurement.
rows="$(python3 -B -c '
import sys,tomllib
with open(sys.argv[1],"rb") as f:
    rows = [r for r in tomllib.load(f)["ka"] if r["section"].startswith("§13.")]
seen = {}
if sys.argv[2]:
    with open(sys.argv[2]) as f:
        for line in f:
            marker = "KA_MARROW\t"
            if marker not in line: continue
            key,*fields = line.rstrip("\n").split(marker,1)[1].split("\t")
            if key in seen or len(fields)!=6: raise SystemExit("bad Marrow output "+key)
            seen[key] = fields
for r in rows:
    key = r["id"] or r["slug"]
    fields = seen.pop(key) if sys.argv[2] else [r["tier"]]
    if fields[0]!=r["tier"]: raise SystemExit("wrong tier "+key)
    print(key,r["due"],*fields,sep="\t")
if seen or len(rows)!=37: raise SystemExit("unexpected Marrow rows")
' "$answers" "${chapter:-}")"
require_equal 'distinct Marrow cases' "$(cut -f1 <<<"$rows" | sort -u | awk 'END{print NR}')" 37

passed=0 failed=0 unbound=0 not_run=0
while IFS=$'\t' read -r id due tier sites tolerance owner eligibility expected <&3; do
    [[ $due =~ ^M[0-8]$ ]] || exit 2
    FROB_MILESTONE=$through
    if (( ${due#M} > ${through#M} )); then FROB_MILESTONE=$due; fi
    case "$tier" in
        G0) target=g0_laws ;;
        G1) target=g1_known_answers ;;
        G2) target=g2_parity ;;
        G5) target=g5_determinism ;;
        *) printf 'Unknown tier for %s: %s\n' "$id" "$tier" >&2; exit 2 ;;
    esac
    e2e_step "$id" "Check $id and its $tier carriers at $FROB_MILESTONE, due $due"
    # G1 dispatches to the declared tier even for a site that has no
    # implementation. Bare filters cannot produce a receipt in that case.
    # Some controls are mutations of the code; a build without them reports those as missed.
    e2e_tier g1_known_answers "ka:$id" --mutations --expect-exit 0,101
    if [[ $dry == 1 ]]; then
        printf '[dry-run milestone] %s %s\n' "$id" "$FROB_MILESTONE"
        e2e_tier "$target" "$id"
        continue
    fi
    check_receipt "ka:$id" G1
    receipt=$E2E_LAST_RECEIPT
    registry_exit=$E2E_LAST_EXIT
    require_equal "$id single known answer" "$(jq -er .counts.known_answers.due "$receipt")" 1
    require_equal "$id missed controls" "$(jq -er .counts.known_answers.controls_missed "$receipt")" 0
    require_equal "$id registry controls" "$(jq -cr '
        [.controls[] | select(.gate=="GATE-GAUNT-02" and .outcome=="caught" and
          (.id=="NC-0544" or .id=="NC-0545")) | .id] | sort' "$receipt")" '["NC-0544","NC-0545"]'
    actual="$(jq -cer --arg key "$id" --arg sites "$sites" '
        .entries | sort_by(.site) |
        select(map(.site) == ($sites|split(",")|sort)) |
        select(all(.[]; .id == ("ka:" + $key + "@" + .site))) |
        map({site,outcome,measured,first_diff})' "$receipt")" || {
        require_equal "$id inconsistent site list in $receipt" "$(jq -c '[.entries[].id]' "$receipt")" "$sites"
        exit 1
    }
    state="$(jq -er --arg eligibility "$eligibility" '
        if any(.[]; (.outcome as $o | ["pass","unbound","obligation","skipped","conditional"] | index($o)==null) or
            (.outcome=="pass" and ($eligibility!="eligible" or .measured.value==null or .first_diff!=null)) or
            (.outcome=="obligation" and $eligibility=="eligible") or
            (.outcome!="pass" and .outcome!="obligation" and .measured!=null)) then "fail"
        elif any(.[]; .outcome=="unbound" or (.outcome=="obligation" and .measured==null)) then "unbound"
        elif any(.[]; .outcome=="obligation" or .outcome=="skipped" or .outcome=="conditional") then "not-run"
        elif all(.[]; .outcome=="pass") then "pass" else "fail" end' <<<"$actual")"
    if [[ $state == pass ]] && grep -Fq "KA_PENDING $id " "$chapter"; then state=unbound; fi
    if [[ $registry_exit != 0 && $state != unbound ]]; then state=fail; fi
    if [[ $state == pass && $FROB_MILESTONE != "$through" ]]; then state=not-run; fi
    if jq -e 'any(.[]; .measured!=null)' <<<"$actual" >/dev/null; then
        e2e_tier "$target" "$id"
        check_receipt "$id" "$tier"
        require_equal "$id direct exit" "$E2E_LAST_EXIT" 0
        if ! marrow_compare "$receipt" "$E2E_LAST_RECEIPT" >/dev/null; then
            e2e_assert_eq "$id changed direct measurements" "$(jq -c .entries "$E2E_LAST_RECEIPT")" "$(jq -c .entries "$receipt")"
            exit 1
        fi
    fi
    details="$id $tier $owner $eligibility sites=$sites tolerance=$tolerance status=$state due=$due queried=$FROB_MILESTONE"
    case "$state" in
        pass) passed=$((passed+1)); verdict=pass ;;
        fail) failed=$((failed+1)); verdict=fail ;;
        unbound) unbound=$((unbound+1)); verdict=skip ;;
        not-run) not_run=$((not_run+1)); verdict=skip ;;
    esac
    _e2e_emit_assert "$details" check "$verdict" --ka "$id" --observed "$actual" \
        --expected "$expected" --reason "$state receipt=$receipt scratch=$FROB_KA_SCRATCH"
done 3<<<"$rows"
FROB_MILESTONE=$through
if [[ $dry == 1 ]]; then exit 77; fi
e2e_step totals "Marrow rows passed=$passed failed=$failed unbound=$unbound not-run=$not_run"
e2e_assert_digest_eq known_answers.toml "$before" "$(digest "$answers")"
e2e_assert_digest_eq allocations.toml "$blocks" "$(digest "$alloc")"
require_equal denominator "$((passed+failed+unbound+not_run))" 37
e2e_metric rows-passed "$passed" rows --observe
e2e_metric rows-failed "$failed" rows == 0
e2e_metric rows-unbound "$unbound" rows --observe
e2e_metric rows-not-run "$not_run" rows --observe
if ((failed)); then exit 1; fi
if ((passed != 37)); then
    e2e_skip "Marrow passed=$passed failed=$failed unbound=$unbound not-run=$not_run"
    exit 77
fi
