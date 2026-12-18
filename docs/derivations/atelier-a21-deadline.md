+++
rows = ["KA-685"]
carrier = "N28a-08, N28a-11"
+++

# KA-685: atelier-a21-deadline (§28.4, §28.22)

- **Owner gate:** `GATE-ATEL-05` | **Due:** `M1` | **Tier:** `G1` | **Label:** `DESIGN`
- **Case:** A-21: packet arriving at tick 1 serves decisions committing at ticks 2 and 4; arrival delayed to tick 2, then tick 3
- **Truth:** Answer changes only at the second delay (tick 3) and only for the first decision
- **Negative control:** A check that compares content and ignores arrival (N28a-08, N28a-11)
