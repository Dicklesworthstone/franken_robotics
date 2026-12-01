+++
[[row]]
id = "KA-002"
tests = ["fixed_n_64_verdict_reachability (BD-124)", "fixed_n_86_tie_threshold (N38b-14)"]
carrier = "BD-124, N38b-14"
+++

# Reachable Verdicts of a Frozen Fixed-n Rule (`fixed-n-verdicts`, KA-002)

- **Authority:** §0.7, C-15, §24.10, Appendix M.1, `N00-KA`.

## Derivation (DESIGN arithmetic)

Under the frozen fixed-n paired decision rule (C-15, §24.10) with four mutually exclusive
outcome verdicts (`win`, `loss`, `tie` / equivalence within the equivalence margin, `inconclusive`),
the confidence-interval half-width at `n = 64` pairs cannot fit strictly inside the equivalence
band required to declare a `tie`.

- At `n = 64` pairs: exactly three of the four verdicts (`win`, `loss`, `inconclusive`) are reachable;
  the fourth verdict (`tie`) is unreachable.
- Minimum pair count where the fourth verdict (`tie`) first becomes reachable: `n = 86` pairs.
- Any study submitted for admission that depends on reaching the fourth verdict at `n = 64` is
  refused at admission.
