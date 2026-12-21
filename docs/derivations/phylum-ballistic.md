+++
[[row]]
id = "KA-381"
carrier = "BD-353"
tests = ["frob-conformance::registry_check::phylum::ka_phylum_stencil"]
+++

# Smooth ballistic range

For KA-381 let v denote launch speed, α the fixed launch angle, g positive gravity and δ the perturbation. With R(v) = v² sin(2α)/g, the centred difference [R(v + δ) − R(v − δ)]/(2δ) simplifies to 2v sin(2α)/g. It is exact for this quadratic and second-order for a smooth range in general. Taking sin(2α) = 1, v = 5, g = 10 and δ = 1 gives (36 − 16)/20 = 1. Compare the lockstep gradient within 1%. A binary hit indicator has no such smooth derivative and requires FROB-REF-540.
