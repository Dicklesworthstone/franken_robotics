#!/usr/bin/env bash
# e2e: bead=N36-20 milestone=M0 labels=m0,perf,compute seed=823 timeout_s=600 needs=cpu
# Use the RCH-built frob-launch (--features launch), frob (--features referee)
# and frob-e2e. All receipts stay in this invocation's own scratch state.
set -euo pipefail
root="$(cd "$(dirname "${BASH_SOURCE[0]}")/../.." && pwd -P)"
source "$root/scripts/e2e/lib.sh"
export FROB_BIN="${FROB_BIN:-$root/target/debug/frob}"
export FROB_LAUNCH="${FROB_LAUNCH:-$root/target/debug/frob-launch}"
export FROB_E2E_TOOL="${FROB_E2E_TOOL:-$root/target/debug/frob-e2e}"
for tool in "$FROB_BIN" "$FROB_LAUNCH" "$FROB_E2E_TOOL"; do
    [[ "$tool" = /* && -x "$tool" ]] || { echo "missing absolute RCH-built tool $tool" >&2; exit 2; }
done
[[ "${E2E_DRY_RUN:-0}" = 0 ]] || exit 77
# Keep the before and after readings on this invocation's own ledger,
# even when the operator normally routes CLI calls to a running daemon.
unset FROB_STORE FROB_ENVELOPE_TOKEN FROB_REGISTRIES_ROOT FROB_DISPATCH FROB_SOCKET FROB_SESSION
frob_disk_preflight "${E2E_SCRATCH_ROOT:-$root/target}" 2
e2e_init perf_envelope_meter N36-20 "$@"
gate=gate:GATE-SPARK-21
other=gate:GATE-SPARK-20
never="$E2E_WORK_DIR/forbidden"
trace="$E2E_ARTIFACTS_DIR/occupancy.ndjson"
record_sha="$("$FROB_E2E_TOOL" cmp sha256 "$root/registries/compute_envelope.toml")"
scratch_sha=""

doctor() {
    e2e_cmd --name "$1" -- "$FROB_BIN" doctor --section envelope_class --json
    cat "$E2E_LAST_STDERR" >&2
    e2e_assert_eq "$1.exit" "$E2E_LAST_EXIT" 0
    snapshot="$(jq -ce '.result.envelope_class.meter |
        select((.worlds_stepped|type)=="number" and (.totals|type)=="object")' "$E2E_LAST_STDOUT")"
}

# Capture the exact output of the incumbent, any child envelopes, independent
# world and meter counters, and both registry identities in one replayable line.
observe() {
    local name="$1" expected="$2" charged="$3" steps="$4" refusal="-" before rc seq err
    shift 4
    if [[ "${1:-}" == --expect-refusal ]]; then
        refusal="$2"
        shift 2
    fi
    doctor "$name.before"
    before="$snapshot"
    if [[ "$refusal" != - ]]; then
        e2e_expect_refusal "$refusal" "$expected" -- "$@"
    else
        e2e_cmd --name "$name" --expect-exit "$expected" -- "$@"
    fi
    rc="$E2E_LAST_EXIT"
    reply="$E2E_LAST_STDOUT"
    err="$E2E_LAST_STDERR"
    seq="$E2E_LAST_CMD_SEQ"
    cat "$err" >&2
    doctor "$name.after"
    # A failed assertion must point to the arm, not the post-run doctor.
    E2E_LAST_CMD_SEQ="$seq"
    E2E_LAST_STDOUT="$reply"
    E2E_LAST_STDERR="$err"
    e2e_assert_eq "$name.exit" "$rc" "$expected"
    local line
    line="$(jq -cn --arg name "$name" --argjson rc "$rc" --argjson before "$before" \
        --argjson after "$snapshot" --slurpfile out "$reply" --arg step "$E2E_CURRENT_STEP" \
        --arg script "$E2E_SCRIPT" --arg seed "$E2E_SEED" --argjson seq "$seq" \
        --slurpfile events "$E2E_LOG_FILE" --arg embedded "$record_sha" --arg scratch "$scratch_sha" --args '
        def flag($key): $ARGS.positional | index($key) as $i | if $i==null then null else .[$i+1] end;
        ($events|map(select(.event=="cmd" and .seq==$seq))|first // error("missing command")) as $cmd |
        ($out|map(select(has("verb") and has("exit")))|last) as $verb |
        ($out|map(select(.schema=="frob.envelope_meter/1"))|last) as $launch |
        ($launch // $verb.delta.envelope_meter) as $row |
        ($verb.delta.compute // $row) as $compute |
        (if flag("--registries-root") then "override" else "embedded" end) as $origin |
        ([$verb.refusal.observed // "" | capture(" needed=(?<class>E[0-3]|above every class)$").class]|first) as $estimate |
        ([$verb.refusal.required // "" | capture("^(?<class>E[0-3]) ").class]|first) as $limit |
        {ts:$cmd.ts,script:$script,bead:"N36-20",step:$step,event:$name,
         seed:$seed,seq:$seq,argv:$cmd.argv,cmdline:$cmd.cmdline,exit:$rc,wall_ms:$cmd.wall_ms,evidence:$verb.evidence,
         scope:($compute.scope // flag("--scope") // flag("--envelope-scope")),
         source:($compute.scope_source // (if flag("--scope") then "launcher" else "citation" end)),
         demand:($compute.run_demand // $compute.demand // $verb.refusal.observed),
         registry_root:($compute.registry_root // $origin),registry_digest:$compute.registry_digest,
         registry_file_sha256:(if $origin=="override" then $scratch else $embedded end),
         class:($compute.class // (if $verb.delta.scratch_verdict=="admitted" then $estimate else $limit end)),
         class_of_record:($compute.class_of_record // (if $origin=="embedded" or $verb.delta.scratch_verdict then $limit else null end)),
         needed:($compute.needed_class // $estimate),first_difference:$verb.refusal.pointer,
         scratch_verdict:$verb.delta.scratch_verdict,refusal:$verb.refusal,
         meter:$row,before:$before,after:$after}' -- "$@")"
    printf '%s\n' "$line" >> "$trace"
    local accounting worlds
    accounting="$(jq -r --arg scope "$charged" '
        if $scope == "-" then .meter==null and .before.totals==.after.totals
        else
            .meter.scope==$scope and (.meter.started | endswith("Z")) and
            (.meter.token|length)>0 and .meter.wall_us>0 and
            .meter.device_us==(.meter.wall_us*(.meter.devices|length)) and
            .meter.before_device_us==(.before.totals[$scope].device_us // 0) and
            .meter.after_device_us==(.meter.before_device_us+.meter.device_us) and
            .after.totals[$scope].device_us==.meter.after_device_us and
            .after.totals[$scope].rows==((.before.totals[$scope].rows // 0)+1) and
            (.before.totals|del(.[$scope]))==(.after.totals|del(.[$scope]))
        end' <<< "$line")"
    e2e_assert_eq "$name.exact_meter" "$accounting" true
    worlds="$(jq -r '.after.worlds_stepped-.before.worlds_stepped' <<< "$line")"
    if [[ "$steps" = yes ]]; then
        e2e_assert_num "$name.worlds_stepped" "$worlds" '>' 0 steps
    else
        e2e_assert_eq "$name.worlds_stepped" "$worlds" 0
    fi
    e2e_assert_eq "$name.refused_process_started" "$(test -e "$never" && echo yes || echo no)" no
}
assert_output() {
    local value
    value="$(jq -sr --arg gate "$gate" --arg other "$other" "$2" "$reply")"
    e2e_assert_eq "$1" "$value" true
}
deny() {
    observe "$1" 4 - no --expect-refusal FROB-REF-761 "${@:2}" -- touch "$never"
    assert_output "$1.code" 'length==1 and .[0].refusal.code=="FROB-REF-761"'
}

e2e_step out_of_process "Meter a completed, refused and timed-out incumbent command"
launch=("$FROB_LAUNCH" --cores 2 --mem-gib 1 --json)
observe sleep 0 "$gate" no "${launch[@]}" --scope "$gate" --devices 1 --wall-s 60 -- sleep 2
assert_output sleep.occupancy 'length==1 and .[0].outcome=="completed" and
    .[0].device_seconds>=2 and .[0].device_seconds<=3 and .[0].class=="E0" and
    .[0].registry_root=="embedded" and .[0].peak_memory_bytes>0'
deny two_devices "${launch[@]}" --scope "$gate" --devices 2 --wall-s 60
assert_output two_devices.limits '.[0].refusal | .pointer=="devices" and
    (.observed|contains("needed=E1")) and (.repairs|length)==4 and
    (.repairs[0].action|startswith("Use a smaller")) and
    (.repairs[1].action|startswith("Split the work")) and
    (.repairs[2].action|startswith("Request owner approval")) and
    (.repairs[3].action|startswith("Take the registered"))'
observe timeout 124 "$gate" no "${launch[@]}" --scope "$gate" --devices 1 --wall-s 1 -- sleep 5
assert_output timeout.accounted '.[0].outcome=="timed-out" and .[0].device_seconds<2'

e2e_step scoped "Override changes the decision while the embedded ceiling still prevents execution"
scratch="$(e2e_fixture envelope-guard --copy)"
scratch_sha="$("$FROB_E2E_TOOL" cmp sha256 "$scratch/compute_envelope.toml")"
scoped=("${launch[@]}" --registries-root "$scratch" --devices 2)
deny scratch_held "${scoped[@]}" --scope "$gate" --wall-s 60
assert_output scratch_held.verdict '.[0].delta.scratch_verdict=="admitted"'
preloaded="$E2E_WORK_DIR/synthetic-history"
e2e_cmd --name preload -- "$FROB_LAUNCH" --synthetic-preload "$preloaded"
cat "$E2E_LAST_STDERR" >&2
e2e_assert_eq preload.exit "$E2E_LAST_EXIT" 0
export FROB_STATE="$preloaded"
doctor preload.reopen
e2e_assert_eq preload.device_us "$(jq -r --arg s "$gate" '.totals[$s].device_us' <<< "$snapshot")" 41400000000
deny remaining_fits "${scoped[@]}" --scope "$gate" --wall-s 720
assert_output remaining_fits.verdict '.[0].delta.scratch_verdict=="admitted"'
deny remaining_too_large "${scoped[@]}" --scope "$gate" --wall-s 1800
assert_output remaining_too_large.verdict '.[0] | .delta.scratch_verdict==null and
    .refusal.pointer=="device_hours" and (.refusal.required|contains("remaining_device_hours=0.5"))'
for scope in "$other" adhoc; do
    deny "wrong_${scope#*:}" "${scoped[@]}" --scope "$scope" --wall-s 60
    assert_output "wrong_${scope#*:}.verdict" '.[0] | .delta.scratch_verdict==null and
        .refusal.pointer=="devices" and (.refusal.required|startswith("E0"))'
done
e2e_skip "scratch_approval_holds_m1 requires the M1 queued job ledger. M0 refused every held job before execution."

e2e_step verbs "Direct G1 referee runs choose their own or an explicitly cited scope"
export FROB_STATE="$E2E_WORK_DIR/referee"
mkdir "$FROB_STATE"
sim=("$FROB_BIN" --registries-root "$scratch" sim run g1 --tier referee --seconds 2 --json)
observe direct 0 adhoc yes "${sim[@]}" --key em-direct
assert_output direct.scope 'last | .ok and .delta.compute.scope_source=="adhoc" and
    .delta.compute.scope=="adhoc" and .delta.compute.registry_root=="override"'
observe cited 0 "$gate" yes "${sim[@]}" --envelope-scope "$gate" --key em-cited
assert_output cited.scope 'last | .ok and .delta.compute.scope_source=="citation" and
    .delta.compute.scope==$gate and .delta.compute.class=="E1" and
    .delta.compute.class_of_record=="E0" and .delta.compute.needed_class=="E0"'
observe invalid 3 - no --expect-refusal FROB-REF-802 "${sim[@]}" --envelope-scope adhoc --key em-cite-adhoc
assert_output invalid.scope 'last | .refusal.code=="FROB-REF-802" and .refusal.pointer=="/envelope_scope"'

e2e_step token "One parent charge includes child work and any rejected child"
outer=("$FROB_LAUNCH" --scope "$gate" --devices 1 --mem-gib 16 --wall-s 600 --json)
child=("$FROB_BIN" sim run g1 --tier referee --seconds 2 --json)
observe token 0 "$gate" yes "${outer[@]}" --cores 8 -- "${child[@]}" --key em-token
adopted='.[-2] as $child | last as $receipt |
    $child.ok and $child.delta.compute.scope_source=="token" and $child.delta.compute.scope==$gate and
    $child.delta.compute.token==$receipt.token and $child.delta.envelope_meter==null and
    $receipt.outcome=="completed"'
assert_output token.adopted "$adopted"
cores="$(jq -es '.[-2].delta.compute.run_demand.cores' "$reply")"
token="$(jq -ers 'last.token' "$reply")"
e2e_assert_num token.demand_cores "$cores" '>' 1 cores
observe small 4 "$gate" no "${outer[@]}" --cores "$((cores-1))" -- "${child[@]}" --key em-token-small
assert_output small.limit '.[-2].refusal.code=="FROB-REF-761" and .[-2].refusal.pointer=="cores" and
    .[-1].outcome=="failed"'
observe contra 4 "$gate" no "${outer[@]}" --cores 8 -- "${child[@]}" \
    --envelope-scope "$other" --key em-token-contra
assert_output contra.scope '.[-2].refusal as $r | $r.code=="FROB-REF-761" and $r.pointer=="/envelope_scope" and
    $r.observed==$other and $r.required==$gate and ($r.repairs|length)==2 and
    ($r.repairs[0].action|startswith("Drop the")) and ($r.repairs[1].action|startswith("Run under")) and
    .[-1].outcome=="failed"'
observe same 0 "$gate" yes "${outer[@]}" --cores 8 -- "${child[@]}" --envelope-scope "$gate" --key em-token-same
assert_output same.adopted "$adopted"
for source in settled unknown; do
    if [[ "$source" = settled ]]; then old="$token"; else old=unknown; fi
    observe "$source" 0 adhoc yes env FROB_ENVELOPE_TOKEN="$old" "${child[@]}" --key "em-$source"
    assert_output "$source.warning" 'last | .delta.compute.scope=="adhoc" and
        any(.warnings[]; .code=="envelope-token" and .message=="invalid")'
done
e2e_assert_eq observed_arms "$(wc -l < "$trace" | tr -d ' ')" 17
echo "Per-command observations in $trace"
