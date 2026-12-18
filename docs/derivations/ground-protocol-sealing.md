+++
[[row]]
id = "KA-734"
carrier = "N30a-31, N30a-34, N30a-35"
pending = "N30a-35"
tests = ["ground_ka_registry::ground_ka_rows_are_sixteen (N30-KA; binding bead: N30a-35)"]
+++

# ground-protocol-sealing (KA-734)

- **Section:** `§30.11, §30.21` | **Owner gate:** `GATE-GROUND-05` | **Due:** `M5`
- **Tier / sites:** `G1` · `daemon`
- **Carriers:** `N30a-31, N30a-34, N30a-35`

## Derivation

The Ground prediction protocol freezes predictions before reading sealed outcomes (`FROB-REF-883`), requires a new version on refit (`FROB-REF-883`), and prohibits holdout reuse (`FROB-REF-886`, `GATE-GROUND-05`). DESIGN mutation control: disabling the sealed-area guard in the store.
