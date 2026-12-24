+++
[[row]]
id = "KA-002"
tests = ["ka_part0_8::fixed_n_tie_needs_86_pairs_at_the_stated_level (N00-KA)", "fixed_n_64_verdict_reachability (BD-124)", "fixed_n_86_tie_threshold (N38b-14)"]
carrier = "BD-124, N38b-14"
+++

# Reachable Verdicts of a Frozen Fixed-n Rule (`fixed-n-verdicts`, KA-002)

- **Authority:** §0.7, C-15, §24.10 (the level), §24.16 (`KA-612`, the enumeration), Appendix M.1, `N00-KA`.

## Derivation (DESIGN arithmetic)

Under the frozen fixed-n paired decision rule (C-15, §24.10) with four mutually exclusive
outcome verdicts (`win`, `loss`, `tie` / equivalence within the equivalence margin, `inconclusive`),
the confidence-interval half-width at `n = 64` pairs cannot fit inside the equivalence
band required to declare a `tie`.

The rule's parameters decide the number: two-sided 97.5% exact Clopper–Pearson intervals on each of the two
discordance probabilities (tail `0.0125`, at least 95% jointly) and an indifference band of `±0.05`. With no
discordant pair at all, the upper bound is `1 − 0.0125^(1/n)`. It is `0.0662 > 0.05` at `n = 64` and first
falls to `0.05` at `n = ⌈ln 0.0125 / ln 0.95⌉ = ⌈85.43⌉ = 86`. With two-sided 95% intervals (tail `0.025`) the
first tie would come at `72` pairs instead.

- At `n = 64` pairs: exactly three of the four verdicts (`win`, `loss`, `inconclusive`) are reachable;
  the fourth verdict (`tie`) is unreachable.
- Minimum pair count where the fourth verdict (`tie`) first becomes reachable: `n = 86` pairs.
- Any study submitted for admission that depends on reaching the fourth verdict at `n = 64` is
  refused at admission.
