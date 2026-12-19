#!/bin/sh
# Run one headless meal shift (web/src/kitchen_service_mechanics.ts) under the machine envelope and keep its receipts:
# the runner's JSON lines (every fall in full, the per-tick state digest, the final record), its stderr, and the start
# and end wall times. With physics "world" the G1, Optimus and arm-dog stand and walk in FrankenSim's world.
#
# usage: tools/kitchen_demo/world_shift.sh OUT_DIR MENU MODE PHYSICS DELAY SECONDS [runner args...]
#   PHYSICS   world | planar
#   DELAY     world reading delay in ticks (0 for planar or when the factor file sets read-delay)
#   SECONDS   meal seconds to run, or "complete" for the whole service
# With world physics, --torque-readback reports each joint's peak, time above its modeled effort limit,
# energy, and the zero-based tick and job of the first exceedance and peak. The report compares G1
# mass and knee peaks with Unitree's published specifications. --duty-log-dir DIR also
# saves the raw traces for actuator_duty.rs. Choose fresh output directories per run.
# --world-module DIR loads frob_kitchen_world.js and its WASM from a candidate build.
# Add --drivetrains to couple the legs and arm-dog elbows to the solve and record
# winding temperatures, derating and clipping. This needs the motor API and the
# authored arm-dog. Omit --drivetrains to compare the same solver with motors off.
# With a world module supporting slip, --floor-zones shift or --floor-zones sink=0.14 enables wet zones. This script
# passes the runner's arguments as given (a dry floor without them); shift_screen.ts world plans add --floor-zones shift.
# --stance-log FILE also measures slip on a dry floor. Periodic worldReadback snapshots preserve
# torque totals and ended stances if interrupted. The final record includes ongoing stances as well.
# Env: WALL_S (default 3600, the E0 limit), CORES (2), MEM_GIB (6), STALL_S (900; meal seconds without progress
#      before the runner ends the shift with a stall report), RUNNER (the runner file; default
#      web/src/kitchen_service_mechanics.ts, e.g. a copy of a committed revision), APPROVAL (an approved row of
#      registries/compute_envelope.toml, e.g. R-E0-LONG-KITCHEN-2026-12-11; needed for WALL_S above 3600).
#      BUN_JSC_useWasmFastMemory defaults to false on Linux, as in shift_batch.ts.
#      For MEM_GIB=2 world runs, BUN_JSC_forceRAMSize defaults to 512 MiB for GC sizing.
# Prints the run's report (web/src/kitchen/shift_report.ts) and exits with the runner's status.
# Never deletes files.
set -eu

usage() {
  sed -n '1d; /^#/!q; s/^# \{0,1\}//p' "$0"
}
if [ "${1:-}" = "--help" ]; then
  usage
  exit 0
fi
if [ "$#" -lt 6 ]; then
  usage >&2
  exit 2
fi
out="$1" menu="$2" mode="$3" physics="$4" delay="$5" seconds="$6"
shift 6
repo="$(CDPATH='' cd -- "$(dirname -- "$0")/../.." && pwd -P)"
wall="${WALL_S:-3600}" cores="${CORES:-2}" mem="${MEM_GIB:-6}" stall="${STALL_S:-900}" approval="${APPROVAL:-}"
runner="${RUNNER:-$repo/web/src/kitchen_service_mechanics.ts}"
case "$physics" in world|planar) ;; *) printf 'PHYSICS must be world or planar, not %s\n' "$physics" >&2; exit 2 ;; esac
# The world runner loads several Wasm modules. Their guard regions can
# exhaust Linux's address-space limit even when resident memory is low.
if [ "$(uname -s)" = Linux ]; then
  export BUN_JSC_useWasmFastMemory="${BUN_JSC_useWasmFastMemory-false}"
fi
# With a large host heap, JSC can grow past 2 GiB before collecting even the
# first minute of service. Leave room for Wasm. The envelope still limits RSS.
if [ "$physics" = world ] && [ "$mem" = 2 ]; then
  export BUN_JSC_forceRAMSize="${BUN_JSC_forceRAMSize-536870912}"
fi
mkdir -p "$out"
name="${menu}-${mode}-${physics}"
[ "$physics" = world ] && name="${name}-d${delay}"
if [ "$seconds" = complete ]; then
  span="--complete"
  name="${name}-complete"
else
  span="--seconds $seconds"
  name="${name}-${seconds}s"
fi
log="$out/$name.jsonl" err="$out/$name.stderr.log" meta="$out/$name.meta.json"

started="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
# A frozen export of a commit (FROZEN_COMMIT at its root, no .git) names its commit; a checkout asks git.
blob="$(git hash-object "$runner")"
if [ -f "$repo/FROZEN_COMMIT" ]; then commit="$(cat "$repo/FROZEN_COMMIT")"; else commit="$(git -C "$repo" rev-parse HEAD)"; fi
t0="$(date +%s)"
printf 'run %s: started %s (wall limit %s s, %s cores, %s GiB)\n' "$name" "$started" "$wall" "$cores" "$mem"
status=0
# A run longer than the E0 hour names the owner's approval row (a row id has no spaces); envelope.sh refuses it
# otherwise.
approve=""
[ -n "$approval" ] && approve="--approval $approval"
# shellcheck disable=SC2086
sh "$repo/scripts/lib/envelope.sh" run --class E0 --cores "$cores" --mem-gib "$mem" --wall-s "$wall" $approve -- \
  bun "$runner" --menu "$menu" --mode "$mode" --physics "$physics" \
  --read-delay "$delay" --record --stall-s "$stall" --interval 60 $span "$@" >"$log" 2>"$err" || status=$?
ended="$(date -u +%Y-%m-%dT%H:%M:%SZ)"
t1="$(date +%s)"
printf 'run %s: ended %s after %s s, exit %s\n' "$name" "$ended" "$((t1 - t0))" "$status"
# The filename retains the requested delay. A factor can set a different effective delay.
# Read the recorded value so a failed or interrupted run never gets a guessed setting.
bun -e '
  const [modulePath, log, err, meta, run, menu, mode, physics, delay, span, started, ended, wall, status, commit, runner, runnerBlob, approval] = process.argv.slice(1);
  const { envelopeStop, summarizeShift, shiftReportMarkdown } = await import(modulePath);
  const stderr = await Bun.file(err).text();
  let shift;
  try { shift = summarizeShift(await Bun.file(log).text(), stderr); }
  catch (error) { console.error("No timing available for " + run, error); }
  await Bun.write(meta, JSON.stringify({ run, menu, mode, physics, requestedReadDelay: Number(delay),
    wasmFastMemory: process.env.BUN_JSC_useWasmFastMemory,
    jscRamSize: process.env.BUN_JSC_forceRAMSize,
    outcome: shift?.outcome ?? envelopeStop(stderr) ?? null,
    readDelay: shift?.readDelayTicks ?? null, mechanicsStepS: shift?.mechanicsStepS ?? null,
    factors: shift?.factors, span, started, ended, wallS: Number(wall), exit: Number(status), commit, runner, runnerBlob, approval }) + "\n");
  if (shift) console.log(shiftReportMarkdown(run, shift));
' "$repo/web/src/kitchen/shift_report.ts" "$log" "$err" "$meta" "$name" "$menu" "$mode" "$physics" "$delay" "$seconds" \
  "$started" "$ended" "$((t1 - t0))" "$status" "$commit" "$runner" "$blob" "$approval"
exit "$status"
