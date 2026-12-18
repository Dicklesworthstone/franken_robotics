+++
[[row]]
id = "KA-726"
carrier = "N30a-28, N30a-32, N30a-26"
pending = "N30a-26"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-26)"]
+++

# ground-omitted-stribeck-law (KA-726)

- **Section:** `§30.11, §30.21` | **Owner gate:** `GATE-GROUND-04` | **Due:** `M5`
- **Tier / sites:** `G1` · `referee`
- **Carriers:** `N30a-28, N30a-32, N30a-26`

## Derivation

When synthetic truth (`origin = "synthetic"`) includes a Stribeck velocity-weakening term absent from the candidate model class, the candidate fails sealed held-out validation (`GATE-GROUND-04`), whereas scoring on its own calibration window passes (negative control proving sealing).
