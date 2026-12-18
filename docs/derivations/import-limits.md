+++
rows = ["KA-949", "KA-950", "KA-951"]
carrier = "N37-05, N37-06, BD-307"
+++

# import-limits (KA-949, KA-950, KA-951)

- **KA-949** (`GATE-SAFE-07`, `M1`): Each import limit L, a file at L and one at L + 1 -> Accepted at L; refused with FROB-REF-832 and observed = L + 1. Negative control: A build with the polygon check removed fails its row (N37-05).
- **KA-950** (`GATE-SAFE-07`, `M1`): A binary mesh file declaring 4,294,967,295 triangles in 84 bytes -> Refused before any allocation beyond 1 MiB (84 + 50*count must equal file size). Negative control: An STL reader that reserves from the declared count fails the allocation test (N37-05).
- **KA-951** (`GATE-SAFE-07`, `M2`): Fuzzing across importers -> Zero panics, timeouts and oracle violations in at least 10^7 executions per importer. Negative control: A planted unwrap() on a malformed attribute is found by smoke fuzz within 10^5 executions (N37-05, N37-06).
