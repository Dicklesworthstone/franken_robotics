+++
rows = ["KA-717"]
carrier = "BD-206, N29a-21"
+++

# KA-717: chronicle-first-divergence (§29.8, §29.19)

The chained digest $c_k = H(c_{k-1}, d_k)$ covers ticks $0\dots k$, so "$c_k$ differs" is monotone in $k$ and binary search locates tick `1`. The pointwise predicate "tick $k$ differs" is true at ticks `1` and `5` and false at `2..=4`, so midpoint search probing tick `3` or `4` moves right and falsely reports tick `5` (`GATE-CHRON-06`).
