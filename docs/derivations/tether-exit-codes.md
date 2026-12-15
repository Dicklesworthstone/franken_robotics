+++
[[row]]
id = "KA-755"
tests = [
  "known_answers_tether::ka_755_exit_table_shape (N32-KA)",
  "frob_verbs::envelope::tests::ka_755_exit_code_table (N32a-03)",
]
carrier = "N32a-03, BD-022, N32a-19, BD-299"
+++

# KA-755 — Tether Envelope Exit-Code Table

- **Section:** §32.4, §32.20 (Appendix M.31)
- **Owner gate:** `GATE-TETHER-03`
- **Tier / site:** `G1 · host`
- **Tolerance:** `exact`
- **Label:** `DESIGN`
- **Due:** `M0`
- **Negative control:** `none stated` (mechanism beads plant their own exit-table defects; row reports `obligation` until a claiming bead registers a planted control)

## Derivation

The closed exit-code table of `frob.envelope/1` (§32.4, `ADR-TETHER-02`):

| Exit code | Meaning |
|---:|---|
| 0 | Completed |
| 1 | Never emitted on purpose (reserved for unmapped crashes) |
| 2 | Completed with findings |
| 3 | Refused input or question |
| 4 | Budget exhausted / over budget |
| 5 | Capability / scope / feature unavailable |
| 6 | Device failure |
| 7 | Conflict (idempotency key mismatch / chunk conflict) |
| 8 | Accepted and still running (handle returned) |
| 9 | Indeterminate |

The five fixture inputs follow directly from the refusal registry's `exit` field:
- malformed input → `FROB-REF-802`, exit `3`
- unknown verb → `FROB-REF-801`, exit `3`
- over budget → `FROB-REF-701`, exit `4`
- unscoped → `FROB-REF-720`, exit `5`
- conflicting key → `FROB-REF-803`, exit `7`

```python
table = [
    ("malformed", "FROB-REF-802", 3),
    ("unknown_verb", "FROB-REF-801", 3),
    ("over_budget", "FROB-REF-701", 4),
    ("unscoped", "FROB-REF-720", 5),
    ("conflicting_key", "FROB-REF-803", 7),
]
assert all(code != 1 for _, _, code in table)
assert len({ref for _, ref, _ in table}) == 5
print("KA-755 " + " ".join(f"{k}={r}:{e}" for k, r, e in table))
```
