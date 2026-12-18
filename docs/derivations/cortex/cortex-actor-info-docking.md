+++
rows = ["KA-983"]
carrier = "N23b-31, N23b-32"
+++

# Cortex Known Answer `KA-983` (`cortex-actor-info-docking`)

- **Section:** §23.26
- **Owner gate:** GATE-CORTEX-19
- **Tier / sites:** `G1` · referee, lockstep
- **Due:** `M2`
- **Carrying beads:** N23b-31, N23b-32

## Case and Truth

- **Case:** Actor information contract (rule E-10): late-packet docking family, 3 ticks of 1 s, hidden gain g in {1, 2}, u_0 = 1/4 so x_1 = g/8
- **Truth:** With reward hidden no causal policy docks both worlds; with shaped reward -|1 - x_1| (-7/8 vs -3/4) delivered before tick 2, commands (1/4, 1/2, -3/4) and (1/4, 0, -1/4) dock both
- **Negative control:** Harness reporting identical verdict in both contract states is defective; all four planted leaks fail causal test in 100/100 seeds (GATE-CORTEX-19; N23b-31, N23b-32)

## Derivation

Three 1-s ticks with hidden gain $g \in \{1, 2\}$, $a = g u$, $u_0 = 1/4 \implies x_1 = g/8$, $v_1 = g/4$. With reward hidden no causal policy docks both worlds. Delivering $-|1 - x_1|$ ($-7/8$ for $g=1$, $-3/4$ for $g=2$) reveals $g$: $(1/4, 1/2, -3/4)$ docks $g=1$ at $x_3 = 1, v_3 = 0$, and $(1/4, 0, -1/4)$ docks $g=2$ at $x_3 = 1, v_3 = 0$.
