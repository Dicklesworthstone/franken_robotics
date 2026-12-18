+++
[[row]]
id = "KA-801"
tests = ["frob-conformance::numerics_licence::ka_801_device_replay_digest_identity (N35-06)", "frob-conformance::numerics_licence::ka_801_gate_spark_17_replay_vs_training_return (BD-269)"]
carrier = "N35-06, BD-269, N35-32"
pending = "N35-06"
+++

# Re-Evaluation Under `device-replay` vs `fast-training` (`num-fast-training-replay`, KA-801)

- **Authority:** §35.2, §35.14, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-17` (M3).
- **Classification:** `DESIGN`.

## Derivation

Training under `fast-training` (`D4`) produces a checkpoint (`PolicyId`) whose training-time return is non-evidential. Evaluating that frozen checkpoint twice under `device-replay` (`D2`) must yield bit-identical per-world and run digests across the replay sites.

## Negative control

Attempting to cite the `fast-training` return directly as evidence is refused with `FROB-REF-861`; removing the `FROB-REF-861` fast-training evidence citation refusal check lets the `D4` training return pass as evidence and must be caught.
