+++

[[row]]
id = "KA-201"
tests = ["frob-conformance::conv_13_rational_schedule_400_100_30 (N13-06)"]
carrier = "N13-06"

[[row]]
id = "KA-202"
tests = ["frob-conformance::conv_13_firing_count_formula (N13-06)"]
carrier = "N13-06"

[[row]]
id = "KA-203"
tests = ["frob-conformance::conv_13_checkpoint_replay_three_instants (N13-06)"]
carrier = "N13-06"
+++

# Rational time and replay

The least common multiple of 400, 100 and 30 is 1200. Dividing by the rates yields periods 3, 12 and 40. The joint period is 120 units or 1/10 s. At 40 the adjacent physics boundaries are 39 and 42. Rounding to 13 physics steps loses one unit each period.

Count integers k ≥ 0 with φ + kN ≤ n. There are floor((n−φ)/N) + 1 such integers for 0 ≤ φ < N, including zero firings when n < φ. Truncation toward zero gives a spurious firing there.

Replay follows by induction on scheduled events only if the checkpoint restores the clock phase, exposure accumulators, callbacks, pending packets and queued actions. Dropping a queued packet changes the first delivery after restore. The owner compares actual histories at three cuts, with all-tier replay assigned to N13-07.
