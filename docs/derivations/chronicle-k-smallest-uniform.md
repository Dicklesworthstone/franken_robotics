+++
rows = ["KA-713"]
carrier = "N29a-12, N29a-16, BD-207"
+++

# KA-713: chronicle-k-smallest-uniform (§29.6, §29.19)

Hashing each world's immutable address via Philox and selecting the $k$ smallest hashes makes the traced set a pure function of the world address set, invariant across 100 slot permutations and shard splits (`GATE-CHRON-07`). Negative control: arrival-order reservoir sampling changes the selected set.
