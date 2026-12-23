#!/usr/bin/env bash
# e2e: bead=BD-380 milestone=M5 labels=m5,suite,lemma,frontier,gate gates=INT-FLN-01,INT-FLN-02 seed=0 timeout_s=3540 needs=cpu
# Run on x86-64 Linux with a clean stack receipt and an independent FROB_SESSION.
set -euo pipefail
here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
cd "$E2E_REPO_ROOT" || exit 1

if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
    printf '%s\n' 'lean/tools/pins.sh' \
        'rch exec --base <FD-FLN> --clean-overlay --no-overlay -- cargo build --locked --release -j 1 -p fln-cli --bin fln' \
        'rch exec --job -- python3 -B lean/tools/admission.py compile <closures> <pins>' \
        'INT-FLN-01 trivial, empty environment, byte-flipped payload' \
        'INT-FLN-02 gear, sorry, axiom, native_decide, kernel type mismatch, environment-mismatch' \
        'rch exec --job -- python3 -B tools/admission.py peer <output> <host> <binary-hash>' \
        'cargo test -p frob-conformance --test g1_known_answers --features gauntlet-mutations --no-run' \
        'FROB_TEST_SEED=0 g1_known_answers INT-FLN-01, INT-FLN-02' \
        'admission record --gate <gate> --harness-receipt <hash>' \
        'lean_capsule_records --include-ignored'
    exit 77
fi
if [[ $(uname -sm) != "Linux x86_64" ]]; then
    printf 'BD-380 needs x86_64-unknown-linux-gnu for semantic verification\n' >&2
    exit 77
fi

# Both tier receipts and the independent admission writer must name the same
# recorder. Fail before sending expensive work to the fleet on an ineligible run.
: "${FROB_SESSION:?independent recorder required}" "${FROB_IMPLEMENTED_BY:?implementer attribution required}"
export FROB_SESSION_ID="$FROB_SESSION"
if [[ -n ${FROB_STACK_DEV:-} || -n ${FROB_PLANTED:-} ]]; then
    printf 'A development stack or planted defect cannot supply an admission receipt\n' >&2
    exit 1
fi
python3 -B - <<'PY'
import os, sys
session = os.environ["FROB_SESSION"].strip()
implementers = os.environ["FROB_IMPLEMENTED_BY"].strip()
if not session or not implementers or session in {name.strip() for name in implementers.split(",")}:
    sys.exit("BD-380 requires an independent recorder")
PY

export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=1 CARGO_INCREMENTAL=0
export RCH_BUILD_SLOTS=1 RCH_TEST_SLOTS=1 RCH_CHECK_SLOTS=1 LEAN_NUM_THREADS=1
unset RCH_DAEMON_RESPONSE_TIMEOUT_SECS
export RCH_DAEMON_WAIT_RESPONSE_TIMEOUT_SECS=360
if [[ ${FROB_LEAN_ENVELOPED:-0} != 1 ]]; then
    frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 20
    frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 16
    frob_disk_preflight "$E2E_REPO_ROOT" 10
    frob_envelope_run --class E0 --cores 1 --mem-gib 15 --wall-s 3540 -- \
        systemd-run --user --scope --quiet -p CPUQuota=100% -p MemoryMax=14G -p MemorySwapMax=0 \
        timeout 3520 env FROB_LEAN_ENVELOPED=1 bash "$here/lean_admission.sh" "$@"
    exit $?
fi

e2e_init lean_admission BD-380 "$@"
lean_dir="$E2E_REPO_ROOT/lean"
e2e_gate INT-FLN-01
e2e_gate INT-FLN-02
e2e_step INT-FLN-01/pins "Read the suite at the stack revision"
e2e_assert_eq seed "$E2E_SEED" 0
[[ $E2E_SEED == 0 ]] || exit 1
run="$E2E_REPO_ROOT/target/lean/admission/$E2E_RUN_ID"
mkdir -p "$run/receipts"
export FROB_LEAN_ADMISSION="$run" FROB_GAUNTLET_RECEIPTS_DIR="$run/receipts"
export FROB_TEST_SEED=0 FROB_MILESTONE=M5 FROB_REGISTRY_ROOT="$E2E_REPO_ROOT"
export FROB_CONFORMANCE_ROOT="$E2E_REPO_ROOT"
scratch="$(frob_scratch_dir "frob-lean-$E2E_RUN_ID")"
mkdir -p "$scratch"
CARGO_TARGET_DIR="$(frob_target_dir "frob-lean-$E2E_RUN_ID")"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
mkdir -p "$CARGO_TARGET_DIR"

checked() {
    local name="$1"
    shift
    e2e_cmd --name "$name" -- "$@"
    e2e_assert_eq "$name exit" "$E2E_LAST_EXIT" 0
    if [[ $E2E_LAST_EXIT != 0 ]]; then
        printf 'Failed %s. Sources in lean/Frob/Admission, artifacts in %s. See %s and %s\n' \
            "$name" "$run" "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" >&2
        exit 1
    fi
}

# e2e_init moves into a fresh scratch directory. Only build children need the
# workspace as their working directory, to pick up the Cargo and rch config.
checked_build() {
    local name="$1"
    shift
    # shellcheck disable=SC2016
    checked "$name" bash -c 'cd "$1" || exit 1
        shift
        exec "$@"
    ' build "$E2E_REPO_ROOT" "$@"
}

checked pins "$lean_dir/tools/pins.sh"
cp "$E2E_LAST_STDOUT" "$run/pins.json"
commit="$(git --no-optional-locks -C "$E2E_REPO_ROOT" rev-parse HEAD)"
stack="sr:$(cat "$E2E_REPO_ROOT/receipts/HEAD")"
revision="$(e2e_get /franken_lean)"
lean_pin="$(e2e_get /lean)"
mathlib="$(e2e_get /mathlib)"
sibling="$E2E_REPO_ROOT/../franken_lean"
asup="$(git -C "$sibling" show "$revision:SUITE.lock" |
    awk '$1 == "suite" && $2 == "asupersync" {sub(/^commit=/, "", $3); print $3}')"
[[ $revision =~ ^[0-9a-f]{40}$ && $asup =~ ^[0-9a-f]{40}$ ]] || exit 1

e2e_step INT-FLN-01/checker "Build fln at $revision"
# The child shell changes to the sibling before invoking rch.
# shellcheck disable=SC2016
checked build-fln bash -c '
    cd "$1" || exit 1
    exec rch exec --require-remote --base "$2" --clean-overlay --no-overlay \
        --dependency-base "../asupersync=$3" -- cargo build --locked --release -j 1 -p fln-cli --bin fln
' build-fln "$sibling" "$revision" "$asup"
cp "$CARGO_TARGET_DIR/release/fln" "$run/fln"
binary="$(sha256sum "$run/fln" | cut -d" " -f1)"
checked checker-identity "$run/fln" identity --json
e2e_assert_json corpus /corpus/commit "$mathlib"
e2e_assert_json reference /reference/commit "$(e2e_get --file "$run/pins.json" /lean_commit)"

e2e_step INT-FLN-01/compile "Compile $lean_pin with Mathlib $mathlib"
output="lean-closures-$E2E_RUN_ID"
compile_worker=()
if [[ -n ${FROB_LEAN_COMPILE_WORKER:-} ]]; then
    compile_worker=(--worker "$FROB_LEAN_COMPILE_WORKER")
fi
# The PATH and free-space check belong to the Linux worker.
# shellcheck disable=SC2016
checked_build compile rch exec --job --require-remote --fresh-result-dirs \
    --result-dir "$output" --result-dest "$scratch" "${compile_worker[@]}" -- \
    systemd-run --user --scope --quiet -p CPUQuota=100% -p MemoryMax=13G -p MemorySwapMax=0 \
    timeout 1800 bash -c '
        set -euo pipefail
        export PATH="$HOME/.elan/bin:$PATH"
        test "$(df -Pk . | tail -1 | tr -s " " | cut -d" " -f4)" -ge 20000000
        exec python3 -B lean/tools/admission.py compile "$1" "$2"
    ' lean-compile "$output" "$(cat "$run/pins.json")"
mkdir "$run/compiler"
cp -R "$scratch/$output/commands" "$scratch/$output/compiler.json" "$run/compiler/"

# The caller owns the capsules and Git objects. Rch transfers --no-run
# executables back so the tier and the N33a-07 writer can read them here.
e2e_step INT-FLN-01/harness "Build the two Linux test drivers and the admission writer"
# Build the binary explicitly. Some offload shims cannot classify Cargo aliases.
checked_build build-xtask cargo build --locked -j 1 -p xtask --bin xtask
checked check-deps "$CARGO_TARGET_DIR/debug/xtask" check-deps --root "$E2E_REPO_ROOT"
checked_build build-tier cargo test --locked -j 1 -p frob-conformance --features gauntlet-mutations \
    --test g1_known_answers --test lean_capsule_records --no-run
checked_build build-writer cargo build --locked -j 1 -p frob-conformance --example admission
test_binary() {
    local match file=""
    for match in "$CARGO_TARGET_DIR/debug/deps/$1"-*; do
        [[ -f $match && -x $match && $match =~ -[0-9a-f]+$ ]] || continue
        [[ -z $file ]] || { printf 'Ambiguous binary %s\n' "$1" >&2; return 1; }
        file="$match"
    done
    [[ -n $file ]] || { printf 'Missing binary %s\n' "$1" >&2; return 1; }
    printf '%s\n' "$file"
}
tier="$(test_binary g1_known_answers)"
reader="$(test_binary lean_capsule_records)"

rejection() {
    local form="$1" id="$2" expected="$3" observed
    e2e_step "$gate/$form" "Check $id rejection"
    observed="$(e2e_get "/controls/$form")"
    local tags=(--gate "$gate" --nc "$id" --observed "$observed" --expected "$expected")
    if [[ $observed == "$expected" ]]; then
        _e2e_emit_assert "$form" negative-control pass --caught true "${tags[@]}"
    else
        _e2e_emit_assert "$form" negative-control fail --caught false "${tags[@]}" \
            --diff-path "/controls/$form" --diff-observed "$observed" --diff-expected "$expected"
        exit 1
    fi
}

# Use the harness's receipt capture on the measuring host, where the checker
# outputs, Git objects and downloaded G1 executable are all available together.
receipt_field() {
    local observed
    observed="$(e2e_get --file "$E2E_LAST_RECEIPT" "$1")"
    e2e_assert_eq "receipt $1" "$observed" "$2" --gate "$gate"
    [[ $observed == "$2" ]] || exit 1
}

run_tier() {
    local result
    result="$("$FROB_E2E_TOOL" run --log "$E2E_LOG_FILE" --transcript "$E2E_TRANSCRIPT_FILE" \
        --artifacts-dir "$E2E_ARTIFACTS_DIR" --scratch-root "$E2E_SCRATCH_DIR" \
        --run-id "$E2E_RUN_ID" --script "$E2E_SCRIPT" --bead "$E2E_BEAD" \
        --step "$E2E_CURRENT_STEP" --seed "$E2E_SEED" --name tier:g1_known_answers \
        --expect-exit 0 --tier-receipts-dir "$run/receipts" -- "$tier" "$gate")"
    _e2e_parse_run_result "$result" 0
    [[ $E2E_LAST_EXIT == 0 && -f $E2E_LAST_RECEIPT ]] || exit 1
    receipt_field /gates/0/id "$gate"
    receipt_field /gates/0/line pass
    receipt_field /commit "$commit"
    receipt_field /dirty false
    receipt_field /stack_dev false
    receipt_field /stack_receipt "$stack"
    receipt_field /session "$FROB_SESSION"
    receipt_field /seed 0
}

for gate in INT-FLN-01 INT-FLN-02; do
    e2e_step "$gate/measure" "Proof under $lean_pin, Mathlib $mathlib, fln $revision ($binary)"
    checked "$gate-verify" python3 -B "$lean_dir/tools/admission.py" measure "$gate" "$run" "$scratch/$output"
    e2e_assert_json "$gate admitted" /evidence/class Proved --gate "$gate"
    e2e_assert_json checker /evidence/identities/binary_hash "$binary" --gate "$gate"
    e2e_assert_json mathlib /pins/mathlib "$mathlib" --gate "$gate"
    e2e_assert_json lean /pins/lean "$lean_pin" --gate "$gate"
    e2e_assert_json revision /pins/franken_lean "$revision" --gate "$gate"
    e2e_assert_json host /host "$(hostname)" --gate "$gate"
    axioms="$(python3 -B - "$E2E_LAST_STDOUT" "$lean_dir/axioms.whitelist" <<'PY'
import json, pathlib, sys
names = json.loads(pathlib.Path(sys.argv[1]).read_text())["axioms"]
allowed = pathlib.Path(sys.argv[2]).read_text().splitlines()
if set(names) - set(allowed):
    sys.exit(f"unapproved axioms: {names}")
print(",".join(names) or "none")
PY
)"
    e2e_step "$gate/axioms" "Proof uses $axioms. Allowed by lean/axioms.whitelist"
    e2e_metric axiom_count "$(python3 -B -c 'import json,sys; print(len(json.load(sys.stdin)["axioms"]))' \
        < "$E2E_LAST_STDOUT")" count '<=' 3 --gate "$gate"
    e2e_metric peak_rss_kib "$(e2e_get /metrics/peak_rss_kib)" KiB '<=' 16777216 --gate "$gate"
    e2e_metric wall_ms "$(e2e_get /metrics/wall_ms)" ms '<=' 3600000 --gate "$gate"
    for metric in modules declarations; do
        e2e_metric "$metric" "$(e2e_get "/metrics/$metric")" count '>=' 1 --gate "$gate"
    done
    e2e_metric closure_bytes "$(e2e_get /metrics/closure_bytes)" bytes '>=' 1 --gate "$gate"
    e2e_metric blocked "$(e2e_get /metrics/blocked)" count '==' 0 --gate "$gate"
    capsule="$(e2e_get /capsule)"
    e2e_assert_eq capsule_sha256 "$(sha256sum "$run/$capsule" | cut -d" " -f1)" \
        "$(e2e_get /capsule_sha256)" --gate "$gate"
    if [[ $gate == INT-FLN-01 ]]; then
        rejection payload NC-2693 'transport: byte-flipped payload'
    else
        rejection PortTwinSorry NC-2694 'policy: sorry'
        rejection PortTwinAxiom NC-2695 'policy: axiom'
        rejection tampered NC-2696 'kernel: type mismatch'
        rejection PortTwinNativeDecide NC-2697 'policy: native_decide'
        rejection environment NC-2698 'environment-mismatch'
    fi
done

# Transfer only the checker, capsules and replay code from an ignored input
# directory. The peer verifies with the same empty mount and network namespaces.
e2e_step INT-FLN-02/peer "Replay the same bytes on a different Linux host"
peer_input="$E2E_REPO_ROOT/lean/build/peer-$E2E_RUN_ID"
mkdir -p "$peer_input/tools"
cp "$lean_dir"/tools/{admission,checker,records}.py "$peer_input/tools/"
ln "$run/fln" "$run/trivial.flncap" "$run/port.flncap" "$run/INT-FLN-01/flipped.flncap" "$peer_input/"
peer_worker=()
if [[ -n ${FROB_LEAN_PEER_WORKER:-} ]]; then
    peer_worker=(--worker "$FROB_LEAN_PEER_WORKER")
fi
# shellcheck disable=SC2016
checked peer bash -c 'cd "$1" || exit 1
    shift
    exec rch exec --job --require-remote --fresh-result-dirs --result-dir peer "$@"
' peer "$peer_input" --result-dest "$scratch" "${peer_worker[@]}" -- \
    systemd-run --user --scope --quiet -p CPUQuota=100% -p MemoryMax=13G -p MemorySwapMax=0 \
    timeout 1450 python3 -B tools/admission.py peer peer "$(hostname)" "$binary"
cp -R "$scratch/peer" "$run/"
peer_host="$(e2e_get --file "$run/peer/peer.json" /host)"
for gate in INT-FLN-01 INT-FLN-02; do
    e2e_step "$gate/comparison" "Compare semantic verdicts from $(hostname) and $peer_host"
    checked "$gate-compare" python3 -B "$lean_dir/tools/admission.py" prepare "$gate" "$run"
    e2e_assert_json peer_capsule /capsule_sha256 \
        "$(e2e_get --file "$run/peer/peer.json" "/capsules/$(basename "$(e2e_get /capsule)" .flncap)")" \
        --gate "$gate"
    e2e_step "$gate/tier" "G1 known answers with the registered controls"
    run_tier
    receipt="$(basename "$E2E_LAST_RECEIPT" .json)"
    [[ $receipt =~ ^[0-9a-f]{64}$ ]] || exit 1
    e2e_step "$gate/record" "Admission for $gate, harness receipt $receipt"
    checked "$gate-record" "$CARGO_TARGET_DIR/debug/examples/admission" record --root "$E2E_REPO_ROOT" \
        --gate "$gate" --input "$run/$gate/input.json" --harness-receipt "$receipt" \
        --session "$FROB_SESSION" --implemented-by "$FROB_IMPLEMENTED_BY" \
        --date "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
    e2e_assert_json "$gate writer" /status pass --gate "$gate"
    cp "$E2E_LAST_STDOUT" "$run/$gate/writer.json"
    printf 'record_gate --gate %s --receipt %s --receipts-dir %s\n' "$gate" "$receipt" "$run/receipts"
done

e2e_step INT-FLN-02/records "Read both records and verify the alternate manifest rejection"
checked lean_capsule_records "$reader" --include-ignored --test-threads=1
for test in capsule_env_mismatch_reported capsule_tamper_rejected lean_controls_registered lean_capsule_records; do
    e2e_assert_eq "$test" "$(grep -Fxc "test $test ... ok" "$E2E_LAST_STDOUT")" 1
done
