+++
rows = ["KA-702"]
carrier = "BD-343"
+++

# KA-702: atelier-bisect-six (§28.7, §28.22)

- **Owner gate:** `GATE-ATEL-04` | **Due:** `M4` | **Tier:** `G1` | **Label:** `DESIGN`
- **Case:** Bisect: outcomes along six versions are pass, fail, pass, pass, pass, fail
- **Truth:** An a-change at the last edit; no first-change without a scan of the prefix
- **Negative control:** first-change reported at the last edit (BD-343)
