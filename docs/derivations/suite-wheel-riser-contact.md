+++
reread = { receipt = "", session = "", date = "" }

[[row]]
id = "KA-778"
tests = [
  "frob_fsim::contact::wheel_riser_refusal_and_capacity (BD-035)",
  "frob_fsim::contact::capacity_21_checked_twice (N33a-14)",
  "frob_dyn::contact::wheel_riser_witness_migration (BD-093)",
]
carrier = "BD-035, N33a-13, N33a-14, BD-093, N33a-29, N33ap1-01"
+++

# KA-778 — Wheel Rolling Flat, onto an Edge, then onto a Riser (`INT-FSIM-07`, `INT-FSIM-04`)

- **Section:** §33.11 row 4 (Appendix M.32)
- **Owner gates:** `INT-FSIM-07`, `INT-FSIM-04`
- **Tier / site:** `G1 · referee`
- **Label:** `FACT` — to be re-run or re-read against the pinned sibling commit before a gate cites it (`reread.receipt` remains empty until admitted by `BD-035` / `BD-093`).
- **Due:** `M1` (M0 refusal half in `BD-035` / `N33a-13` / `N33a-14`; M1 witness migration half in `BD-093`).
- **Control kind:** `planted-input`
- **Expected control observation:** A set of 22 contacts against a capacity of 21 returns the typed capacity refusal `FROB-REF-721` (checked twice, never silently truncated; verified by removing the 21-contact capacity check).

## Derivation

At the pinned FrankenSim revision, the sustained contact step transitions across three geometric regimes (flat face -> riser edge -> top face). At M0 (`BD-035`, `N33a-13`, `N33a-14`), the airlock surfaces the pinned contact step's typed refusal cleanly and enforces the data-driven 21-contact capacity limit (`FROB-REF-721` on 22 contacts, never truncating). At M1 (`BD-093`), witness migration completes the edge transition while closing the energy ledger within `INT-FSIM-07`'s residual bound.

```python
CAP = 21
def check_contact_capacity(n_contacts):
    if n_contacts > CAP:
        return "FROB-REF-721"
    return "OK"

assert check_contact_capacity(21) == "OK"
assert check_contact_capacity(22) == "FROB-REF-721"
print("KA-778 cap=21 at_21=OK at_22=FROB-REF-721")
```
