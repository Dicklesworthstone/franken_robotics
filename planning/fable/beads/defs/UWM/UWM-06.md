---
key: "UWM-06"
title: "frob-worldmodel + frob-ground: partner Agentic Arena digital twin (arena-nexar.fscene) and arena telemetry through frob-ground's frozen predictions and conformal reality bands"
type: "feature"
priority: 1
milestone: "M5"
labels: ["m5", "worldmodel", "ground", "frob-worldmodel", "frob-ground", "nexar", "frontier"]
parent: "WP-83"
deps: ["BD-387", "BD-388", "BD-389", "BD-392", "BD-393", "N14b-07", "N30a-01", "N30a-02", "N30a-11", "N30a-12", "N30a-31", "N30a-36", "N30a-37", "N30b-06", "STD-E2E", "STD-TEST"]
needs: []
related: ["BET-WM-01", "N30a-05", "N30a-06", "N30b-18", "N30b-25", "N37-18", "N38b-26", "NWM-REF", "UWM-09", "UWM-10", "UWSP-04", "WP-68"]
gates: ["GATE-GROUND-01"]
plan_refs: ["§30", "WP-68", "WP-69"]
---
## Background

Across FrankenRobotics (`EPIC-PROGRAM`, §30 `Ground`), every simulation result defaults to **`reality: no-claim`** until real measurements enter through `frob-ground`'s file-in/file-out firewall with **predictions frozen before the trial data is readable** (physical trial → `ground.ingest`, which seals the trial data → `ground.predict`, frozen before the sealed part is read → `ground.score`, which opens it once and scores → conformal `ground.band`). Without a physical testbed, `Reality` stays `no-claim`.

The partner reports that it operates a physical Agentic Arena: an instrumented room with agent-controlled robots and miniature race cars, paired with a digital twin (HYPOTHESIS until the arena's own description and data arrive). If it exists as reported, connecting it to FrankenRobotics gives both sides something:
- **For FrankenRobotics:** a candidate first calibrated reality band inside a measured operating cell, testing FrankenRobotics's simulator (`Kinesis` / `Traction`) against real miniature vehicles.
- **For the partner:** a twin with pre-registered sim-to-real uncertainty bands that expose friction, tyre-slip, camera-latency and mass discrepancies between twin and floor.

**Safety and honesty doctrine (§30, `N30a-01`, `N30a-02`):**
- File-in/file-out firewall only (ADR-GROUND-01): FrankenRobotics never connects to robot actuators or issues hardware commands (`execution_authorized = false`, `hardware_safety_signoff = false`, `sim_to_real_certified = false`, always). The partner runs every trial on its own vehicles. This no-actuation firewall is permanent.
- A band belongs to exactly one cell (ADR-GROUND-02: design, physical units, controller identity, firmware, surface class, task family, envelope box) and holds only inside it.
- A prediction is frozen before its trial data is readable (ADR-GROUND-05); a refit opens a new prediction version.
- Data of origin `synthetic` never yields a status other than `synthetic` (INV-GROUND-06).
- Private arena media obey `FROB-REF-518` (redacted digests and metrics only on export unless explicitly public).

**Milestone (DESIGN): M5.** Every Ground mechanism this bead used to specify itself has its owner at M5: admission and sealing `ground.ingest` (`BD-387`), the frozen prediction `ground.predict` (`BD-392`, record `N30a-31`), the scoring `ground.score` (`N30b-06`), the band `ground.band` (`BD-393`, the conformal quantile `N30a-36`, who may be given a band `N30a-37`), the synthetic rehearsal (`BD-388`) and the clock fit (`N30a-11`, `N30a-12`, `BD-389`). At M3 only the twin scene file and a telemetry converter could have run, and neither yields a band, so a split would have left an M3 bead with no Reality result and an M5 remainder with no owner. Moved to M5, this bead calls those owners and re-specifies none of them: no interim pieces remain.

## Scope

In:
- A parameterized `Habitat` digital-twin template `fixtures/scenes/arena-nexar.fscene.toml` for the arena: floor and track bounds, lane markings, obstacle fixtures, surface friction regions $\mu_{\text{floor}}$, overhead and onboard camera mount transforms, and the miniature Ackermann car's and robots' parameters, each tagged with its provenance (`measured` | `generic` | `assumed`, matching `N30a-03`). Every value is `assumed` until the partner's measurements arrive.
- An arena telemetry converter: the partner's telemetry (CSV/JSON) and camera timestamps become `.frun` episode bundles with a `frob.ground.dataset/1` manifest (`BD-387`), declaring the cell, the physical units (one per vehicle), the origin (`real` | `synthetic`) and the `private` flag; camera and telemetry clocks are aligned by the clock fit from shared marks (`N30a-11`, `BD-389`), and aligned instants are intervals (`N30a-12`).
- Scripted-maneuver trials whose command sequences are declared in advance (straight-line brake from a set speed, step steer, constant-radius circle): the twin, driven by the steered baseline `N14b-07` or by the declared command sequence, predicts trajectory, stopping distance and yaw rate; the prediction is frozen through `ground.predict` before the trial's sealed data is read. Assumption (stated, not verified): the partner drives its cars with the declared command sequence, or with the steered baseline `N14b-07` running on its own hardware under the same `ControllerId`; a trial run under any other controller belongs to a different cell (ADR-GROUND-02) and is never scored against this twin's prediction.
- Ingest through `ground.ingest`, scoring through `ground.score` (`N30b-06`), and split-conformal reality bands through `ground.band` per calibrated cell, with empirical coverage verified on held-out runs and the out-of-cell refusal.
- An arena fixture added to `BD-388`'s catalogue as an entry of its own beside its fifteen, which are unchanged (planted friction offset and camera latency, with their planted values and expected recoveries), so that CI exercises the whole path offline; its results read `synthetic` for life.
- E2E script `scripts/e2e/wm_nexar_arena_ground.sh`.

Out: any actuator, motor-driver or network bridge to the partner's vehicles (permanently forbidden by the `N30a-01` firewall); building physical rigs A–F (`WP-69`); the `frob-ground` crate and verbs themselves (`N30a-01`, `N30a-02`, `BD-387`, `BD-392`, `BD-393`, on which this bead depends); closed-loop predictions with world-model heads in the twin, which need rendered pixels and are `UWM-10`'s (M6): it runs `wm.rollout` on this bead's twin scene and freezes those predictions through the same `ground.predict` path; the KILL-BAND decision (`N30b-18`) and the dataset questions OPEN-GROUND-1 (`N30b-25`) and OPEN-GAUNT-1 (`N38b-26`).

## Technical approach

1. **Twin geometry and the cell (`arena-nexar.fscene.toml`):**
   - Every arena parameter carries its provenance (`measured` vs `generic` vs `assumed`, `N30a-03`): floor dimensions, track centreline, fiducial landmark positions (scale witness), surface friction calibration patches, the miniature Ackermann vehicle `(L, w, mass, delta_max)`, and camera extrinsics and latency.
   - The cell is `BD-393`'s cell key, declared at ingest (`BD-387`): design, the set of physical units, controller identity (`N14b-07`'s `ControllerId` or the declared command sequence), firmware, surface class, task family and the envelope box over recorded conditions (`[v_min, v_max]`, `[mu_min, mu_max]`, `[lux_min, lux_max]`). The bead defines no second cell type.

2. **Ingest, frozen predictions, scoring and temporal integrity (`BD-387`, `BD-392`, `N30a-31`, `N30b-06`):**
   - The order is ingest → predict → score → band. Each trial's bundle is ingested first (`ground.ingest`, `BD-387`), which seals its `validation` or `holdout` part; `ground.predict` names that dataset.
   - For each trial, the twin's predicted metrics enter `frob ground predict --dataset <id> --part validation|holdout --cell <cell> --model <id> --scene <id> --task <id> --metric <name>:<level>… --decision <spec> --study fixed-n:<n>|anytime --key <k> --json` before the trial's sealed chunk is read; the record's ledger sequence precedes the first read of the sealed chunk (INV-GROUND-03).
   - `ground.score` (`N30b-06`, `frob ground score <prediction> --key <k> --json`) then opens the sealed part once, scores the frozen prediction and retires a holdout; only a scored prediction moves a status (`N30a-02`).
   - A read of sealed data with no frozen prediction, or a prediction changed after freezing, is refused by the owner with `FROB-REF-883` (repair: register a new version). Pooling synthetic with real data is refused with `FROB-REF-814`.

3. **Reality bands (`BD-393`, `N30a-36`, `N30a-37`):**
   - Nonconformity scores $s_i = |y_i^{\text{real}} - \hat{y}_i^{\text{sim}}|$ per cell (stopping-distance error in metres, cross-track error in metres, yaw-rate error); `ground.band` returns the $\lceil (n+1)(1-\alpha) \rceil$-th smallest residual at miscoverage $\alpha$ (default `0.10`), infinite when that index exceeds $n$ (`N30a-36`):
     $$q_{1-\alpha} = s_{(\lceil (n+1)(1-\alpha) \rceil)}$$
   - Empirical coverage is verified on held-out runs: the band computed on the cell's calibration runs is checked on its holdout runs (each scored once through `ground.score`), and the fraction of held-out residuals at or below $q_{1-\alpha}$ is reported with its exact binomial interval beside the nominal $1 - \alpha$.
   - The exchangeable unit is the vehicle, not the episode (`N30a-37`): an across-units band at 90% needs at least nine calibrated vehicles of one design under one controller, firmware, surface and task family; with fewer, a band is given only within the measured units, and it says so.
   - On real data inside the cell, the status moves `no-claim` → `candidate(cell)` → `calibrated(cell, n, level)` only through a scored frozen prediction (`N30a-02`), with the three authorization flags `false`. Outside every calibrated cell's envelope (speed above `v_max`, an uncalibrated wet surface), `ground.band` refuses with `FROB-REF-889` and the reality line reads `no-claim`. On the synthetic rehearsal the status is `synthetic`.

4. **Arena rehearsal (the added `BD-388` fixture):** the truth simulator with planted friction offset and camera latency emits arena-shaped bundles of origin `synthetic`; the fitting side must recover the plants without reading them, and every result reads `synthetic`.

## Acceptance criteria

- [ ] `fixtures/scenes/arena-nexar.fscene.toml` loads with explicit `measured`/`generic`/`assumed` provenance tags, every value `assumed` until measured, and a cell declared in `BD-387`'s form.
- [ ] The telemetry converter produces `frob.ground.dataset/1` bundles that `ground.ingest` admits; camera and telemetry clocks are aligned by `BD-389`'s clock fit, and a bundle with inverted timestamps is refused by the owner.
- [ ] Every trial's bundle is ingested before its prediction, every prediction is frozen through `ground.predict` before its sealed data is read and scored through `ground.score`; a post-hoc edited prediction or a sealed read without a frozen prediction is refused with `FROB-REF-883`.
- [ ] `ground.band` on arena residuals reproduces the exact finite-sample order-statistic quantile on a hand-calculated fixture (`n = 19, alpha = 0.10 => ceil(20 * 0.90) = 18th` order statistic exact), and the held-out coverage check reproduces its known answer.
- [ ] On real arena data, queries inside the cell report `reality: calibrated(cell, n, level)` with all three authorization flags `false`; queries outside the cell are refused with `FROB-REF-889` and read `no-claim`; on the rehearsal every status reads `synthetic`, never `calibrated`.
- [ ] Private arena media exports obey `FROB-REF-518` (`--redact-private` strips raw video frames and host paths).
- [ ] `scripts/e2e/wm_nexar_arena_ground.sh` runs the full twin → ingest → freeze → score → reality band → held-out coverage → out-of-cell refusal workflow end-to-end and logs `STD-E2E` NDJSON.

## Test plan

### Unit tests
`cargo test -p frob-worldmodel --test arena_ground`:
- `arena_twin_manifest_parses_and_reports_provenance_shares`: verifies `arena-nexar.fscene.toml` loads and reports exact `measured`/`generic`/`assumed` shares.
- `arena_telemetry_converter_writes_admissible_bundles`: a synthetic telemetry CSV with two vehicles gives two physical units, origin `synthetic`, and a manifest `ground.ingest` admits; swapped timestamps are refused.
- `conformal_reality_band_exact_order_statistic_n19`: 19 calibration residuals `[0.01, 0.02, ..., 0.19]` at $\alpha = 0.10$ yield the exact 18th order statistic `0.18 m` (not `0.17` or `0.19`) from `ground.band`.
- `held_out_coverage_known_answer`: with the band $q = 0.18$ m of the fixture above, held-out residuals `[0.05, 0.10, 0.17, 0.18, 0.25]` give coverage 4/5 = 0.8 (a residual equal to $q$ is covered), reported with its exact binomial interval.
- `frozen_prediction_rejects_post_hoc_edit_or_backdated_capture`: negative control — a prediction changed after freezing, or a sealed read before `ground.predict`, is refused with `FROB-REF-883`.
- `out_of_cell_query_refuses_889_and_reads_no_claim`: speed above `v_max` gives `FROB-REF-889` and `reality: no-claim`.
- `rehearsal_never_reads_calibrated`: the arena rehearsal's bands read `synthetic` (INV-GROUND-06); pooling it with a real bundle is refused with `FROB-REF-814`.
- `across_units_band_needs_nine_vehicles`: eight calibrated vehicles give no across-units band at 90% and a within-units band labelled as such.
- `reality_band_never_sets_authorization_flags_true`: asserts `execution_authorized == false`, `hardware_safety_signoff == false`, `sim_to_real_certified == false`.

### End-to-end script and logging
`scripts/e2e/wm_nexar_arena_ground.sh` (header: `bead=UWM-06 milestone=M5 labels=worldmodel,ground seed=1 needs=cpu plants=post-hoc-edit,backdated-capture,out-of-cell,private-frames`): runs the arena rehearsal by default, and live partner arena telemetry when `FROB_NEXAR_ARENA_DATA` is set. Steps, in this order: `twin` (load the scene, log provenance shares); `ingest` (the converter's bundles through `frob ground ingest <bundle> --design d:… --task-family tf:… --key <k> --json`); `predict` (the twin's predictions for each scripted maneuver through `ground.predict --dataset <id>` with its `--key`, before the sealed part is read); `score` (`frob ground score <prediction> --key <k> --json` for each frozen prediction); `band` (`frob ground band --cell <c> --metric stopping_distance_m --level 0.90 --json` inside the cell, and outside it through `e2e_expect_refusal FROB-REF-889`); `coverage` (the held-out coverage with its interval, `e2e_metric … --observe`); `reality` (asserts `synthetic` on the rehearsal, `calibrated(...)` only on real data); `controls` (the tampered prediction and backdated capture through `e2e_expect_refusal FROB-REF-883`; a private export with raw frames through `e2e_expect_refusal FROB-REF-518`). Every step logs its inputs by digest (scene digest, bundle digests, prediction record hashes, cell key) and its outcome; NDJSON per `STD-E2E` to `target/e2e-logs/wm_nexar_arena_ground/<utc>.ndjson`.

### Known answers and negative controls
Known answers: $n = 19, \alpha = 0.10 \Rightarrow k = \lceil 20 \times 0.90 \rceil = 18$th order statistic exact; held-out coverage 4/5; outside-cell status `no-claim`; rehearsal status `synthetic`; all three authorization flags `false`. Negative controls: post-hoc edited prediction (`FROB-REF-883`); backdated capture timestamp (refused); out-of-cell query claiming `calibrated` (`FROB-REF-889`); synthetic pooled with real (`FROB-REF-814`); private arena export with raw frames (`FROB-REF-518`). Determinism: D0 for conformal math and cell containment, D2 for twin rollouts.

## Considerations

- Never conflate the rehearsal with real arena calibration: every synthetic run reads `synthetic` in its `ClaimProduct` and never claims real coverage until actual partner arena telemetry is ingested.
- Respects `N30a-01`'s file-in/file-out firewall: zero network sockets or actuator bridges to physical robots, permanently.
- Arena telemetry (paired twin and floor runs of the same vehicles), not dashcam clips, is the candidate this bead offers to OPEN-GROUND-1 (`N30b-25`): dashcam clips have no simulated twin to pair with. The owner's choice of which real dataset enters the Reality lane first is OPEN-GAUNT-1 (`N38b-26`).
- A partner arena with fewer than nine vehicles of one design gives within-units bands only (`N30a-37`); the band never speaks for a vehicle that was not measured.
- Closed-loop world-model heads in the twin are `UWM-10`'s; their predictions use this bead's scene and cell and enter the same `ground.predict` path. Whether rendered arena frames resemble the arena's real camera frames is `UWM-09`'s question.
- Private arena media leave only through `wm.export-audit` (`UWM-02`), which is not a second export door: the platform's one export door with its licence check is `N37-18` (`FROB-REF-733`).

## References

`N30a-01`, `N30a-02`, `N30a-03`, `N30a-11`, `N30a-12`, `N30a-31`, `N30a-36`, `N30a-37`, `BD-387`, `BD-388`, `BD-389`, `BD-392`, `BD-393`, `N30b-06`, `N30b-18`, `N30b-25`, `N38b-26`, `N14b-07`, `N37-18`, `WP-68`, `UWM-10`, `UWSP-04`, `NWM-REF` (`FROB-REF-518`), `STD-E2E`, `STD-TEST`.
