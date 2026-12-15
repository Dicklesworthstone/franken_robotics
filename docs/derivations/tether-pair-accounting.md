+++
[[row]]
id = "KA-757"
tests = [
  "known_answers_tether::ka_757_pair_partition (N32-KA)",
  "frob_verbs::study::ka_757_pair_accounting (N32a-13)",
]
carrier = "N32a-13"
+++

# KA-757 — Pair Accounting Partition on a Planted Comparison

- **Section:** §32.20 (Appendix M.31)
- **Owner gate:** none (`N32a-13` carries the contract without owning a gate)
- **Tier / site:** `G1 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M3`
- **Negative control:** `none stated`

## Derivation

In a paired A/B comparison of `planned` pairs, every planned pair falls into exactly one of five mutually exclusive, collectively exhaustive outcome classes:
1. `a_only`: arm A met the requirement, arm B did not;
2. `b_only`: arm B met the requirement, arm A did not;
3. `both`: both arms met the requirement;
4. `neither`: neither arm met the requirement;
5. `unscored`: the pair was not scored (cancelled, refused, or incomplete).

Because the five classes form a disjoint partition of the `planned` pairs,
$$\text{a\_only} + \text{b\_only} + \text{both} + \text{neither} + \text{unscored} = \text{planned}.$$

```python
planned = 96
counts = {"a_only": 19, "b_only": 7, "both": 52, "neither": 14, "unscored": 4}
total = sum(counts.values())
assert total == planned
print(f"KA-757 sum={total} planned={planned} partition_exact=True")
```
