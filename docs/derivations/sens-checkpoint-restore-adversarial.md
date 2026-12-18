+++
[[row]]
id = "KA-477"
carrier = "BD-098, BD-189"
tests = ["frob-conformance::registry_ka_sens::sens_rows_complete", "frob-sense::checkpoint_restore_adversarial"]
+++

# KA-477: Checkpoint and restore at three adversarial instants (just after a shutter opens, just after a packet is dropped, just before a controller tick)

- **Section:** §20.4.5, §20.20
- **Owner gate:** `GATE-SENS-05`
- **Tier / sites:** `G5` · `host, referee, strict, lockstep, cuda, metal`
- **Label / due:** `DESIGN` · `M3`
- **Carrying bead(s):** BD-098, BD-189
- **Stated truth:** Byte-equal delivered observations and physics digests after restore (INV-SENS-03)
- **Negative control:** A checkpoint without packet queues

## Derivation

Restoring from checkpoint at the three adversarial instants produces byte-identical delivered observations and physics digests for the next `10^4` ticks on every tier (`INV-SENS-03`, `GATE-SENS-05`). Control: omitting in-flight packet queues from the checkpoint diverges after restore.
