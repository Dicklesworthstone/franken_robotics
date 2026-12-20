+++
rows = ["KA-889", "KA-890"]
tests = [
  "known_answers_delivery::ws07_and_ws08_agree_with_gate_register (N41-KA)",
  "known_answers_delivery::every_row_bound (N41-KA)",
]
+++

# GATE-WS-07 Planted Instances and Sampler Battery Band (KA-889, KA-890)

- **Allocation block:** `KA-889`–`KA-890` (`N41-KA`, `§41.5`, `§45.12`)
- **Owner gate:** `GATE-WS-07` (`KA-889`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `DESIGN` (`KA-889`); `FACT external sibling sampler` (`KA-890` — external sibling figure to be re-read at the pinned source before a gate cites it; no `reread` receipt recorded until `N41-38` re-reads at `M2`)
- **Due:** `M3` (`KA-889`, final suite part `N41-31`; build parts at `M0` via `N41-02`, sampler part at `M2` via `N41-38`), `M2` (`KA-890`, `N41-38`)

## Provenance and Pinning Rules

- **`KA-889` (`GATE-WS-07`, pinned by `N41-02`, `N41-38`, `N41-31`, `N41-KA`):** Four planted instances, each raising its named signal in 100 of 100 runs across parts at `M0` (two build rows), `M2` (sampler row), and `M3` (rare-tail suite row), with zero alarms on the clean graph in 100 runs per mode. Agrees with `GATE-WS-07` in `registries/gates.toml`. Controls: `CX-615`, `CX-620`.
- **`KA-890` (pinned by `N41-38`, `N41-KA`):** Pairwise sign-agreement frequency band `1/2 ± 0.005`; the sibling's planted linear-phase sampler measures `0.6655`. Control: `CX-621`.
