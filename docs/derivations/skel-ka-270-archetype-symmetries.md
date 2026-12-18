+++
rows = ["KA-270"]
carrier = "BD-102, N14a-11, BD-109, N14b-02, N14b-03, N14b-04, N14bp1-01, BD-246, N13-22"
+++

# Skeleton Known Answer `KA-270` (`skel-ka-270-archetype-symmetries`)

- **Section:** §14.10
- **Owner gate:** GATE-MARROW-03
- **Tier / sites:** `G1` · host
- **Due:** `M1`
- **Carrying beads:** BD-102, N14a-11, BD-109, N14b-02, N14b-03, N14b-04, N14bp1-01, BD-246, N13-22

## Case and Truth

- **Case:** Gamma_mech as built for the 18 archetypes before sensor mount (snake-crawler element OPEN/blocked pending N14bp1-01 decision)
- **Truth:** C2xC2 (5), D6/C6, D8/C2, C2 (6), D3, D4, C2x(C3/D3), trivial, snake-crawler printed C2 reversal (blocked until N14bp1-01 resolved)
- **Negative control:** The 24 planted asymmetries of GATE-MARROW-03 must remove the expected symmetry generators (BD-102, N14a-11, BD-109, N14b-02..04, N14bp1-01, BD-246, N13-22)

## Derivation

Open element (`snake-crawler`, `N14bp1-01`): printed cell is $C_2$ under head-to-tail reversal; hand derivation finds sagittal mirror ($C_2 \times C_2$ if palindromic, sagittal $C_2$ if actuator sits on child side). Fail-closed while open: `snake-crawler` is reported `blocked` and `KA-270` does not pass until amended; the other 17 archetypes are reported individually.
