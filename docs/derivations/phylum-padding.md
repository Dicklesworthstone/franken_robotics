+++
[[row]]
id = "KA-368"
carrier = "N17a-04, BD-144, BD-171"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_padding_fractions"]

[[row]]
id = "KA-369"
carrier = "N17a-04"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_padding_fractions"]

[[row]]
id = "KA-370"
carrier = "N17a-04, N17a-05"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_padding_fractions"]

[[row]]
id = "KA-371"
carrier = "N17a-04, N17a-05"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_card_and_mixing"]

[[row]]
id = "KA-372"
carrier = "N17a-04"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_card_and_mixing"]
+++

# Padding a population

Let L be the degree count, M the largest occupied size, p the cost exponent and r = E[L]/M. For weights w at sizes 18, 35 and 66, divide Mᵖ·Σw by Σ(w·Lᵖ) to obtain Ωₚ. Compute the moments before dividing.

| KA-368 weights | r | Ω₁ | Ω₂ | Ω₃ | Cubic bounds |
|---|---|---|---|---|---|
| 5, 5, 0 | 53/70 | 70/53 | 2450/1549 | 85750/48707 | 1.32 to 2.30 |
| 9, 1, 0 | 197/350 | 350/197 | 12250/4141 | 428750/95363 | 1.78 to 5.61 |
| 89, 10, 1 | 1009/3300 | 3300/1009 | 217800/22721 | 14374800/617647 | 3.27 to 34.98 |

KA-369 follows from Lᵖ ≤ Mᵖ⁻¹L and convexity of Lᵖ on positive sizes. Taking expectations gives 1/r ≤ Ωₚ ≤ 1/rᵖ ≤ 1/r³ for 1 ≤ p ≤ 3. Cubing the mean would give the upper bound instead of the cubic cost. Normalizing by the minimum would violate the lower bound.

For KA-370 the largest size divided by the smallest in a bucket is at most q. Thus q = 5/4 bounds linear work and q³ = 125/64 bounds cubic work. Seven factors of q still leave 12q⁷ below 66, and eight suffice. The geometric construction is distinct from the default device sizes 12, 18, 24, 36, 48 and 64.

## The illustrative card

For KA-371 the second population gives Ω = (5Ω₃ + 3Ω₂ + 2Ω₁)/10 = 271565495110/77794942051. Let N count worlds, c = 450 µs be one launch and τ = 1/2 µs be one unpadded world. Costs in ms are (c + NτΩ)/1000 and (2c + Nτ)/1000. Independent integer cross-products give the following readings.

| N | Exact Ω, displayed in ms | Ω rounded to 7/2 first, displayed in ms |
|---|---|---|
| 8192 | 14.75 and 5.00 | 14.8 and 5.0 |
| 512 | 1.344 and 1.156 | 1.35 and 1.16 |
| 128 | 0.673 and 0.964 | 0.67 and 0.96 |

The split pays when N > c/(τ(Ω − 1)). This is 361.3317… (first integer 362), or 360 with rounded Ω. Dividing c by ten gives 36.1 and 36. Charging both launches as extra doubles 360 to 720.

For KA-372 use D = 512 designs and W worlds each. The sequential-to-mixed ratio D(c + Wτ)/(c + 1.3DWτ) at W = 16, 64, 256, 1024 and 2048 is 40.6, 11.3, 3.46, 1.44 and 1.11. Dropping the 1.3 changes every result. These are cost-model examples, with no measured throughput claim.
