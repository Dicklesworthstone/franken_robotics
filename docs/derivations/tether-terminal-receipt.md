+++
[[row]]
id = "KA-766"
tests = [
  "known_answers_tether::ka_766_terminal_count_sum (N32-KA)",
  "frobd::jobs::ka_766_terminal_receipt (N32a-08, N32a-18)",
]
carrier = "N32a-08, N32a-18"
+++

# KA-766 — Terminal Job Receipt Trial-Count Conservation

- **Section:** §32.10 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-08`
- **Tier / site:** `G1 · daemon`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M1`
- **Negative control:** `none stated`

## Derivation

At job termination (completion, cancellation, or fault), every planned trial ends in exactly one of four terminal buckets:
`completed`, `failed`, `refused`, or `unstarted`.
Therefore:
$$\text{completed} + \text{failed} + \text{refused} + \text{unstarted} = \text{planned}.$$

```python
planned = 256
receipt = {"completed": 200, "failed": 12, "refused": 4, "unstarted": 40}
assert sum(receipt.values()) == planned
print(f"KA-766 total={sum(receipt.values())} planned={planned} conservation_exact=True")
```
