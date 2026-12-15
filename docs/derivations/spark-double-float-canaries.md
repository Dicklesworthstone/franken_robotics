+++
[[row]]
id = "KA-527"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_f32_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "f32dd_two_sum_canary (N21a-21)", "device_canary_sum (N21b-36)", "fingerprint_canary_probe (N21c-02)"]
carrier = "N21a-21, N21b-36, N21c-02"

[[row]]
id = "KA-528"
tests = ["frob-conformance::ka_registry_spark::ka_registry_spark_f32_rows_recompute", "frob-conformance::ka_registry_spark::ka_registry_spark_plant_cells", "f32dd_two_prod_canary (N21a-21)", "device_canary_prod (N21b-36)", "fingerprint_canary_probe (N21c-02)"]
carrier = "N21a-21, N21b-36, N21c-02"
+++

# Double-Float Start-Up Canaries `K-canary` (`spark-double-float-canaries`, KA-527, KA-528)

- **Authority:** §21.14, §21.23, Appendix M.20, `N21-KA` Notes 7 and 8.
- **Classification:** `DESIGN arithmetic`.

## Derivation

### KA-527 — Error-free sum (`TwoSum` / `FastTwoSum`)

Let $a = 1$ and $b = 2^{-30}$, both exact in IEEE-754 `f32`.

1. Because $2^{-30} < \tfrac{1}{2}\operatorname{ulp}(1) = 2^{-24}$, the rounded sum is $s = \operatorname{fl}(1 + 2^{-30}) = 1$.
2. With contraction and algebraic reassociation disabled, the error term recovers $e = b - (s - a) = 2^{-30} - (1 - 1) = 2^{-30}$, yielding the exact error-free pair $(1, 2^{-30})$.
3. A compiler that algebraically simplifies $b - ((a + b) - a) \to 0$ returns $(1, 0)$; a failed canary refuses the device for double-float kernels with `FROB-REF-609`.

### KA-528 — Error-free product by Veltkamp/Dekker split product (splitter $4097 = 2^{12} + 1$)

Let $a = 1 + 2^{-12}$, exact in `f32`.

1. The exact product is $a^2 = 1 + 2^{-11} + 2^{-24}$, a tie that rounds to even: $p = \operatorname{fl}(a^2) = 1 + 2^{-11}$.
2. Splitting $a$ with $4097 = 2^{12} + 1$ gives $a_{\text{hi}} = 1$ and $a_{\text{lo}} = 2^{-12}$, so
   $$e = ((a_{\text{hi}}^2 - p) + 2 a_{\text{hi}} a_{\text{lo}}) + a_{\text{lo}}^2 = (-2^{-11} + 2^{-11}) + 2^{-24} = 2^{-24},$$
   returning the exact pair $(1 + 2^{-11}, 2^{-24})$.

## Reconciliation Note 8 (folded-mutant control vs fast-math experiment)

The plan's control for KA-527 and KA-528 was a build with fast math enabled. Whether a given compiler's fast-math mode breaks a canary is a HYPOTHESIS (`N21b-36`), whereas a negative control must be caught on every run. Therefore both rows use the folded mutant of `N21b-36` (`N21c-30:spark.folded-eft`), which cannot survive: `two_sum_folded` returns $(1, 0)$ and `two_prod_folded` returns $(1 + 2^{-11}, 0)$. The fast-math build is kept as `N21c-30`'s recorded experiment `spark.fast-math`: its outcome (`caught` or `survived`) is logged per compiler identity, blocks no gate, and has no record in `controls.toml`. When `N21-CX` enters `CX-220`, both rows share that seeded control.
