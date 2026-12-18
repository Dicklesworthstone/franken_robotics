+++
rows = ["KA-712"]
carrier = "N29a-04, N29a-06"
+++

# KA-712: chronicle-pinned-pagination (§29.12, §29.19)

The strict total order by commit sequence combined with a pinned committed frontier guarantees the page sequence forms an exact partition of the $10^4$ rows visible at the pin under concurrent appends (`GATE-CHRON-04`). Negative control: timestamp-only ordering repeats or skips equal-time rows.
