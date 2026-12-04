# ADR-WM-06: Offline Render Sets Are Synthetic Datasets, Never Observations (`UWM-12`)

- **Status:** Accepted
- **Date:** 2026-12-03
- **Owner:** `frob-worldmodel` (`UWM-12`, `WP-83`)
- **Cross-references:** `ADR-SENS-01`, `ADR-SENS-06`, `ADR-HAB-04`, `INV-HAB-02`, `NONGOAL-01`, `ADR-WM-01`, `ADR-WM-05`, `NWM-REF` (`FROB-REF-519`), `UWM-02`, `UWM-08`, `UWM-09`, `UWM-10`

## Context

Open-loop world-model evaluation requires counterfactual video clips with exact physical labels that real dashcam corpora cannot supply:

- `UWM-02` latent probes need exact, zero-noise kinematic labels across chosen operating points (speed, curvature, deceleration, TTC) without GNSS/IMU drift or nuisance confounding.
- `UWM-08` interchange interventions need minimal pairs differing in exactly one physical or nuisance factor (`speed_scale`, `brake_ax`, `ttc` vs. `sun_elevation`, `fog_density`, `surface_look`, `actor_skin`).
- `UWM-09` domain-gap gates need a synthetic render set to quantify the representation gap against real clips at M2, well before the M6 policy RGB camera (`N20a-28`).

Without a hard architectural boundary, offline rendered frames could be mistaken for simulator observations, coupled into habitat meshes, overclaimed as photorealistic evidence, or silently wired into closed-loop control.

## Decision

Offline render sets produced and imported by `wm.render-set` (`frob_worldmodel::renderset`) are governed as **synthetic, content-addressed datasets (`frob.wm.renderset/1`, `DatasetScope::Synthetic`)**, strictly separated from simulation, sensing, habitats, and control. Four binding **"is not"** rules hold unconditionally:

1. **A render set is NOT an observation (`ADR-SENS-01`).**
   Observations in FrankenRobotics never come from a renderer or a viewer. Nothing in simulation (physics, sensors, policies, controllers, or shields) reads a render set, `frob-worldmodel` depends on no sensing, control, or simulation crate and exposes no observation-returning API, and a render set never enters a model identity. Every manifest and verb envelope records `"is_data_not_observation": true` and `"execution_authorized": false`.
2. **A render set touches NO habitat (`INV-HAB-02`).**
   `INV-HAB-02` governs habitat and model-identity results. Render-set scenes and procedural kit assets (`fixtures/wm/renderset/`) are isolated offline evaluation artifacts and are never used as a habitat's visual or collision mesh.
3. **A render set claims NO photorealism (`NONGOAL-01`).**
   Render sets make zero claim of photorealism or sim-to-real equivalence (`"sim_to_real_certified": false`). How close rendered clips lie to real driving clips in latent space is an empirical measurement left strictly to `UWM-09`'s domain-gap gate, never an assumption.
4. **A render set decides NOTHING about closed-loop pixel sources (`N19b-23`, `N19b-24`, `N19bp2-01`, `UWM-10`).**
   Feeding pixels to a policy at every control tick remains the owner's separate M3–M6 architecture decision (choosing among `N20a-28`, an explicitly verified deterministic rasterizer exception, or a formally amended external-camera lane). Render sets provide only early open-loop diagnostic evidence and reproducibility measurements (`bytes_reproducible_same_host`, `bytes_reproducible_cross_platform`, `pose_identity_bytes`).

### Additional Operational Rules

- **Strict import checks (`FROB-REF-519`):** `wm.render-set --mode import` and `--mode check` enforce the six checks in exact order (`frame-count`, `label-misaligned`, `missing-identity`, `asset-licence`, `digest-mismatch`, `pair-noise-floor`), join all admitted asset licences into the `DatasetScope::Synthetic` `WmMark`, and refuse any `f3d` frame drawn by `source-fallback`.
- **Subprocess isolation (`cargo = "never"`):** Any browser-based Three.js or FrankenThreeD rendering remains strictly outside the Cargo build graph; Rust reads only bounded raw RGBA8 frames (`frob.wm.rawframe/1`, header `<= 4 KiB`, exact `width * height * 4` payload) and needs no image-decoding crate.

## Consequences

- Teams obtain exact-label, single-factor counterfactual datasets at M2 to drive `UWM-02`, `UWM-08`, and `UWM-09` without blurring the airlock between offline world-model evaluation and closed-loop robotics simulation.
- Any attempt to treat a render set as live sensor input, drop asset licences, skip reproducibility verification on pairs, or silently fall back on `f3d` fails closed with `FROB-REF-519`.
