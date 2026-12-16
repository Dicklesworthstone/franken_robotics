+++
[[row]]
id = "KA-092"
carrier = "SPEC-C-16"
tests = ["frob-dyn::laws_c16_saltation::s3_bouncing_ball", "frob-dyn::laws_c16_saltation::s2_event_time_shift"]
+++

# Bouncing ball at impact

KA-092 uses the guard normal (1, 0) and the reset derivative diag(1, −r).
The event-time shift adds (f⁺ − DR f⁻) (1, 0) / v⁻ to DR. This changes
the first column to (−r, −(1 + r)g/v⁻) and leaves the second column
unchanged. The determinant is r². At r = 1, using only DR gives −1.
