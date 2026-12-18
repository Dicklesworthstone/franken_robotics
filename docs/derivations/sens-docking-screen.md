+++
pilot = "PILOT-PT-15"

[[row]]
id = "KA-504"
carrier = "BD-190, N20b-14, BD-030"
tests = ["frob-conformance::registry_ka_sens::boundary_and_rerun_flags", "frob-conformance::docking_screen_65536"]
+++

# KA-504: Docking boundary screen of 65,536 cases in three arithmetics

- **Section:** §20.16, §20.21
- **Owner gate:** `GATE-SENS-13`
- **Tier / sites:** `G1` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `FACT` · `M3`
- **Carrying bead(s):** BD-190, N20b-14, BD-030
- **Stated truth:** The exact integer kernel gives no error and identical bytes on every device; a guard band with exact fallback gives no final error
- **Negative control:** Unguarded single precision: 452 false admissions and 23,438 false exclusions (FACT from a planning pilot; re-run before the gate cites it)

## Derivation

FACT row backed by `PILOT-PT-15` (65,536-case boundary screen on M5 Ultra Metal and RTX 4090 CUDA, re-run owner `BD-030`): exact integer kernel gives 0 errors across all devices, guarded fallback gives 0 final errors, and unguarded `f32` gives 452 false admissions and 23,438 false exclusions. Remains `obligation: rerun` until `PILOT-PT-15` reaches status `reproduced`.
