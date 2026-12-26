#!/usr/bin/env bash
# e2e: bead=N38a-11 milestone=M0 labels=pilot,gauntlet gates=GATE-GAUNT-08 plants=wrong-level seed=0 timeout_s=3500 needs=cpu
# Run as a single RCH job with NumPy, SciPy and mpmath. Use a private
# register: a repeated test must not append to the checkout's history.
# Give FROB_E2E_CARGO_TARGET_DIR a warm, isolated target for all three builds.
# Archives require FROB_GIT_REV for this project. An optional FROB_FSIM_REV
# records the simulator revision but cannot establish a clean checkout.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
# shellcheck source=scripts/e2e/lib.sh
source "$here/lib.sh"
cd "$E2E_REPO_ROOT" || exit 2
export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2 FROB_PILOT_THREADS=2
export OPENBLAS_NUM_THREADS=1 MKL_NUM_THREADS=1 OMP_NUM_THREADS=1 VECLIB_MAXIMUM_THREADS=1
export PYTHONDONTWRITEBYTECODE=1
if [[ ${1:-} == --dry-run || ${E2E_DRY_RUN:-0} == 1 ]]; then
    printf '%s\n' 'PT-13/17/18: pinned and working archive, compare named cells' \
        'PT-14: draft_rule_power_grid, 100000 campaigns per cell' \
        'PT-19/20: paired poses from export_contact_hessians, contact_conditioning.py' \
        'append-result, rerun-status and receipt check on an isolated register'
    exit 77
fi
if [[ ${1:-} != --bounded ]]; then
    frob_disk_preflight "${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}" 12
    frob_disk_preflight "${BIG_SCRATCH:-${TMPDIR:-/tmp}}" 1
    frob_envelope_run --class E0 --wall-s 3500 --mem-gib 16 --cores 8 -- bash "$here/pilots_rerun_misc.sh" --bounded "$@"
    exit 0
fi
shift
e2e_init pilots_rerun_misc N38a-11 "$@"
# e2e_init enters the isolated work directory. The drivers and the
# registered protocol paths are relative to the repository root.
cd "$E2E_REPO_ROOT" || exit 2
export FROB_TEST_SEED="$E2E_SEED"
CARGO_TARGET_DIR="${FROB_E2E_CARGO_TARGET_DIR:-$(frob_target_dir "pilot-misc-$E2E_RUN_ID")}"
export CARGO_TARGET_DIR CARGO_BUILD_BUILD_DIR="$CARGO_TARGET_DIR"
mkdir -p "$CARGO_TARGET_DIR"
frob_disk_preflight "$CARGO_TARGET_DIR" 12
py=tools/oracle/rerun
gate=GATE-GAUNT-08
e2e_gate "$gate"
registry="$E2E_ARTIFACTS_DIR/pilots.toml"
mkdir -p "$E2E_ARTIFACTS_DIR/docs/pilots"
cp docs/pilots/plan-time-ledger.md "$E2E_ARTIFACTS_DIR/docs/pilots/"
cp crates/frob-conformance/registry/pilots.toml "$registry"

run() {
    local title="$1"
    shift
    e2e_cmd --name "$title" -- "$@"
    [[ $E2E_LAST_EXIT == 0 ]] || exit 1
}
e2e_step register "Isolate the ledger and check the expected values against registered sources"
pilots="${FROB_PILOTS_BIN:-}"
if [[ -z $pilots ]]; then
    run build_register cargo build --locked --offline -j 2 -p frob-conformance --example pilots
    pilots="$CARGO_TARGET_DIR/debug/examples/pilots"
fi
[[ -x $pilots ]] || exit 2
run sources "$pilots" plan-time-report --registry "$registry" --cross --json
e2e_assert_eq expected_sources "$(jq -r '.ok' "$E2E_LAST_STDOUT")" true --gate "$gate"

# Log actual observations, including disagreements. The register is the
# only judge. A measured difference is a valid finding in these surveys.
log_observations() {
    local id="$1" doc="$2" append="$3" category="$4"
    local name found expected mismatch check status k sigma ratio rate arm raw scaled lo hi label tag
    local shaft="shaft damping 0.002 N m s/rad"
    status="$(jq -er .status "$append")"
    python3 -B - "$registry" "$id" "$doc" "$append" <<'PY' > "$E2E_WORK_DIR/observations"
import json, sys, tomllib
from fractions import Fraction
from pathlib import Path
registry, key, doc, append=sys.argv[1:]
p,=[r for r in tomllib.loads(Path(registry).read_text())["pilot"] if r["id"]==key]
obs=json.loads(Path(doc).read_bytes())["values"]
a=json.loads(Path(append).read_bytes())
if a["record_id"]!=key or a["missing_expected"] or a["status"] not in ("reproduced","differs"):
    sys.exit("unexpected pilot register response")
for item in p["expected"]:
    name=item["name"]
    mismatch=any(m.startswith(name+" ") for m in a["mismatches"])
    measured=str(obs[name])
    if item["kind"]=="range":
        try:
            parts=measured.split("..")
            ok=Fraction(item["min"])<=Fraction(parts[0])<=Fraction(parts[-1])<=Fraction(item["max"])
        except ValueError:
            ok=False
    else:
        ok=Fraction(measured)==Fraction(item["value"])
    print(name,measured,item["value"],int(mismatch),int(not ok),sep="\t")
PY
    while IFS=$'\t' read -r name found expected mismatch check; do
        label="$id $name"
        if e2e_plant wrong-level; then
            case "$name" in
                verdict_promote|verdict_inferior|verdict_inconclusive|tie_first_reachable_n)
                    label="wrong-level $label" ;;
            esac
        fi
        if [[ $id == PILOT-PT-17 ]]; then
            label="$label $shaft"
            if [[ $name == "undamped control" ]]; then
                label="$id shaft damping 0 N m s/rad label: undamped control"
            fi
        fi
        e2e_assert_eq "$id $name register comparison" "$mismatch" "$check" --gate "$gate"
        if [[ $id == PILOT-PT-13 || $id == PILOT-PT-17 ]]; then
            e2e_assert_eq "$label" "$found" "$expected" --gate "$gate"
        elif [[ $check == 1 ]]; then
            e2e_assert_eq "$id $name observed $found expected $expected" "$status" differs --gate "$gate"
        fi
    done < "$E2E_WORK_DIR/observations"
    case "$id" in
        PILOT-PT-13)
            if ! e2e_plant wrong-level; then
                e2e_assert_eq promotion_thresholds "$(jq -r '.thresholds | join(",")' "$doc")" "15,17,19,21" --gate "$gate"
                e2e_assert_eq concordant_interval "$(jq -r '.concordant | join(",")' "$doc")" "-0.0662,+0.0662" --gate "$gate"
                e2e_assert_eq promoted_interval "$(jq -r '.promoted | join(",")' "$doc")" "+0.0604,+0.3743" --gate "$gate"
            fi
            ;;
        PILOT-PT-14)
            jq -r '.grid[] | [.k,.sigma,(.true_ratio + 0),.confirmation_rate] | @tsv' "$doc" > "$E2E_WORK_DIR/grid"
            while IFS=$'\t' read -r k sigma ratio rate; do
                if [[ $ratio == 10 && $k == 5 ]]; then
                    e2e_metric "confirm_k${k}_sigma${sigma}_r$ratio" "$rate" probability '<=' 0.11 --observe --gate "$gate"
                elif [[ $ratio == 10 ]]; then
                    e2e_metric "confirm_k${k}_sigma${sigma}_r$ratio" "$rate" probability '<=' 0.18 --observe --gate "$gate"
                else
                    e2e_metric "confirm_k${k}_sigma${sigma}_r$ratio" "$rate" probability --observe --gate "$gate"
                fi
            done < "$E2E_WORK_DIR/grid"
            ;;
        PILOT-PT-17)
            e2e_step "wheel_$category" "$(jq -r '.wheel' "$doc")"
            python3 -B - "$doc" <<'PY' > "$E2E_WORK_DIR/steps"
import json, sys
with open(sys.argv[1]) as stream:
    doc = json.load(stream)
for step, target, measured in (("step_50us", "1.5248", "0.9124"), ("step_6_25us", "1.4875", "0.9197"),
                               ("step_500us", "1.854", "1.497")):
    for law, expected in (("target", target), ("measured", measured)):
        print(law, step, format(doc[law][step], f".{len(expected)-2}f"), expected, sep="\t")
PY
            while IFS=$'\t' read -r arm name found expected; do
                e2e_assert_eq "$arm $name $shaft" "$found" "$expected" --gate "$gate"
            done < "$E2E_WORK_DIR/steps"
            e2e_assert_eq "winding_differences_$category $shaft" "$(jq '.differing_winding_rows|length' "$doc")" 0 --gate "$gate"
            ;;
        PILOT-PT-18)
            jq -r '.sweep[] | [.tag,.A.successes,.B.successes,.matches_archive] | @tsv' "$doc" > "$E2E_WORK_DIR/sweep"
            while IFS=$'\t' read -r tag raw scaled check; do
                e2e_step "cadence_${category}_$tag" "A $raw/150 B $scaled/150 archived fractions match $check"
            done < "$E2E_WORK_DIR/sweep"
            e2e_step "cadence_cells_$category" "$(jq -c '.differing_cadence_cells' "$doc")"
            e2e_assert_eq multipliers_at_1khz "$(jq -r '.multipliers_1khz | map(. * 100 | round) | join(",")' "$doc")" "11,54" --gate "$gate"
            ;;
        PILOT-PT-19)
            jq -r '.surveys[] | [.robot,.scaled.unit_roundoff_risk_share.half,.fails_outright,.not_converged_in_5] | @tsv' "$doc" > "$E2E_WORK_DIR/shares"
            while IFS=$'\t' read -r arm raw scaled rate; do
                e2e_metric "${arm}_half_risk" "$raw" share --interval 0.37 0.64 --observe --gate "$gate"
                e2e_metric "${arm}_outright" "$scaled" share --interval 0.09 0.18 --observe --gate "$gate"
                e2e_metric "${arm}_not_converged_in_5" "$rate" share --observe --gate "$gate"
            done < "$E2E_WORK_DIR/shares"
            ;;
        PILOT-PT-20)
            jq -r '.surveys[] as $s | ["raw","scaled"][] as $kind | [$s.impedance,$kind,$s[$kind].range[],$s[$kind].row20_comparison.recorded[]] | @tsv' "$doc" > "$E2E_WORK_DIR/ranges"
            while IFS=$'\t' read -r arm name raw scaled lo hi; do
                e2e_metric "${arm}_${name}_min" "$raw" ratio '>=' "$lo" --observe --gate "$gate"
                e2e_metric "${arm}_${name}_max" "$scaled" ratio '<=' "$hi" --observe --gate "$gate"
            done < "$E2E_WORK_DIR/ranges"
            ;;
    esac
}

record() {
    local row="$1" category="$2" raw="$3" driver="$4"
    local id="PILOT-PT-$row" doc="$E2E_ARTIFACTS_DIR/${category}-$row.json"
    local append receipt readback cx="" result
    shift 4
    e2e_step "pt${row}_$category" "$id $category"
    run "input_${row}_$category" python3 -B "$py/pilot_results.py" --seed "$E2E_SEED" \
        --row "$row" --input "$raw" --command "$driver" --out "$doc" --registry "$registry" "$@"
    run "append_${row}_$category" "$pilots" append-result "$id" --result "$doc" --registry "$registry" --json
    append="$E2E_LAST_STDOUT"
    receipt="$(jq -er .receipt "$append")"
    e2e_assert_eq "${id}_receipt" "$receipt" "blake3:$(b3sum --no-names "$doc")" --gate "$gate"
    e2e_assert_file "${id}_file" "$E2E_ARTIFACTS_DIR/receipts/pilots/${receipt#blake3:}.json" --gate "$gate"
    cmp "$doc" "$E2E_ARTIFACTS_DIR/receipts/pilots/${receipt#blake3:}.json"
    run "status_${row}_$category" "$pilots" rerun-status "$id" --registry "$registry" --json
    readback="$E2E_LAST_STDOUT"
    result="$(jq -er '.status' "$readback")"
    e2e_assert_eq "${id}_status" "$result" "$(jq -er .status "$append")" --gate "$gate"
    case "$row" in
        14) cx=CX-003 ;;
        17) cx=CX-018 ;;
        18) cx=CX-264 ;;
        19) cx=CX-176 ;;
    esac
    e2e_step "read_${row}_$category" "$cx $id $result $receipt"
    if e2e_plant wrong-level; then
        e2e_assert_eq wrong_level_status "$result" differs --gate "$gate"
        e2e_assert_eq wrong_level_tie "$(jq '.values.tie_first_reachable_n' "$doc")" 72 --gate "$gate"
        e2e_assert_eq wrong_level_counts "$(jq -r '.values | [.verdict_promote,.verdict_inferior,.verdict_tie,.verdict_inconclusive] | join(",")' "$doc")" "570,570,0,1005" --gate "$gate"
    fi
    log_observations "$id" "$doc" "$append" "$category"
}

replay() {
    local rev="$1" driver="$2" row="$3"
    local data="$E2E_WORK_DIR/$rev-$driver.json"
    local cmd=(python3 -B "$py/archive_pilots.py" "$driver" --revision "$rev" --target "$CARGO_TARGET_DIR" --out "$data")
    run "${rev}_$driver" "${cmd[@]}"
    e2e_step "${rev}_${driver}_archive" "$(jq -er '.archive_digest' "$data")"
    if [[ $row == 14 ]]; then
        record "$row" "$rev" "$data" "${cmd[*]}" --power-log "$power" --command "${power_cmd[*]}"
    else
        record "$row" "$rev" "$data" "${cmd[*]}"
    fi
}

log_joint_receipts() {
    local docking wheel pair
    run docking_status "$pilots" rerun-status PILOT-PT-07 --registry "$registry" --json
    docking="$(jq -er .status "$E2E_LAST_STDOUT")"
    run wheel_status "$pilots" rerun-status PILOT-PT-17 --registry "$registry" --json
    wheel="$(jq -er .status "$E2E_LAST_STDOUT")"
    if [[ $docking == reproduced && $wheel == reproduced ]]; then
        # CX-018 lists docking first. Only the cited-revision receipts license the pair.
        pair="$(python3 -B - "$registry" <<'PY'
import sys, tomllib
with open(sys.argv[1], "rb") as f:
    records = {p["id"]: p for p in tomllib.load(f)["pilot"]}
for key in ("PILOT-PT-07", "PILOT-PT-17"):
    cited = next(r for r in reversed(records[key]["result"])
                 if r.get("archive_revision") == "a635b91" and r["verdict"] == "reproduced")
    print(cited["receipt"])
PY
)"
        e2e_step cx018 "CX-018 PILOT-PT-07 $docking PILOT-PT-17 $wheel ${pair//$'\n'/ }"
    else
        e2e_step cx018 "CX-018 PILOT-PT-07 $docking PILOT-PT-17 $wheel rerun=false"
    fi
}

if e2e_plant wrong-level; then
    replay a635b91 wrong-level 13
    # Let the harness derive the exit from the failed comparisons.
    exit 0
fi
[[ -z ${E2E_PLANT_FAILURE:-} ]] || exit 2
run archive_tests python3 -B "$py/test_archive_pilots.py" -v
e2e_step power "Four of six briefs including both held out, and the every-brief comparison"
power_cmd=(cargo test --locked --offline --release -j 2 -p frob-conformance --test pilots_rerun_misc -- --test-threads=1 --include-ignored --show-output)
run power "${power_cmd[@]}"
power="$E2E_LAST_STDOUT"
for revision in a635b91 47e8e89; do
    replay "$revision" fixed 13
    replay "$revision" search 14
    replay "$revision" wheel 17
    replay "$revision" cadence 18
done
log_joint_receipts

e2e_step conditioning "Compute H and diagonally scaled H from paired poses"
if [[ ! -d ../frankensim/crates/fs-mbd ]]; then
    e2e_skip 'PILOT-PT-19 and PILOT-PT-20 need the dynamics source'
    exit 77
fi
run conditioning_tests python3 -B "$py/test_conditioning.py" -v
export FROB_CONDITIONING_OUT="$CARGO_TARGET_DIR/pilots/conditioning/$E2E_RUN_ID"
export_cmd=(cargo test --locked --offline -j 2 -p frob-conformance --features pilot-conditioning --test export_contact_hessians -- --include-ignored --show-output)
run export "${export_cmd[@]}"
run analyze python3 -B "$py/contact_conditioning.py" "$FROB_CONDITIONING_OUT"/*.json
survey="$E2E_LAST_STDOUT"
recorded_export="${export_cmd[*]}"
if [[ ! -d ../frankensim/.git ]]; then
    e2e_assert_eq archive_source "$(jq -er '[.surveys[].source] | unique | .[]' "$survey")" development-oracle --gate "$gate"
    if [[ ${FROB_FSIM_REV:-} =~ ^[0-9a-f]{40}$ ]]; then
        recorded_export="env FROB_FSIM_REV=$FROB_FSIM_REV $recorded_export"
        e2e_assert_eq archive_revision "$(jq -er '[.surveys[].fsim_revision] | unique | .[]' "$survey")" "$FROB_FSIM_REV" --gate "$gate"
    fi
fi
for row in 19 20; do
    record "$row" survey "$survey" "$recorded_export" --command "python3 -B $py/contact_conditioning.py $FROB_CONDITIONING_OUT/*.json"
done
run cross "$pilots" plan-time-report --registry "$registry" --cross --json
e2e_assert_eq sources_after "$(jq -r .ok "$E2E_LAST_STDOUT")" true --gate "$gate"
