+++
rows = ["KA-956"]
carrier = "N37-07"
+++

# weight-container (KA-956)

- **KA-956** (`GATE-SAFE-07`, `M2`): Weight container of 64 MiB in single precision -> 16,777,216 parameters; one NaN anywhere is refused with tensor name and index. Negative control: A build skipping finiteness scan fails nan_refused (N37-07).
