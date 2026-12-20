#!/usr/bin/env bash
# e2e: bead=N19c-33 milestone=M6 labels=habitat,pilot,moonshot gates=KILL-FARFIELD seed=1592594209 needs=cpu plants=key-without-events,recompute-flags,key-without-stencil
# Convention 15: exits 0 when the measurement ran and all sanity/control checks passed,
# regardless of whether the falsifier holds or is rejected.
set -euo pipefail
# shellcheck source=scripts/e2e/lib.sh
source "$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd -P)/lib.sh"
cd "$E2E_REPO_ROOT" || exit 2

# e2e_init can build frob-e2e. Recognize a dry run before entering it.
for arg in "$@"; do
  if [ "$arg" = --dry-run ]; then E2E_DRY_RUN=1; fi
done
if [ "${E2E_DRY_RUN:-0}" != 1 ]; then
  e2e_init "pilot_farfield" "N19c-33" "$@"
  frob_disk_preflight "$E2E_WORK_DIR" 1
  e2e_gate "KILL-FARFIELD"
fi

SEED="0x5eed0F21"
MEASURE_ONLY=0
PLANT_ONLY="${E2E_PLANT_FAILURE:-}"
BIN_OVERRIDE="${FARFIELD_PILOT_BIN:-}"

while [ "$#" -gt 0 ]; do
  case "$1" in
    --measure-only) MEASURE_ONLY=1 ;;
    --plant)
      shift
      PLANT_ONLY="${1:-}"
      ;;
    --seed)
      shift
      SEED="${1:-$SEED}"
      ;;
    --bin)
      shift
      BIN_OVERRIDE="${1:-}"
      ;;
    *) ;;
  esac
  shift || true
done

MANIFEST="$E2E_REPO_ROOT/tools/pilots/farfield/Cargo.toml"
PROTO="$E2E_REPO_ROOT/docs/pilots/habitat-farfield.md"
CXH_C="$E2E_REPO_ROOT/tools/pilots/farfield/fixtures/cxh-c.toml"
TARGET_DIR="${RCH_TARGET_BASE:-${TMPDIR:-/tmp}}/frob-farfield-${E2E_RUN_ID:-dry-run}"
UNIT_CMD=(cargo test --locked --offline --manifest-path "$MANIFEST" -- --nocapture)
REGISTER_CMD=(cargo test --offline -j 2 -p frob-conformance --test pilot_register -- habitat_farfield)
PLANTS=(key-without-events recompute-flags key-without-stencil)

if [ -n "$BIN_OVERRIDE" ]; then
  PILOT_CMD=("$BIN_OVERRIDE")
else
  PILOT_CMD=(env "CARGO_TARGET_DIR=$TARGET_DIR" "CARGO_BUILD_BUILD_DIR=$TARGET_DIR"
    cargo run --locked --offline --release -q --manifest-path "$MANIFEST" --)
fi

if [ "${E2E_DRY_RUN:-0}" = 1 ]; then
  preview_command() { printf '%q ' "$@"; printf '\n'; }
  if [ -n "$PLANT_ONLY" ]; then
    preview_command "${PILOT_CMD[@]}" --cxh-c "$CXH_C" --plant "$PLANT_ONLY"
  else
    if [ -z "$BIN_OVERRIDE" ]; then preview_command "${UNIT_CMD[@]}"; fi
    preview_command "${PILOT_CMD[@]}" --protocol "$PROTO" --cxh-c "$CXH_C" --seed "$SEED" --out-json farfield_report.json
    preview_command python3 -I -B tools/pilots/farfield/trace.py farfield_report.json dry-run
    for plant in "${PLANTS[@]}"; do
      preview_command "${PILOT_CMD[@]}" --cxh-c "$CXH_C" --plant "$plant"
    done
    if [ "$MEASURE_ONLY" -eq 0 ]; then preview_command "${REGISTER_CMD[@]}"; fi
  fi
  exit 77
fi

if [ -n "$PLANT_ONLY" ]; then
  e2e_step "plant_${PLANT_ONLY}" "Run planted negative control ${PLANT_ONLY} (must fail its clean invariant)"
  e2e_cmd --name "plant_${PLANT_ONLY}" -- "${PILOT_CMD[@]}" --cxh-c "$CXH_C" --plant "$PLANT_ONLY"
  e2e_assert_eq "plant_${PLANT_ONLY}_invariant" "$E2E_LAST_EXIT" 0
  if [ "$E2E_LAST_EXIT" -ne 0 ]; then
    exit 1
  fi
  exit 0
fi

e2e_step "unit" "Run tools/pilots/farfield unit tests (known answers, cones, null fork, CXH-C)"
if [ -z "$BIN_OVERRIDE" ]; then
  e2e_cmd --name farfield_unit -- env "CARGO_TARGET_DIR=$TARGET_DIR" "CARGO_BUILD_BUILD_DIR=$TARGET_DIR" \
    "${UNIT_CMD[@]}"
  e2e_assert_eq farfield_unit_exit "$E2E_LAST_EXIT" 0
fi

e2e_step "measure" "Run 256x256-tile (16x16 cells/tile) 100-fork pilot across two-room-dry, two-room-wet, open-plan"
REPORT_JSON="$E2E_WORK_DIR/farfield_report.json"
e2e_cmd --name farfield_run -- "${PILOT_CMD[@]}" --protocol "$PROTO" --cxh-c "$CXH_C" --seed "$SEED" --out-json "$REPORT_JSON"
e2e_assert_eq farfield_run_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" -ne 0 ]; then exit 1; fi

e2e_step "trace" "Capture all 300 forks and 6,000 dirty-set samples with the first differing tile"
# Keep the structured measurements in a hashed command artifact. STD-E2E
# scalar metrics alone cannot carry two digests or a complete fork record.
e2e_cmd --name farfield_trace -- python3 -I -B "$E2E_REPO_ROOT/tools/pilots/farfield/trace.py" \
  "$REPORT_JSON" "$E2E_RUN_ID"
e2e_assert_eq trace_exit "$E2E_LAST_EXIT" 0
if [ "$E2E_LAST_EXIT" -ne 0 ]; then exit 1; fi
e2e_assert_file farfield_trace "$E2E_LAST_STDOUT"

e2e_step "controls" "Verify all three planted negative controls fail non-zero"
for plant in "${PLANTS[@]}"; do
  e2e_cmd --name "control_${plant}" --expect-exit 1 -- "${PILOT_CMD[@]}" --cxh-c "$CXH_C" --plant "$plant"
  caught=false
  if [ "$E2E_LAST_EXIT" -eq 1 ] && grep -Eq "^plant=$plant .+ caught=true$" "$E2E_LAST_STDERR"; then
    caught=true
  fi
  e2e_assert_eq "${plant}_caught" "$caught" "true"
done

e2e_step "metrics" "Log pooled metrics, per-fork summary, cone invariant, and verdict against 4.21% and 5%"
IFS=$'\t' read -r POOLED_A POOLED_D POOLED_B DRY_D WET_D OPEN_D MISMATCHES CONE_VIOL PEAK_BYTES VERDICT CONTROLS_OK < <(
  python3 - "$REPORT_JSON" <<'PY'
import json, sys
with open(sys.argv[1], "r", encoding="utf-8") as f:
    r = json.load(f)
fields = [
    f"{r['two_room_pooled_a']:.6f}",
    f"{r['two_room_pooled_d']:.8f}",
    f"{r['two_room_pooled_b']:.6f}",
    f"{r['two_room_dry']['pooled_d']:.8f}",
    f"{r['two_room_wet']['pooled_d']:.8f}",
    f"{r['open_plan']['pooled_d']:.8f}",
    str(r["total_mismatches"]),
    str(r["total_cone_violations"]),
    str(r["peak_store_bytes"]),
    r["verdict"],
    "true" if r["controls"]["all_ok"] else "false",
]
print("\t".join(fields))
PY
)
e2e_metric two_room_pooled_a "$POOLED_A" fraction
e2e_metric two_room_pooled_d "$POOLED_D" fraction "<=" 0.0421 --observe
e2e_metric two_room_pooled_b "$POOLED_B" fraction "<=" 0.05 --observe
e2e_metric two_room_dry_d "$DRY_D" fraction "<=" 0.0421 --observe
e2e_metric two_room_wet_d "$WET_D" fraction "<=" 0.0421 --observe
e2e_metric open_plan_d "$OPEN_D" fraction
e2e_metric peak_store_bytes "$PEAK_BYTES" bytes "<=" 17179869184
e2e_metric total_mismatches "$MISMATCHES" count "==" 0 --observe
while IFS=$'\t' read -r m_name m_val m_unit; do
  [ -n "$m_name" ] || continue
  e2e_metric "$m_name" "$m_val" "$m_unit"
done < <(
  python3 - "$REPORT_JSON" <<'PY'
import json, sys
with open(sys.argv[1], "r", encoding="utf-8") as f:
    r = json.load(f)
for vkey in ("two_room_dry", "two_room_wet", "open_plan"):
    v = r[vkey]
    print(f"{vkey}_pooled_b\t{v['pooled_b']:.6f}\tfraction")
    for fk in v["forks"]:
        idx = fk["fork_idx"]
        print(f"{vkey}_fork_{idx:03d}_d\t{fk['d']:.8f}\tfraction")
        print(f"{vkey}_fork_{idx:03d}_b\t{fk['b']:.6f}\tfraction")
    for k, (md, mc) in enumerate(zip(v["mean_dirty_by_substep"], v["max_cone_by_substep"])):
        print(f"{vkey}_substep_{k:02d}_mean_dirty\t{md:.3f}\ttiles")
        print(f"{vkey}_substep_{k:02d}_max_cone\t{mc}\ttiles")
PY
)
e2e_assert_eq cone_violations "$CONE_VIOL" 0
e2e_assert_eq controls_all_ok "$CONTROLS_OK" "true"
case "$VERDICT" in
  falsifier-rejected|falsifier-holds) ;;
  *) printf 'Unexpected verdict %s\n' "$VERDICT" >&2; exit 1 ;;
esac

if [ "$MEASURE_ONLY" -eq 1 ]; then
  e2e_skip "Native frob-conformance pilot_register check deferred to central lane (--measure-only)"
  exit 77
fi

e2e_step "register" "Verify PILOT-FARFIELD-01 row and freeze order in frob-conformance pilot_register"
e2e_cmd --name pilot_register -- env "CARGO_TARGET_DIR=$TARGET_DIR" "CARGO_BUILD_BUILD_DIR=$TARGET_DIR" \
  "${REGISTER_CMD[@]}"
e2e_assert_eq pilot_register_exit "$E2E_LAST_EXIT" 0
