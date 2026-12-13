# Minestrone with a hybrid crew, first 1,500 seconds

The planar run finished 14 jobs and the world run finished nine. Optimus finished washing the produce at 263.16 s
in the world, then failed to pick up the tray for the board. From the 332.03 s sample through 1,445.03 s the robot
was 8.33 mm from its station, outside the 8 mm pickup tolerance. Its hand stayed 659 mm from the grip.
The line cook still put the pasta in and drained it. The reduction in cook work includes jobs the crew could
not start in this interval.

| Physics | Digest | Meal seconds | Mechanics ticks | Jobs |
|---|---|---:|---:|---:|
| Planar | `cc0a3ac96a7a1949` | 1,500.03125 | 18,721 | 14 |
| World | `c632c0b35f0e9b75` | 1,500 | 48,000 | 9 |

Planar heating can advance meal time between mechanics ticks. Contact and near-miss counts below are raw totals.
The world recorded zero falls and zero QP failures. Bodies outside the world scaled motion on 222 of 144,000
robot ticks, all on the arm-dog.

**25 of 35 outputs were flagged.** Seven job times exceeded the width from p10 to p90 over ten complete hybrid
shifts, five jobs finished only in planar mode, and 13 other differences exceeded 5% of the absolute planar value.
The 5% rule applies to partial-shift totals because the ensemble measures full services. Gaps are world minus
planar. A dash in the percentage column means the planar value was zero or one measurement was absent.

## All outputs

| output | planar | world | gap | gap % | threshold | basis | flagged |
|---|---|---|---|---|---|---|---|
| job board-setup done at [s] | 21.72 | 21.72 | 0.00 | 0.0 | 7.05 | band |  |
| job base done at [s] | 31.97 | 105.28 | 73.31 | 229.3 | 2.60 | band | yes |
| job water done at [s] | 43.59 | 43.34 | -0.25 | -0.6 | 0.06 | band | yes |
| job produce done at [s] | 45.66 | 166.06 | 120.41 | 263.7 | 1.42 | band | yes |
| job beans done at [s] | 99.16 | 239.91 | 140.75 | 141.9 | 11.50 | band | yes |
| job wash done at [s] | 127.13 | 263.16 | 136.03 | 107.0 | 30.13 | band | yes |
| job dry done at [s] | 154.78 | 331.69 | 176.91 | 114.3 | 21.73 | band | yes |
| job board done at [s] | 166.31 | – | – | – | – | missing | yes |
| job soup-water done at [s] | 185.88 | – | – | – | – | missing | yes |
| job knife done at [s] | 371.13 | – | – | – | – | missing | yes |
| job load-veg done at [s] | 418.34 | – | – | – | – | missing | yes |
| job return-veg-tray done at [s] | 447.75 | – | – | – | – | missing | yes |
| job pasta-in done at [s] | 888.53 | 879.22 | -9.31 | -1.0 | 8.41 | band | yes |
| job drain done at [s] | 1459.78 | 1444.81 | -14.97 | -1.0 | 16.66 | band |  |
| staffed cook time [s] | 3000.06 | 3000.00 | -0.06 | -0.0 | 150.00 | 5% |  |
| cook work [s] | 560.25 | 257.81 | -302.44 | -54.0 | 28.01 | 5% | yes |
| robot work [s] | 337.50 | 1807.66 | 1470.16 | 435.6 | 16.88 | 5% | yes |
| spilled mass [kg] | 0.00 | 0.00 | 0.00 | – | 0.00 | 5% |  |
| scene contact points | 1580.00 | 3440.00 | 1860.00 | 117.7 | 79.00 | 5% | yes |
| ticks with scene contacts | 1536.00 | 1588.00 | 52.00 | 3.4 | 76.80 | 5% |  |
| g1-01 contact impulse [N s] | 0.00 | 0.00 | 0.00 | – | 0.00 | 5% |  |
| g1-01 collision events | 0.00 | 0.00 | 0.00 | – | 0.00 | 5% |  |
| g1-01 near-miss ticks | 0.00 | 0.00 | 0.00 | – | 0.00 | 5% |  |
| g1-01 ticks with time to contact < 1 s | 47.00 | 0.00 | -47.00 | -100.0 | 2.35 | 5% | yes |
| g1-01 least clearance [m] | 0.13 | 0.30 | 0.17 | 135.9 | 0.01 | 5% | yes |
| optimus-01 contact impulse [N s] | 4185.10 | 223.86 | -3961.24 | -94.7 | 209.26 | 5% | yes |
| optimus-01 collision events | 1.00 | 3.00 | 2.00 | 200.0 | 0.05 | 5% | yes |
| optimus-01 near-miss ticks | 0.00 | 0.00 | 0.00 | – | 0.00 | 5% |  |
| optimus-01 ticks with time to contact < 1 s | 2.00 | 0.00 | -2.00 | -100.0 | 0.10 | 5% | yes |
| optimus-01 least clearance [m] | 0.21 | 0.21 | -0.01 | -3.1 | 0.01 | 5% |  |
| quad-arm-01 contact impulse [N s] | 253.82 | 138.65 | -115.17 | -45.4 | 12.69 | 5% | yes |
| quad-arm-01 collision events | 3.00 | 26.00 | 23.00 | 766.7 | 0.15 | 5% | yes |
| quad-arm-01 near-miss ticks | 0.00 | 39.00 | 39.00 | – | 0.00 | 5% | yes |
| quad-arm-01 ticks with time to contact < 1 s | 4.00 | 144.00 | 140.00 | 3500.0 | 0.20 | 5% | yes |
| quad-arm-01 least clearance [m] | 0.13 | -0.06 | -0.19 | -149.7 | 0.01 | 5% | yes |

## Reproduction

Use the simulator at `c5b860eedbafc7dbd415d4facd3cfec8a460c391` and analysis at
`9cf634aa1473bb93dd67d02beffa4cde857b61c6`. Two back-to-back planar/world pairs on the same Linux x86-64
worker with Bun 1.4.5 reproduced both digests and all 35 rows. The raw Markdown report has SHA-256
`8ca99123c4e65f3d719dd23b2538608f48a9c3a5521a90803fc18b37954f0f48`. An arm64 Mac with
Bun 1.4.0 produced different digests and hit the world run’s wall limit at the 749 s sample. Reproduction here covers the Linux configuration.

Use an export of the simulator revision with its revision in `FROZEN_COMMIT`, its web dependencies, and
its tracked world module (SHA-256 `9bb1366fabaeb6b05767552d5fd16a4784c84ec623eae8fcad89b587f0fb8384`).
From the export root, set `OUT` to a fresh absolute scratch directory and `ANALYSIS` to the analysis
revision's root. The ten paired seeds draw labour and step rate. All ten drew 32 Hz. The physics pair uses
seed 1, labour 0.8316127028988802, and zero ticks of read delay.

```sh
export FROB_REPO_ROOT="$PWD" BUN_JSC_useWasmFastMemory=false
mkdir -p "$OUT/runs" "$OUT/stage"
sh scripts/lib/envelope.sh disk-preflight "$OUT" 5
bun tools/kitchen_demo/shift_screen.ts pairs --kind ensemble --first-seed 1 --n 10 \
  --top labour,step-rate --out "$OUT/runs/jobs.json"
```

Run this bounded batch repeatedly with the same paths until all 20 shifts have completed. Check the exit
status of every member before analysis. In this sample one hybrid run for seed 8 hit a wall timeout and
its retry reproduced all 23 recorded checkpoints.

```sh
bun tools/kitchen_demo/shift_batch.ts --jobs "$OUT/runs/jobs.json" --out "$OUT/runs" \
  --parallel 1 --max-new 1 --wall-s 2400 --cores 2 --mem-gib 5
```

Run each physics mode under its own wall limit, then generate the table.

```sh
for mode in planar world
do
  WALL_S=3040 CORES=2 MEM_GIB=6 sh tools/kitchen_demo/world_shift.sh "$OUT/stage" \
    minestrone hybrid "$mode" 0 1500 --factors web/src/kitchen/shift_factors.json --seed 1 \
    --at tare=nominal --at cook-walk-speed=nominal --at robot-speed-cap=nominal \
    --at read-delay=nominal --at start-jitter=nominal --at burner-power=nominal \
    --at pot-heat-loss=nominal --at start-offset=nominal \
    --factor-sha256 5fd7e0f4778c88f03889cf399b0b553193ef77a9bec8aaf6af057fc84bb76c44 || exit 1
done
bun "$ANALYSIS/tools/kitchen_demo/shift_screen.ts" analyze --runs "$OUT/runs"
bun "$ANALYSIS/web/src/kitchen_shift_divergence.ts" \
  "$OUT/stage/minestrone-hybrid-planar-1500s.jsonl" "$OUT/stage/minestrone-hybrid-world-d0-1500s.jsonl" \
  --bands "$OUT/runs/analysis.json" --out "$OUT/comparison"
sha256sum "$OUT/comparison.md"
```
