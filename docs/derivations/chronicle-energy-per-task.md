+++
rows = ["KA-708"]
carrier = "BD-092, N29b-01"
+++

# KA-708: chronicle-energy-per-task (§29.9, §29.19)

Design A completes 1 of 2 attempts ($10\,\text{J}$ completed, $20\,\text{J}$ failed); Design B completes 2 of 2 attempts ($12\,\text{J}$ each).

- Conditional mean over completions: $A = 10/1 = 10\,\text{J}$, $B = (12+12)/2 = 12\,\text{J}$ (ranks A ahead of B).
- Total energy over all attempts per completion: $A = (10+20)/1 = 30\,\text{J}$, $B = (12+12)/2 = 12\,\text{J}$ (true energy per completed task; B beats A).

Negative control: a report printing only the conditional mean (`BD-092`, `N29b-01`).
