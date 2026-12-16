+++
[[row]]
id = "KA-096"
carrier = "SPEC-C-16, N10b-02"
tests = ["frob-gait::laws_c16_symmetry::s17_strata_c2xc2", "frob-gait::laws_c16_symmetry::s17_transitions_free_action"]

[[row]]
id = "KA-838"
tests = [
  "adopted_rows_host::ka_838_strata_counts (N38-KA)",
  "adopted_rows_host::ka_838_fixture_is_contact_strata (N38-KA)",
]
carrier = "N38b-40, N10b-02"
+++

# KA-838 (shared fixture with KA-096) — Contact Strata Under the Observation Subgroup (`contact-strata`)

KA-096 TARGET (N10b-02). Each nonidentity element fixes nine states
but moves every changed foot. Dropping any of the three fixed-state
terms gives 99/4 instead of 27. Dividing the raw state count by four
gives 81/4. Only the directed one-foot transitions have a free action.

- **Section:** §38.17 (owner gate `GATE-FID-09`, subsystem §13.4, construction `C-16`)
- **Tier / sites:** `G1 · host`
- **Tolerance:** `exact` (integers)
- **Label:** `DESIGN`
- **Due:** `M1`
- **Shared fixture note (`N38a-12`):** `KA-096` (construction `C-16`, registered at M1 by `N10-KA2`) shares this physical fixture `contact-strata` and derivation file. At M0 this file lists `KA-838` with the complete derivation of both groups; `N10-KA2` adds `KA-096` to front matter and sets `KA-838`'s `same_as = "KA-096"`.
- **Negative control:** Using the mechanical group $C_2 \times C_2$ where the observation subgroup is required collapses $45$ strata to $27$ ($324$ transitions to $162$). Plant `N38b-40:cx-387` (`NC-0573`).

## Model and Derivation

A quadruped has four feet $(\text{FL}, \text{FR}, \text{RL}, \text{RR})$, each in one of $3$ contact states ($\text{open}, \text{stick}, \text{slip}$):
- Total states: $3^4 = 81$.
- One-foot transitions: each of the $81$ states has $4 \times 2 = 8$ single-foot transitions, giving $81 \times 8 = 648$ directed transitions.

### Mechanical Leg-Permutation Group $G_{\text{mech}} = C_2 \times C_2$ (shared with `KA-096`)

Elements: identity $e$, left–right swap $\sigma_{\text{LR}}$, front–back swap $\sigma_{\text{FB}}$, and $180^\circ$ swap $\sigma_{\text{LR}}\sigma_{\text{FB}}$:
- $\text{Fix}(e) = 3^4 = 81$;
- $\text{Fix}(\sigma_{\text{LR}}) = \text{Fix}(\sigma_{\text{FB}}) = \text{Fix}(\sigma_{\text{LR}}\sigma_{\text{FB}}) = 3^2 = 9$.
By Burnside's lemma (and confirmed by explicit enumeration of all $81$ states):
$$|\Omega / G_{\text{mech}}| = \frac{81 + 9 + 9 + 9}{4} = 27 \text{ strata}, \qquad \frac{648}{4} = 162 \text{ transitions}.$$

### Observation-Preserving Subgroup $G_{\text{obs}} = \{e, \sigma_{\text{LR}}\}$ (`KA-838`)

A forward-facing sensor breaks front–back symmetry, leaving only the two-element subgroup $G_{\text{obs}} = \{e, \sigma_{\text{LR}}\}$:
$$|\Omega / G_{\text{obs}}| = \frac{3^4 + 3^2}{2} = \frac{81 + 9}{2} = 45 \text{ strata}, \qquad \frac{648}{2} = 324 \text{ transitions}.$$

```python
states = [(a, b, c, d) for a in range(3) for b in range(3) for c in range(3) for d in range(3)]
assert len(states) == 81
def count_orbits(group):
    orbs = {frozenset(tuple(s[i] for i in g) for g in group) for s in states}
    return len(orbs)
mech = [(0,1,2,3), (1,0,3,2), (2,3,0,1), (3,2,1,0)]
obs = [(0,1,2,3), (1,0,3,2)]
assert count_orbits(mech) == 27 and len(states) * 8 // len(mech) == 162
assert count_orbits(obs) == 45 and len(states) * 8 // len(obs) == 324
print("KA-838 OK mech=(27,162) obs=(45,324)")
```
