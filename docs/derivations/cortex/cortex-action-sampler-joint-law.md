+++
rows = ["KA-982"]
carrier = "N23b-29, N23b-30"
+++

# Cortex Known Answer `KA-982` (`cortex-action-sampler-joint-law`)

- **Section:** §23.25
- **Owner gate:** GATE-CORTEX-18
- **Tier / sites:** `G1` · host, lockstep
- **Due:** `M2`
- **Carrying beads:** N23b-29, N23b-30

## Case and Truth

- **Case:** Joint law of sampled actions (rule P-12): pairwise sign agreement across channels, consecutive decisions, and neighbouring worlds at N = 10^5
- **Truth:** Sign agreement within 0.5 +- 0.005 at N = 10^5 and standardized covariance < 4/sqrt(N); fixed-phase Box-Muller (0.167245 turn) gives 1 - 2*0.167245 = 0.665510
- **Negative control:** Planted linear-phase sampler with adjacent-channel sign agreement 0.665510 is rejected (GATE-CORTEX-18; N23b-29, N23b-30)

## Derivation

Independent sign agreement is $1/2 \pm 0.005$ at $N = 10^5$ with standardized covariance $< 4/\sqrt{N}$. A linear-phase Box-Muller cosine advancing by $\Delta\phi = 0.167245$ turns between draws has exact sign-agreement probability $1 - 2(0.167245) = 0.665510$.
