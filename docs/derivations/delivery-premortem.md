+++
rows = ["KA-882", "KA-883"]
tests = [
  "known_answers_delivery::every_row_bound (N41-KA)",
  "known_answers_delivery::arithmetic_rows_recomputed (N41-KA)",
]
reread = { receipt = "blake3:39abd91c2e6661efaf481c6553b94dea7dea09fb2ecaa517a2149d05ee8dd289", session = "N41-KA", date = "2026-12-16" }
+++

# Delivery Pre-Mortem Known Answers (KA-882, KA-883)

- **Allocation block:** `KA-882`–`KA-883` (`N41-KA`, `§41.1`, `§41.2`)
- **Tier / site:** `G0 · host` (determinism class `D0`)
- **Tolerance:** `exact` — **rule 1 of N38b-27: integers, sets and verdicts**
- **Labels:** `FACT plan register tables` (re-counted by the pinning test; `N41-PM` owns `registries/premortem.toml`)
- **Due:** `M0`

## Provenance and Counting Rules

- **`KA-882` (§41.1, pinned by `N41-PM`, `N41-KA`):** Exactly 27 pre-mortem failure stories: stories 1 to 15 carried and stories 16 to 27 new (five about the thesis: 16–20; three about the evidence: 22–24; four about the program: 21 and 25–27; exact sum `15 + 5 + 3 + 4 = 27`). Protected by planted control `X41-48` (`N41-CX`).
- **`KA-883` (§41.2, pinned by `N41-PM`, `N41-KA`):** Exactly 6 reasons every gate could pass while the claim fails, ranked by how early the signal is available, with reason 1 readable at the `M0` exit. Protected by planted control `X41-48` (`N41-CX`).
