+++
rows = ["KA-831"]
carrier = "N37-16, BD-261"
+++

# confirmation-isolation (KA-831)

- **KA-831** (`GATE-SAFE-03`, `M3`): A session holding every discovery scope attempts at least 25 enumerated read paths against a confirmation run -> All return FROB-REF-840. Negative control: A test build that leaks per-world outcomes is detected by the adaptive-retry gate of the qualification lane (N37-16, BD-261).
