#!/usr/bin/env bash
# e2e: bead=N13-01 milestone=M0 labels=marrow,conformance seed=0 timeout_s=3500 needs=cpu
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"

# All observations come from this worker's stdout. In particular, neither
# a previous report on the client nor a compilation error counts as a catch.
read_conventions() {
    python3 -I -B - "$E2E_LAST_STDOUT" "$E2E_LAST_STDERR" "$1" <<'PY'
import pathlib, re, subprocess, sys
out, err, stage = sys.argv[1:]
lines = [line for path in (out, err) for line in pathlib.Path(path).read_text().splitlines()]

def records(prefix):
    tag = prefix + "\t"
    return [line.partition(tag)[2] for line in lines if tag in line]

def require(condition, message):
    if not condition:
        raise SystemExit(message)

if stage == "rows":
    rows = records("CONV_ROW")
    require(len(rows) == 21, f"expected 21 convention rows, found {len(rows)}")
    block = "".join("CONV_ROW\t" + row + "\n" for row in rows).encode()
    digest = subprocess.check_output(["b3sum", "--no-names"], input=block).decode().strip()
    require(records("CONV_REPEAT") == [digest], "host repeat absent or digest mismatch")
    for n, line in enumerate(rows, 1):
        number, test, status, owner, boundary, detail = line.split("\t")
        require(number == f"{n:02}" and test.startswith(f"conv_{number}_"), line)
        require(owner and boundary and detail and status in ("pass", "fail", "not run"), line)
        if status == "not run":
            require(re.fullmatch(r"[A-Z0-9]+-\d+ M\d", detail), line)
        print(line)
elif stage == "controls":
    expected = {
        "twist-swap": ("N13-18:M5", "3,5", "twist at"),
        "inverse-pose": ("N13-01:inverse", "2", "R x + p"),
        "negated-dual": ("N13-18:M1", "5", "free-body"),
        "raw-angle": ("N13-01:raw-angle", "8", "RevoluteState::raw_angle_rad"),
        "CX-098": ("N13-18:M1", "5", "free-body"),
        "CX-099": ("BD-047:cx-099", "5", "moment arm"),
        "CX-100": ("N13-18:M4", "6", "axial yaw"),
        "CX-102": ("N13-18:M7", "11", "curvature"),
    }
    seen = set()
    for line in records("CONV_CONTROL"):
        label, plant, nc, rows, detail = line.split("\t")
        require(label in expected and label not in seen, line)
        seen.add(label)
        target, wanted, cause = expected[label]
        require(plant == target and cause in detail, line)
        require(re.fullmatch(r"unseeded|NC-\d+", nc) if label.startswith("CX-") else nc == "local", line)
        print(label, plant, nc, rows, wanted, detail, sep="\t")
    require(seen == set(expected), f"missing controls {sorted(set(expected)-seen)}")
else:
    raise SystemExit("unknown report stage")
PY
}

milestone=m0
dry=0
while [ "$#" -gt 0 ]; do
    case "$1" in
        --milestone)
            case "${2:-}" in
                m0|m2) milestone="$2"; shift 2 ;;
                *) printf 'Expected --milestone m0 or m2\n' >&2; exit 2 ;;
            esac ;;
        --dry-run) dry=1; shift ;;
        *) printf 'Unknown option %s\n' "$1" >&2; exit 2 ;;
    esac
done
if [ "$dry" = 1 ] || [ "${E2E_DRY_RUN:-0}" = 1 ]; then
    printf 'conventions %s: 21 host registrations, repeat digest, 4 defects and CX-098/099/100/102\n' "$milestone"
    exit 77
fi

export RCH_REQUIRE_REMOTE=1 CARGO_BUILD_JOBS=2
e2e_init conventions N13-01 --milestone "$milestone"
cd "$E2E_REPO_ROOT" || exit 2
CARGO_TARGET_DIR="$(frob_target_dir "conventions-$E2E_RUN_ID")"
export CARGO_TARGET_DIR
frob_disk_preflight "$CARGO_TARGET_DIR" 8
e2e_step rows "Run the conventions table twice and compare its bytes"
e2e_cmd --name host --expect-exit 0,101 -- cargo test --locked -j 2 -p frob-conformance \
    --test conventions -- --include-ignored --nocapture --test-threads=1
if ! read_conventions rows > "$E2E_WORK_DIR/rows.tsv"; then
    e2e_assert_eq host.report incomplete complete
    exit 1
fi
passed=0 failed=0 deferred=0
while IFS=$'\t' read -r number test_name status owner boundary detail; do
    name="row=$number $test_name owner=$owner boundary=$boundary"
    expected=pass
    case "$milestone.$number" in
        m0.02|m0.03|m0.04|m0.05|m0.07|m0.08) ;;
        m0.*) expected="not run" ;;
    esac
    printf '%s %s %s\n' "$name" "$status" "$detail"
    if [ "$status" != "$expected" ]; then
        failed=$((failed + 1))
        e2e_assert_eq "$name" "$status $detail" "$expected"
    elif [ "$status" = "not run" ]; then
        deferred=$((deferred + 1))
        _e2e_emit_assert "$name" check skip --observed "$status" --reason "$detail"
    else
        passed=$((passed + 1))
        e2e_assert_eq "$name" "$status" "$expected"
    fi
done < "$E2E_WORK_DIR/rows.tsv"
e2e_metric rows_passed "$passed" rows
e2e_metric rows_failed "$failed" rows
e2e_metric rows_not_run "$deferred" rows
printf 'Rows passed=%d failed=%d not run=%d\n' "$passed" "$failed" "$deferred"
e2e_assert_eq host.exit "$E2E_LAST_EXIT" 0
if [ "$failed" != 0 ] || [ "$E2E_LAST_EXIT" != 0 ]; then exit 1; fi

# RC2-43 and N38b-04 share one guarded debug build. Each mutation gets
# a fresh operations table and a run of the same host checks.
e2e_step controls "Check exact failure sets and the first difference for every defect"
e2e_cmd --name controls --expect-exit 0,101 -- cargo test --locked -j 2 -p frob-conformance \
    --test conventions --features planted -- --exact controls::conventions_controls --nocapture
if ! read_conventions controls > "$E2E_WORK_DIR/controls.tsv"; then
    e2e_assert_eq controls.report incomplete complete
    exit 1
fi
while IFS=$'\t' read -r label plant nc observed wanted detail; do
    e2e_assert_eq "$label $plant $nc first=$detail" "$observed" "$wanted"
done < "$E2E_WORK_DIR/controls.tsv"
e2e_assert_eq controls.exit "$E2E_LAST_EXIT" 0
