+++
[[row]]
id = "KA-497"
carrier = "BD-119, N20b-09, N20b-10, N20b-12"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::causal_policy_five_leaks"]
+++

# KA-497: Causal-policy test on the reference actor and every baseline controller

- **Section:** §20.15, §20.20
- **Owner gate:** `GATE-SENS-12`
- **Tier / sites:** `G3` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-119, N20b-09, N20b-10, N20b-12
- **Stated truth:** Wherever the delivered-observation digests of a world and its twin agree, the command digests agree
- **Negative control:** Each of five planted leaks fails: a privileged state channel wired into the actor; a reset mask that lets history cross an episode boundary; a sensor read at its current value instead of its delivered packet; a curriculum parameter passed as an observation; a noise stream keyed so that a hidden parameter shifts the draws of a visible sensor

## Derivation

Exact command-digest equality whenever delivered-observation digests match between twin worlds (`GATE-SENS-12`). All five planted information-leak mutants must fail.
