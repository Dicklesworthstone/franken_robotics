# ADR-WS-12: FrankenSim's `fs-runtime` Is the Contact Engine of the M1 Referee

**Status:** Accepted
**Date:** 2026-12-21
**Beads:** `RC2-01` (the adapter), `RC2-12` (contact settings against closed forms), `BD-079`, `BD-080`, `N33a-11` (feature groups), `N33a-15` (admission)
**Decision Owner:** Project owner (Jeffrey), who delegated the open reality-check decisions to the session `AmberForest` on 2026-12-21

## Context

The plan was written against FrankenSim `483d09c682` (read 2026-11-21). It describes a contact solver limited to 21
contacts that takes its contact set from the caller, and it therefore has this project write contact generation, a
contact step, warm starts and a commit fence before any robot can stand on the ground (`BD-079`, `BD-080` and the
Beads behind them).

`franken-stack.lock` now pins FrankenSim `a6633996db`. At that revision:

- `crates/fs-runtime`, with its `robotics-world` and `robotics-import` features, is a complete multi-body contact
  world: collision detection, friction cones, several solvers, joints, actuators, sensors, and MJCF and URDF loading.
  Neither the plan nor any Bead filed before 2026-12-21 names it.
- It has no total contact limit of 21. It takes up to 65,536 bodies (`MAX_SWEEP_ITEMS`), and for one pair of bodies it
  keeps 8 support points (`max_contacts_per_pair`) and counts the ones it merges into them. `fs-contact`'s
  `MAX_CONTACTS`, now 256, belongs to a different solver that this engine does not use.

Prototype runs at that pin on 2026-12-21 (a scratch test on one Mac, not a citable record):

- A standing quadruped stepped at 14,081 steps per second on one core.
- Sixteen worlds of four body types stepped in one batch gave the same bits as the same worlds stepped alone.
- With default settings the engine gives confident wrong answers. A box sliding at 45 degrees from 2 m/s at
  friction 0.8 stops after 0.360 m with the default pyramidal cone; the formula gives 0.255 m and the elliptic cone
  0.254 m. A wheel climbs a 20 mm lip at any friction when the lip has a sharp edge.
- Two more traps give no error at all. A pair of shapes the engine cannot collide is skipped, and only a counter rises.
  An MJCF keyframe's world pose for a floating body is added to the body's start pose, so a box meant to start at
  0.05 m started at 0.10 m. The adapter has to refuse the first and convert the second.

## Decision

1. **The M1 referee steps contact with `fs-runtime`, behind the airlock crate `frob-fsim`.** `RC2-01` builds the
   adapter. No other crate names an `fs-runtime` type.
2. **Contact settings are part of the result.** Friction cone, solver, step, edge radius and compliance are named in
   every record, never left at an engine default. `RC2-12` checks them against closed forms, and no comparison of
   designs is reported before the settings it uses have passed.
3. **`BD-080` no longer writes a contact step.** It keeps what `fs-runtime` does not give: the typed capacity refusal,
   the refusal of unsupported pairs, the sampled continuous-collision audit, and its stand and drop fixtures. It builds
   on `RC2-01`.
4. **`BD-079` keeps its scope and leaves the path to M1.** Its CPU `f64` primitives are what the batched tiers are
   checked against. Its pair distances become an independent check of `fs-runtime`, which is worth more than a second
   use of the same code.
5. **`fs-runtime` joins the `referee` group** of `frob-fsim` and needs its own admission record like every other
   FrankenSim crate. This ADR admits nothing.
6. **The engine is a referee, not the truth.** What may be claimed from it is what `RC2-12` (closed forms) and `RC2-37`
   (comparison with MuJoCo, out of process) support.

## Rejected alternatives

- **Write the contact step here, as the plan says.** It duplicates an engine the project already pins and compiles,
  and it puts every robot demonstration behind that work.
- **Wrap `fs-contact` alone.** Its step still needs a contact set, warm starts and time stepping from the caller.
- **Use MuJoCo as the referee.** `ADR-GAUNT-04` keeps foreign engines out of the product. MuJoCo stays a development
  oracle, out of process.

## Revisit when

- `RC2-12` finds no settings that pass the closed forms at a usable step; or
- a design family needs contact that `fs-runtime` refuses; or
- a FrankenSim pin move changes an `RC2-12` value beyond its stated tolerance.
