+++
[[row]]
id = "KA-093"
carrier = "SPEC-C-16"
tests = ["frob-gait::laws_c16::s5_rimless_multiplier"]
+++

# Rimless wheel return map

Between contacts the drop in height is 2ℓ sin α sin γ. Conservation of
energy adds 4g sin α sin γ / ℓ to the squared angular rate. The impact
projects angular velocity onto the next spoke by cos(2α).

KA-093 TARGET (SPEC-C-16). The squared rate therefore has multiplier
cos²(2α). For eight spokes α = π/8, so the multiplier is exactly 1/2.
Using the unsquared projection gives 1/√2. Exchanging sine and cosine
in the drop changes the intercept even if the multiplier is right.
