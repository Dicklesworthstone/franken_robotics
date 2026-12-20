+++
rows = ["KA-563"]
tests = ["frob-gait::conformance::n22a_34_uniform_bar_simultaneous_lcp_rests_without_rocking", "frob-conformance::reflex_fixture_pack::pack_bar_beta_sweep"]
carrier = "N22a-34, N22a-35, N22a-39"
+++

# Reflex Known Answer `KA-563` (`reflex-ka-563-simultaneous-bar`)

- **Section:** §22.9, §22.16
- **Owner gate:** GATE-GAIT-02
- **Tier / sites:** `G1` · referee, strict
- **Due:** `M4`
- **Carrying beads:** N22a-34, N22a-35, N22a-39

## Case and Truth

- **Case:** Flat bar mass m, gyration radius k on supports at +-a (beta = a^2/k^2; uniform bar at +-l/3 has beta = 1/3) arriving at speed v
- **Truth:** Coupled: impulses m*v/2 each, rest. Ordered: first m*v/(1+beta), second approaches at 2*beta*v/(1+beta), first leaves at v/4 (beta=1/3) retaining 1/16 KE; J_1 M^-1 J_2^T = (1-beta)/m; beta >= 1 gives rest
- **Negative control:** Solver forcing sequential impact order reports rocking (v/4 departure, 1/16 KE) on coupled flat impact (N22a-34, N22a-35, N22a-39)

## Derivation

Uniform bar ($\beta = a^2/k^2 = 1/3$): coupled impulses $mv/2$ each ($1\,\text{N}\cdot\text{s}$ at $m=2, v=1$); ordered impulses $mv/(1+\beta) = 3mv/4 = 1.5\,\text{N}\cdot\text{s}$ then $0.75\,\text{N}\cdot\text{s}$, second end approaches at $2\beta v/(1+\beta) = v/2 = 0.5\,\text{m/s}$, first end departs at $2\beta(1-\beta)v/(1+\beta)^2 = v/4 = 0.25\,\text{m/s}$ carrying $(1/4)^2 = 1/16$ of initial KE; coupling term $J_1 M^{-1} J_2^\top = (1-\beta)/m = 1/3\,\text{kg}^{-1}$; mass-norm velocity gap $\sqrt{m}v/4 = \sqrt{2}/4 = 0.353553$. DESIGN tolerance proposal: $10^{-9}$ relative on `strict`.
