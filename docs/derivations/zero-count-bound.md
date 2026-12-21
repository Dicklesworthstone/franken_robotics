+++
rows = ["KA-1005"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::tolerance_reasons_name_rules (N39-KA)",
]
+++

# Ten-Fold Zero-Count Exact Upper Bound (`zero-count-bound`, KA-1005)

- **Section:** `§39.17` (owner `GATE-TENFOLD-03`)
- **Tolerance rules (N38b-27):**
  - `KA-1005`: rule 2 outward of N38b-27 (upper confidence bound printed rounded up so the printed value is never below the exact bound and lies within one unit of its last printed digit, `10^-4`: `0.117346 -> 0.1174` accepted, `0.1173` rejected)

## Exact Derivation

With `0` misses in `n` independent families, the exact one-sided 95% Clopper–Pearson upper bound solves `(1 - u)^n = 0.05`, giving `u(n) = 1 - 0.05^(1/n)`:

- `n = 24`: `u(24) = 0.117346...` -> printed rounded up `0.1174` (`+5.4 × 10^-5`)
- `n = 12`: `u(12) = 0.220922...` -> printed rounded up `0.2210`
- `n = 32`: `u(32) = 0.089368...` -> printed rounded up `0.0894`
- `n = 46`: `u(46) = 0.063049...` -> printed rounded up `0.0631`
