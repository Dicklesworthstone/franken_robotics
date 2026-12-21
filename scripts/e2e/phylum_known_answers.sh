#!/usr/bin/env bash
# e2e: bead=N17-KA milestone=M1 labels=phylum,registry gates=GATE-GAUNT-02 seed=17 timeout_s=3300 needs=cpu plants=reused-id,missing-derivation,rounded-as-defect
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
cd "$E2E_REPO_ROOT" || exit 2
registry="$E2E_REPO_ROOT/crates/frob-conformance/registry/known_answers.toml"
if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
    printf '%s\n' 'cargo test -p frob-conformance --test registry_check -- phylum' \
        'scratch controls: reused-id missing-derivation rounded-as-defect'
    python3 -B - "$registry" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as stream:
    rows = tomllib.load(stream)["ka"]
targets = dict(G0="g0_laws", G1="g1_known_answers", G3="g3_metamorphic", G5="g5_determinism")
for n in range(365, 387):
    r, = (row for row in rows if row["id"] == f"KA-{n}")
    print("cargo test -p frob-conformance --test", targets[r["tier"]], "--", r["id"])
PY
    exit 77
fi
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0 CARGO_PROFILE_TEST_DEBUG=0
e2e_init phylum_known_answers N17-KA "$@"
e2e_gate GATE-GAUNT-02
CARGO_TARGET_DIR="$(frob_target_dir "phylum-ka-$E2E_RUN_ID")"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR" FROB_TEST_SEED="$E2E_SEED"
export FROB_GAUNTLET_RECEIPTS_DIR="$E2E_WORK_DIR/receipts"
mkdir -p "$CARGO_TARGET_DIR"
frob_disk_preflight "$CARGO_TARGET_DIR" 16
digest() { shasum -a 256 "$registry" | awk '{print $1}'; }
before="$(digest)"
require_equal() {
    e2e_assert_eq "$@"
    [[ $2 == "$3" ]] || exit 1
}

# Normalize only libtest's prefixes, durations and ordering. The observations
# themselves must agree byte for byte across profiles and repetitions.
for run in debug-1 debug-2 release; do
    e2e_step "$run" "registry sha256=$before"
    export FROB_KA_SCRATCH="$E2E_WORK_DIR/$run"
    args=(test --manifest-path "$E2E_REPO_ROOT/Cargo.toml" --offline -j 1 -p frob-conformance)
    if [[ $run == release ]]; then args+=(--release); fi
    e2e_cmd --name "$run" -- cargo "${args[@]}" --test registry_check -- phylum --test-threads=1 --nocapture --format=pretty
    require_equal "$run exit (see $FROB_KA_SCRATCH)" "$E2E_LAST_EXIT" 0
    require_equal "$run libtest" "$(awk '/^test result: ok\. [1-9][0-9]* passed; 0 failed;/{n++} END{print n+0}' "$E2E_LAST_STDOUT")" 1
    report="$E2E_WORK_DIR/$run.txt"
    awk 'match($0,/PHYLUM[ _]/){print substr($0,RSTART)}' "$E2E_LAST_STDOUT" | LC_ALL=C sort > "$report"
    require_equal "$run row count" "$(grep -c '^PHYLUM_ROW ' "$report")" 22
    if [[ $run == debug-1 ]]; then
        first="$report"
    else
        e2e_assert_digest_eq "D0 $run" "$(b3sum --no-names "$first")" "$(b3sum --no-names "$report")"
        diff -u "$first" "$report"
    fi
    for plant in reused-id missing-derivation rounded-as-defect; do
        file="$FROB_KA_SCRATCH/$plant.toml"
        e2e_assert_file "$plant scratch" "$file"
        [[ -s $file ]] || exit 1
        caught="$(grep "^PHYLUM_REJECT $plant " "$report")"
        if e2e_plant "$plant"; then
            e2e_assert_eq "$plant at $file" accepted rejected --gate GATE-GAUNT-02
            exit 1
        fi
        _e2e_emit_assert "$plant" negative-control pass --caught true --gate GATE-GAUNT-02 --observed "$caught at $file" --expected rejected
    done
done

unbound=0 pending=0 passed=0
grep '^PHYLUM_ROW ' "$first" > "$E2E_WORK_DIR/rows"
while read -r marker id tier sites eligibility derivation due carriers <&3; do
    [[ $marker == PHYLUM_ROW ]] || continue
    case $tier in
        G0) target=g0_laws ;;
        G1) target=g1_known_answers ;;
        G3) target=g3_metamorphic ;;
        G5) target=g5_determinism ;;
        *) exit 2 ;;
    esac
    e2e_step "$id" "$tier $sites $eligibility due=$due carriers=$carriers $derivation sha256=$before"
    observations="$(grep "^PHYLUM $id " "$first")"
    [[ -n $observations ]] || exit 1
    e2e_tier "$target" "$id" --expect-exit 0,101
    receipt="$E2E_LAST_RECEIPT"
    e2e_assert_file "$id receipt" "$receipt"
    require_equal "$id digest" "${receipt##*/}" "$(b3sum --no-names "$receipt").json"
    require_equal "$id selection" "$(jq -er '[.tier,.filter,.seed]|join(" ")' "$receipt")" "$tier $id $E2E_SEED"
    require_equal "$id sites" "$(jq -er '[.entries[].site]|sort|join(",")' "$receipt")" "$(printf '%s\n' "$sites" | tr , '\n' | LC_ALL=C sort | paste -sd , -)"
    IFS=, read -ra declared <<< "$sites"
    state=pass
    for site in "${declared[@]}"; do
        entry="$(jq -ce --arg s "$site" '.entries[]|select(.site==$s)' "$receipt")"
        outcome="$(jq -er .outcome <<< "$entry")"
        detail="$(jq -r '.first_diff // ""' <<< "$entry")"
        require_equal "$id@$site $outcome $detail $observations" "$(jq -er .id <<< "$entry")" "ka:$id@$site" --ka "$id"
        case $outcome in
            obligation|unbound|skipped)
                jq -e '.measured==null' <<< "$entry" >/dev/null
                if [[ $outcome == unbound || $detail == unbound:* ]]; then state=unbound
                elif [[ $state != unbound ]]; then state=pending; fi ;;
            pass)
                jq -e '.measured!=null and .synthetic==false' <<< "$entry" >/dev/null
                if [[ $eligibility != eligible && $state == pass ]]; then state=pending; fi ;;
            *) e2e_assert_eq "$id@$site $detail in $receipt" "$outcome" pass --ka "$id"; exit 1 ;;
        esac
    done
    jq -e 'all(.gates[];.line!="fail")' "$receipt" >/dev/null
    case $state in
        unbound) unbound=$((unbound+1)) ;;
        pending) require_equal "$id exit" "$E2E_LAST_EXIT" 0; pending=$((pending+1)) ;;
        pass) require_equal "$id exit" "$E2E_LAST_EXIT" 0; passed=$((passed+1)) ;;
    esac
done 3< "$E2E_WORK_DIR/rows"
e2e_step summary "KA-365 to KA-386"
require_equal "registry sha256" "$(digest)" "$before"
require_equal "rows selected" "$((passed+unbound+pending))" 22
e2e_metric unbound "$unbound" rows --observe
e2e_metric pending "$pending" rows --observe
if ((unbound+pending)); then
    e2e_skip "N17-KA passed=$passed unbound=$unbound pending=$pending"
    exit 77
fi
