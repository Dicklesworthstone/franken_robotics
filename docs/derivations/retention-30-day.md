+++
rows = ["KA-960"]
carrier = "N37-30"
+++

# retention-30-day (KA-960)

- **KA-960** (`GATE-SAFE-10`, `M3`): Retention at 30-day default -> Retry at day 29 replays; at day 31 is a new request; key never expires while job runs. Negative control: Collector counting key period from submission instead of terminal state (N37-30).
