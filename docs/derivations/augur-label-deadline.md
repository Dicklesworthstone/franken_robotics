+++
rows = ["KA-647"]
carrier = "N25c-37, N25c-38, BD-363, N25d-38"
+++

# augur-label-deadline (KA-647)

- **KA-647** (`GATE-AUGUR-16`, `M4`, `DESIGN`): Label deadline: error e = u - b_i - q - delta, b_i in {-1/4, 0, 1/4} mm, q in [-1/32, 1/32] mm, delta in [-w, w] mm, success |e| <= 3/8 mm -> Largest w is 3/32, 7/32 and 11/32 mm with one, two and three labels before commitment; 3/32 mm for any number delivered late. Control: Labels counted without their delivery instants (N25c-37, N25c-38, BD-363).
  - Derivation: One group: 1/4+1/32+w <= 3/8 => w <= 3/32; two groups: 1/8+1/32+w <= 3/8 => w <= 7/32; three groups: 0+1/32+w <= 3/8 => w <= 11/32.
