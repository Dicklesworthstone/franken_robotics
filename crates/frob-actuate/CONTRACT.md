# Crate Contract: `frob-actuate`

Layer 2, Rank 1 — Compute plane — Tier Solid (`N15a-01`, §15.1, §15.2, §15.14, §34.2, §0.2; scope cap 12,000 lines of Rust including tests, scope conversation at 115%).

## Purpose

`frob-actuate` is the Sinew crate for actuators, transmissions, batteries, thermal limits, and power. It owns:

- the actuator, battery, and transmission cards (`.fcard`) with per-field provenance and uncertainty (`BD-069`);
- the model ladder `L0` to `L4` (`N15a-04`) and power-invariant dq current conventions (`N15a-02`);
- port-Hamiltonian referee elements (`N15a-05`, `N15a-06`) reusing FrankenSim laws (`fs-em`, `fs-thermal`, `fs-tribo`, `fs-control`, `fs-phs`) solely through the airlock `frob-fsim` (`BD-068`), and re-derived host reference arithmetic for batched tiers (`N15a-07`);
- per-element and composite port energy accounting (`PortBalance::close`, `BD-076`);
- stiction, backlash, frozen-bound, and rotor-elimination solve row descriptors (`N15a-08`, `N15a-09`, `N15b-08`, `N15a-17`);
- power bus and battery dynamics (`BD-075`, `OPEN-SINEW-4`);
- static preflight functions (torque/speed/voltage envelope, thermal equilibrium and runaway tangency, bus ceiling) called by analysis A-11 and design preflight stage 6 (`N15a-14`, `N15a-15`, `N15a-16`, `BD-072`, `BD-073`, `BD-074`).

Its read verbs (first milestone M1) are `actuator.list`, `actuator.show`, `actuator.check`, `actuator.envelope`, `actuator.thermal`, and `actuator.bus`. Because `frob-actuate` sits at layer 2, rank 1, it may depend only on layer 0 (`frob-core`, `frob-fsim`) and layer 1 (`frob-lie`, `frob-algebra`, `frob-kir`), and never on `frob-design` or `frob-model` (later ranks of layer 2); card-to-joint binding lives in `frob-model` (`N15a-03`).

### Architecture decisions

| Decision | Statement | Implementing bead(s) |
|---|---|---|
| `ADR-SINEW-01` | The card is the unit of actuator knowledge: immutable, content-addressed, with provenance on every field, and no actuator physical constant in code. | `BD-069` (enforced from scaffold by `N15a-01` `no_constants_in_code`) |
| `ADR-SINEW-02` | Stiction and backlash are rows of the solve, not forces computed before it. | `N15a-08`, `N15a-09` |
| `ADR-SINEW-03` | Row bounds are frozen within a solve. | `N15a-08`, `N15a-09` |
| `ADR-SINEW-04` | Winding resistance and magnet flux depend on temperature from L2 upward, and the static thermal check uses the temperature-dependent law at every level. | `N15a-14`, `BD-072` |
| `ADR-SINEW-05` | Three-phase machines are written in power-invariant dq coordinates, and a card must state its current convention. | `N15a-02` |
| `ADR-SINEW-06` | A transmission loses energy in every quadrant. | `N15a-17` |
| `ADR-SINEW-07` | Stiff electrical and thermal states take implicit rational updates on the batched tiers, and slow states step on rational clocks. | `N15a-07` |
| `ADR-SINEW-08` | Thermal state starts from a duty history, not from ambient. | `N15a-15` |

## Inputs

- Actuator, battery, and transmission cards (`.fcard`) carrying typed SI quantities with per-field provenance and uncertainty (`BD-069`).
- Typed port inputs (`PortInputs`): electrical (`ElecPort { v: Voltage, i: Current }`), mechanical shaft (`ShaftPort { torque: Torque, omega: AngularVelocity }`), thermal (`ThermalPort { t: Temperature, q_dot: Power }`), and information-only signals (`SignalPort<M>`). All physical quantities use `frob_core::qty` types; no bare `f64` crosses any public function signature (rule L-6).
- Strictly positive exact rational step duration `RationalSeconds` wrapping `frob_core::perf::workload::Rational`.
- Names of motor, gear and battery cards for a run, and the bytes of the files among them (`card::run`, `RC2-16`). Each used field states a value, an uncertainty and its provenance; a missing or unknown field is refused by name and never filled in. The six cards of the catalogue in `assets/cards/` are generic.

## Outputs

- `card::run::Cards::on` gives each driven joint the plain numbers of its motor (`frob_core::motor`), as those of the direct-current motor that draws the same power, and lists the joints that stay ideal.
- Instantaneous port power in watts via `PowerPort::power_in(&self) -> Power`, signed positive into the component across electrical, shaft, and thermal ports (`SignalPort<M>` carries zero power and does not implement `PowerPort`).
- Closed per-step energy balances (`PortBalance`) computed solely through `PortBalance::close` and composed across element networks through `PortBalance::compose`: `residual = Σ work_in - d_stored - dissipated - heat_to_ambient`.
- Updated component state and nonnegative stored energy `H(x) -> Energy` through `Component::step` and `Component::stored_energy`, plus static envelope, thermal, and bus feasibility results added by downstream Sinew beads.

## Invariants

- **INV-SINEW-01:** Every element is passive: its dissipation is nonnegative in all four quadrants of every port.
- **INV-SINEW-02:** The port energy balance of every element closes each step to a recorded residual.
- **INV-SINEW-03:** Entropy production of every thermal node is nonnegative each step.
- **INV-SINEW-04:** State of charge stays in its bounds; exhaustion is an event and is never clipped.
- **INV-SINEW-05:** Row bounds are constant within a solve, and every row potential is convex.
- **INV-SINEW-06:** A card's content hash covers every field, its provenance and its uncertainty; an override creates a new hash.
- **No actuator constants in code (`ADR-SINEW-01`):** No numeric literal with a physical unit appears in `src/` outside `src/reference/` test vectors and the mathematical constants `0`, `1`, `2`, `1/2`, `sqrt(2)`, and `sqrt(3)`; every physical parameter comes from a card field with provenance.
- **Workspace hygiene (L-1, L-6, L-7):** Layer 2 rank 1 (never depends on `frob-design`, `frob-model`, or higher layers); zero `unsafe` (`#![forbid(unsafe_code)]`); zero stdout/stderr printing (L-7); zero bare `f64`/`f32` physical quantities in public signatures (L-6).
- **No double-counted dissipation (`CX-142`):** A dissipating element records its internal loss in `PortBalance::dissipated` and never also as negative `work_in[THERMAL_PORT_INDEX]`; its assigned thermal node records the same joules as positive `work_in[THERMAL_PORT_INDEX]`, so internal loss and thermal port work cancel in `PortBalance::compose`.

## Refusals

At the scaffold (`N15a-01`), no refusal code is raised yet (and `contract.toml` keeps `refusals = []` until each mechanism bead registers its code in `registries/refusals.toml`). The seven Sinew refusals owned by this crate (§15.13) are:

- `FROB-REF-130`: A card or transmission that is not passive: loss negative in some quadrant, efficiency above one, or torque and back-EMF constants inconsistent beyond the stated uncertainty. Returned with the refusal: the quadrant and the power created.
- `FROB-REF-131`: A required operating point outside the torque, speed and voltage envelope. Returned with the refusal: the point, the envelope boundary, and the gear-ratio or card edit that admits it.
- `FROB-REF-132`: No stable thermal equilibrium at a required operating point, or an equilibrium above a limit. Returned with the refusal: the equilibrium or the margin to the tangency; the largest sustainable load.
- `FROB-REF-133`: Peak demand above the bus ceiling E²/(4·R). Returned with the refusal: the ceiling, the demand, and the battery or harness edit that admits it.
- `FROB-REF-134`: A card without a current convention, or with conventions that disagree. Returned with the refusal: the fields in conflict.
- `FROB-REF-135`: Power requested from an exhausted battery, or state of charge driven outside its bounds. Returned with the refusal: the step and the energy short.
- `FROB-REF-136`: A row option the requested tier does not carry. Returned with the refusal: the tiers that carry it.

## Determinism class

- `D0` (Exact) for structural passivity checks, exact rational step durations (`RationalSeconds`), and exact card canonicalization.
- `D2` on one platform for `f64` closed-form static functions using FrankenSim's deterministic elementary functions.
- Batched kernels inherit the determinism class of their execution backend.

## Evidence class of outputs

`Estimated` unless every consumed card field has provenance `measured` (card values are `Estimated` unless calibrated, and a `datasheet` field is still `Estimated`); when all consumed fields are `measured`, outputs reach `Tested` and never higher (`Certified` and `Proved` remain restricted to doorway crates).

## Validity domain

- Lumped thermal nodes with constant ambient temperature and linear copper resistance temperature coefficient.
- Linear magnetics without unmodelled saturation or cogging unless the corresponding option is explicitly enabled.
- Finite SI scalar values in `frob_core::qty` and strictly positive rational step durations (`num > 0`, `den > 0`).

## Oracles

- Closed-form analytic formulas of the Sinew known-answer registry (`N15-KA`): stall torque `η·N·k_t·min(I_max, V_lim/R)`, no-load speed `V_lim/(k_e·N)`, electrical time constant `L/R`, mechanical time constant `J·R/(k_t·k_e)`, constant-resistance thermal rise `P/G`, two-pair battery current-step response, constant-current discharge time `Q/I`, and rotor hover induced power `T^(3/2)/sqrt(2·ρ·A)`.
- FrankenSim reference components (`fs-em`, `fs-thermal`, `fs-tribo`, `fs-control`, `fs-phs`) accessed exclusively through the airlock `frob-fsim` (`BD-068` / `INT-FSIM-09`).
- Negative controls at scaffold: planted upward/rank edge `frob-actuate -> frob-model` (`L-1.rank`), planted physical constant `const R_WINDING: f64 = 0.2;` (`no_constants_in_code`), planted 9-section `CONTRACT.md` (`contract.section-missing`), and compile-fail guards against bare `f64` quantities and `SignalPort` power calls.

## Known gaps

- Hysteresis, iron saturation, cogging, and ageing are omitted unless their explicit model option is enabled.
- Downstream Sinew mechanisms are intentionally out of scope of the scaffold (`N15a-01`) and live in their reserved modules: `card/` (`BD-069`), `convention.rs` (`N15a-02`), `ladder.rs` (`N15a-04`), `phs/` (`N15a-05`, `N15a-06`), `balance.rs` (`BD-076`), `rows/` (`N15a-08`, `N15a-09`, `N15b-08`, `N15a-17`), `thermal/` (`N15a-14`, `N15a-15`, `BD-072`), `envelope/` (`N15a-16`, `BD-073`), `transmission/` (`BD-074`), `bus/` (`BD-075`, `OPEN-SINEW-4`), and `reference/` (`N15a-07`).
- Common-mode model error across tiers (`RISK-32`) is mitigated downstream through provenance tracking, uncertainty randomization, card-conditional sensitivity labels, and calibration measurement (§30).
