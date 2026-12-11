# PILOT-HAB-01 · payload slosh in a carried kitchen pan

Frozen 2026-12-11 for N19b-12, WP-73, §19.10.4. This screen gates N19b-13 and
N19b-14 individually. N19b-15 decides KILL-SLOSH.

## Admission fixed before calculation

Use every nonperforated rectangular hot-liquid service pan carried from the line
by the kitchen in revision 6650b7f3. The soup and pasta share the same geometry.
Count it once. The round kettles would need a different dispersion relation.
The perforated broccoli pan cannot retain the liquid. The small ingredient
carriers are outside this hot-liquid hazard.

* `web/static/kitchen/meal/NSF-HOTEL-PAN-HALF-4IN.glb` has BLAKE3
  `1473f2de7a683e5b09a8e9c4130d3a0f9410f27514f196ace0adb19beaa5fe92`.
  Its outer dimensions in mm round to 325 × 265 × 100. As in
  `web/src/kitchen/meal_props.ts`, subtract 18 mm per horizontal edge
  and 7 mm vertically. Use both principal directions, L in {229, 289} mm,
  each with H = 93 mm. These are asset-derived assumptions about the fluid
  cavity. No invented intermediate vessels or extrapolation to other kitchens.
* Take each integer fill percentage 30 through 80 inclusive from the §19.8
  kitchen hazard, h = H × fill / 100. Weight the 102 direction and fill
  combinations equally. This measures a grid share, with no claim about the
  frequency of real use. Freeze the assumed §19.10.4 walking band [1, 2.5] Hz.
  Wheeled carriers and off-axis excitation are excluded.
* The independent reviewer `review_bounds` read the mesh vertex buffer before
  execution and accepted both spans, height, fill steps and band. The inner
  planes are x = 18 and 307 mm, z = −247 and −18 mm, y = 3 and 96 mm.
  The separate known-answer vessel does not define eligibility.

## Observable and decision

Use the rectangular free-surface solution from [NASA SP-106, chapter 2,
§2.2, p. 17](https://ntrs.nasa.gov/api/citations/19670006555/downloads/19670006555.pdf#page=24).
With no transverse variation the antisymmetric indices are 1, 3 and 5.
For n = 1, 2, 3, use metres, g = 9.81 m/s², k = (2n − 1)π/L,
ω = √(g k tanh(k h)), f = ω/(2π). Use Python Decimal at 50 significant
digits, tanh(x) = (1 − exp(−2x))/(1 + exp(−2x)). Classify before rounding.

Report all three frequencies in ascending L then fill order, extrema of f₁,
the in-band count and share, and the inclusive in-band fill interval for
each direction. At fixed L, tanh is increasing, so the selected fills
are contiguous. Write one sorted compact UTF-8 JSON object with a final LF,
integer dimensions in mm, fill in percent and decimal results as strings
rounded half-even to 12 places. The tool is `tools/pilots/slosh_band/slosh_band.py`,
version 1, using only the Python standard library.

Zero first modes in band means `falsifier-holds`. Keep rigid ballast with
a spill metric and report the frequency gate as not reached. Otherwise
record `falsifier-rejected` and carry only the selected grid intervals
into the later fixture and battery. An overlap alone says nothing about modal
mass, damping, controller rejection or actual instability. No throughput benefit.

Before accepting a result, check KA-446 and the higher modes. Plant three
independent boxes with inclusive 10 mm grid spacing in L and h. Short/deep
(50–100 mm, 50–100 mm) and long (800–1200 mm, 10–300 mm) must have zero hits.
For the latter also check the deep-water upper bound at 800 mm. A box around
KA-446 (290–310 mm, 90–110 mm) must have a hit. Fail on disagreement.
Commit the protocol and registration before scoring. Commit the result and
its content-addressed receipt together.
