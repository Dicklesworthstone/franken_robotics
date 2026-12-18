+++
rows = ["KA-714"]
carrier = "N29a-13, N29a-14, N29a-16, BD-207"
+++

# KA-714: chronicle-compactor (§29.7, §29.19)

Integer histogram addition is commutative and associative: both `(1, 2, 3)` and `(3, 2, 1)` yield bin counts `(1, 1, 1)`. By contrast, a capacity-2 compactor keeping the lower element of each sorted pair compacts `(1, 2, 3)` to `{(1, weight 2), (3, weight 1)}` (median `1`) and `(3, 2, 1)` to `{(2, weight 2), (1, weight 1)}` (median `2`) (`GATE-CHRON-07`).
