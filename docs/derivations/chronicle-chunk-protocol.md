+++
rows = ["KA-711"]
carrier = "BD-091, N29a-06, BD-210, N29a-24"
+++

# KA-711: chronicle-chunk-protocol (§29.4, §29.19)

Uniqueness on `(key, content)` plus durable receipt lookup ensures two identical chunk publishes produce one committed row and identical receipt, and crash recovery after commit returns that original receipt (`GATE-CHRON-04`). Negative controls: late-lease write, overlapping committed ranges, and tick-zero reset collision.
