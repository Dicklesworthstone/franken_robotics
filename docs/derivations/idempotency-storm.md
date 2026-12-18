+++
rows = ["KA-955"]
carrier = "N37-13, N37-15"
+++

# idempotency-storm (KA-955)

- **KA-955** (`GATE-SAFE-10`, `M3`): 1,000 parallel submissions with one idempotency key -> One job, one charge, 999 replays. Negative control: Two-statement idempotency variant produces two jobs under storm (N37-13).
