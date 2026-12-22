+++
rows = ["KA-682"]
pilot = "PILOT-PT-01"
carrier = "N28a-06, BD-042, BD-100"
+++

# KA-682: atelier-a08-stance (§28.4, §28.22)

- **Owner gate:** `GATE-ATEL-02` | **Due:** `M1` | **Tier:** `G1` | **Label:** `FACT: planning pilot BD-042 stance enumeration (11,520 cases; to be re-run before a gate cites it)`
- **Case:** A-08: stance enumeration over 2,304 bodies x 5 load states
- **Truth:** 11,520 of 11,520 classifications agree with exact classifier; equal passive springs at half-width 1/4 m give (175, 115, 85, 25) N
- **Negative control:** Support-polygon-plus-total-capacity screen accepts 1,596 bodies the exact classifier rejects (N28a-06, BD-100)

BD-042 reproduced both parts from `mor/repro/P01-results.json` in the
[reproduction archive](../../planning/astra-10x-reproduction.zip).
`PILOT-PT-01` covers the 11,520 states and 1,596 false approvals.
`PILOT-PT-02` covers all four spring loads, including the 15 N excess at the first foot.
Both records cite the same bundle, `sha256:2d9a11b6b911697fe5819e9aaaef08502ec256e5571508a2bc6867d5578fa95f`.
The [stance rerun](../pilots/P01-stance.md) records both archive revisions.
