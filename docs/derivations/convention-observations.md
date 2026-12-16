+++

[[row]]
id = "KA-204"
tests = ["frob-conformance::conv_15_exposure_average_half_open (N13-06)"]
carrier = "N13-06"

[[row]]
id = "KA-205"
tests = ["frob-conformance::conv_14_packet_on_time_or_worthless (N13-06)"]
carrier = "N13-06"

[[row]]
id = "KA-206"
tests = ["frob-conformance::conv_14_causality_mutations (N13-06)"]
carrier = "N13-06"
+++

# Exposure and causal packet order

An impulse of 1/5 N·s over 1/100 s contributes 20 N. Two closed intervals would count a shared endpoint twice. The plan gives the endpoint to the ending window. As of 2026-12-15, N11-CX and N20a-49 specify OpensAt [a,b) while the decision is pending. The boundary test must use the owner's window_contains predicate.

In the docking case the stamp is 10. Arrival at 19 can inform decision 20, while arrival at 31 cannot change commands already issued at 10, 20 and 30. A decision is a function of its delivered prefix. Varying a disconnected state or delivering an older sample later leaves the preceding action digest unchanged. Clock and replay numbers alone cannot establish this on a device.
