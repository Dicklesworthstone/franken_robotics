+++
rows = ["KA-963"]
carrier = "N37-14"
+++

# worker-output-quota (KA-963)

- **KA-963** (`GATE-SAFE-10`, `M3`): Worker job with output quota 1,048,576 bytes and chunks of 300,000 bytes -> Three chunks sent (900,000); fourth withheld and job ends with FROB-REF-702, observed 1,200,000. Negative control: Quota-ignoring worker cut off by receiver (N37-14).
