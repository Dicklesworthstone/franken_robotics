#!/usr/bin/env bash
# e2e: bead=N13-02 milestone=M1 labels=marrow,frob-lie seed=0 timeout_s=3500 needs=cpu
# The frames driver sources the law reader and proof checks below.
set -euo pipefail

# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

marrow_setup() {
    cd "$E2E_REPO_ROOT"
    e2e_gate GATE-MARROW-01
    CARGO_TARGET_DIR="$(frob_target_dir "frob-marrow-$E2E_RUN_ID")"
    export CARGO_TARGET_DIR RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
    export FROB_TEST_SEED="$E2E_SEED" MARROW_LAW_CASES=1000000
    frob_disk_preflight "$CARGO_TARGET_DIR" 8
    frob_disk_preflight "$E2E_REPO_ROOT/target" 2
    mkdir -p target/marrow-laws
}

# Read the actual Rust output, including the libtest prefix that --nocapture
# may place on the same line as the first measurement. Refuse missing laws,
# changed tolerances and short runs. Preserve non-repeating run metadata
# outside the part compared between processes.
marrow_measurements() {
    local prefix="$1" kind="$2" names="$3" receipt="$4"
    python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$prefix" "$kind" "$names" "$E2E_SEED" > "$receipt" <<'PY'
import json,math,pathlib,sys
stdout,stderr,prefix,kind,names,seed=sys.argv[1:]
records={}
for path in (stdout,stderr):
    for line in pathlib.Path(path).read_text().splitlines():
        start=line.find(prefix+" ")
        if start<0: continue
        fields=line[start+len(prefix)+1:].split()
        row=dict(field.split("=",1) for field in fields)
        law=row["id"]
        short=law=="joint"
        cases=10000 if short else 1000000
        boundary=0 if short else (21 if prefix=="frame_law" else 6)
        worst=float(row["worst_ulp"])
        if (law in records or len(row)!=len(fields) or int(row["cases"])!=cases
                or int(row.get("boundary","0"))!=boundary or int(row["tol"])!=64
                or int(row["seed"])!=int(seed) or not math.isfinite(worst) or not 0<=worst<=64):
            raise ValueError("invalid marrow law "+line)
        index=int(row["worst_case"]) if "worst_case" in row else None
        if index is not None and not 0<=index<cases:
            raise ValueError("invalid worst case "+line)
        records[law]=dict(law=law,group=kind,scalar="f64",cases=cases,boundary=boundary,
            worst_ulp=worst,worst_case=index,
            tol_ulp=64,passed=True,first_failure=None,mutation=None,seed=int(seed))
if set(records)!=set(names.split(",")):
    raise ValueError("expected "+names+", observed "+",".join(records))
for key in sorted(records):
    print(json.dumps(records[key],sort_keys=True,separators=(",",":")))
PY
}

marrow_record() {
    local receipt="$1" rev toolchain name worst cases
    rev="$(git rev-parse HEAD)"
    toolchain="$(sed -n 's/^channel = "\([^"]*\)"$/\1/p' rust-toolchain.toml)"
    # Preserve all 64 seed bits. A jq build using IEEE doubles can round
    # the high bits on a decode and re-encode even when appending metadata.
    python3 -I -B - "$receipt" "$rev" "$toolchain" >>"target/marrow-laws/$E2E_RUN_ID.ndjson" <<'PY'
import json,sys
path,rev,channel=sys.argv[1:]
if not channel or "\n" in channel:
    raise ValueError("expected one Rust toolchain channel")
with open(path,encoding="utf-8") as stream:
    for line in stream:
        row=json.loads(line)
        row.update(commit=rev,toolchain=channel,gate="GATE-MARROW-01")
        print(json.dumps(row,sort_keys=True,separators=(",",":")))
PY
    while read -r name worst cases; do
        e2e_metric "${name}_worst" "$worst" ulp "<=" 64 --n "$cases" --gate GATE-MARROW-01
    done < <(jq -r '[.law,.worst_ulp,.cases]|@tsv' "$receipt")
}

# Both the accepted equation and its negative controls go through the
# operator entry point. A parse error or missing proof is never a rejection.
marrow_proof() {
    local specimen="$1" verdict="$2" exit_code=0
    local cert="crates/frob-cert/tests/specimens/poly-identity/$specimen.frobcert"
    e2e_assert_file "$specimen" "$cert"
    if [ "$verdict" = reject ]; then exit_code=3; fi
    e2e_cmd --name "$specimen" --expect-exit "$exit_code" -- \
        "${FROB_BIN:-frob}" --json prove verify "$cert"
    e2e_assert_eq "${specimen}_exit" "$E2E_LAST_EXIT" "$exit_code"
    e2e_assert_json "${specimen}_verdict" /result/rows/0/verdict "$verdict"
    e2e_assert_json "${specimen}_kind" /result/rows/0/kind poly-identity
    if [ "$verdict" = reject ]; then
        e2e_assert_eq "${specimen}_rule" "$(jq -r '.result.rows[0].first_failing_rule | (type=="string" and length>0)' "$E2E_LAST_STDOUT")" true
    fi
}

if [ "${BASH_SOURCE[0]}" != "$0" ]; then return 0; fi
if [ "${1:-}" = --dry-run ]; then export E2E_DRY_RUN=1; shift; fi
if [ "$*" != "--milestone m1 --suite reflections" ]; then
    printf '%s\n' 'expected --milestone m1 --suite reflections' >&2
    exit 2
fi
e2e_init marrow_laws N13-02 milestone=m1 suite=reflections
if [ "${E2E_DRY_RUN:-0}" = 1 ]; then exit 77; fi
marrow_setup
names=joint,joint_axis,motion_twice,load_twice,inertia_twice,pairing,bracket,proper
for mode in debug repeat release; do
    e2e_step "reflections-$mode" "Reproduce the reflection law and all hand calculations"
    args=(cargo test -j 2 -p frob-lie --test reflections)
    if [ "$mode" = release ]; then args+=(--release); fi
    e2e_cmd --name "$mode" -- "${args[@]}" -- --nocapture --test-threads=1
    e2e_assert_eq "${mode}_exit" "$E2E_LAST_EXIT" 0
    receipt="$E2E_WORK_DIR/$mode.jsonl"
    marrow_measurements reflection_law isometry "$names" "$receipt"
    if [ "$mode" = debug ]; then
        marrow_record "$receipt"
    else
        e2e_assert_digest_eq "${mode}_repeat" "$(b3sum --no-names "$E2E_WORK_DIR/debug.jsonl")" "$(b3sum --no-names "$receipt")"
    fi
    actual="$(grep -h -o 'sagittal pitch=[^ ]* roll=[^ ]* yaw=[^ ]*' "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR")"
    e2e_assert_eq "${mode}_sagittal" "$actual" "sagittal pitch=1 roll=-1 yaw=-1"
done

e2e_step parity-control "Treat angular quantities as polar vectors"
e2e_cmd --name cx-100 --expect-exit 101 -- cargo test -j 2 -p frob-lie \
    --features cx-100 --test reflections -- --test-threads=1
e2e_assert_libtest_control CX-100 GATE-MARROW-01 sagittal_mirror_axes \
    pairing_from_point_and_force mirrored_revolute_keeps_coordinate

e2e_step coordinate-control "Use the old coordinate with a polar hinge axis"
e2e_cmd --name cx-124 --expect-exit 101 -- cargo test -j 2 -p frob-lie \
    --features cx-124 --test reflections -- mirrored_revolute_polar_form_negates --exact
e2e_assert_libtest_control CX-124 GATE-MARROW-01 --exact mirrored_revolute_polar_form_negates

e2e_step conventions "Check the coadjoint and reflection polynomial identities"
marrow_proof accept-T-16-coadjoint accept
marrow_proof accept-T-16-parity accept
marrow_proof reject-T-16-minus reject
marrow_proof reject-T-16-polar reject
marrow_proof reject-T-16-coefficient reject
