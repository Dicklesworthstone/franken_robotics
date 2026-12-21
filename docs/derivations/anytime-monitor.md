+++
rows = ["KA-1007"]
carrier = "N39b-22"
tests = [
  "ka_tenfold_registry::registry::tenfold_rows::rows_load_and_are_unique (N39-KA)",
]
+++

# Ten-Fold Anytime E-Value Monitor (`anytime-monitor`, KA-1007)

- **Section:** `§39.17, §39.7` (owner `GATE-TENFOLD-03`)
- **Tolerance rules (N38b-27):**
  - `KA-1007`: rule 1 of N38b-27 (exact rational powers of `3/2` and `1/2`)

## Exact Derivation

Starting from `E_0 = 1`, each family with ratio `< 3` multiplies `E` by `3/2 = 1.5` and each other family multiplies `E` by `1/2 = 0.5`.
Stopping rule `E >= 20` (`α = 1/20`):
- Eight consecutive families below `3`: `(3/2)^8 = 6,561 / 256 = 25.62890625 >= 20` (printed `25.63`) -> stops.
- Seven consecutive families below `3`: `(3/2)^7 = 2,187 / 128 = 17.0859375 < 20` (printed `17.09`) -> does not stop.
