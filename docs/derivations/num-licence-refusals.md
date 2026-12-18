+++
[[row]]
id = "KA-802"
tests = ["frob-verbs::numerics_licence::ka_802_licence_refusal_matrix (N35-07)", "frob-conformance::numerics_licence::ka_802_gate_spark_17_daemon_refusals (BD-269)"]
carrier = "N35-07, BD-269, N35-04, N35-32"
pending = "N35-07"
+++

# Determinism-Class Licence Refusals (`num-licence-refusals`, KA-802)

- **Authority:** §35.3, §35.15, Appendix M.34, `N35-KA`.
- **Owner:** `GATE-SPARK-17` (M3).
- **Classification:** `DESIGN`.

## Derivation

At the daemon admission boundary (`N35-07`, `BD-269`), the numerics licence checker enforces three refusal classes:

1. `FROB-REF-561`: a `D4` arm in a paired comparison, or a cross-family pair demanded as paired without `D1`.
2. `FROB-REF-562`: attribution or counterfactual fork requested below `D2`.
3. `FROB-REF-861`: citing a `fast-training` (`D4`) return as evidence.

## Negative control

None stated at plan time (positive acceptance controls added by `BD-269` are not negative controls); remains `obligation: control` until `N38b-34` registers its M2 proposal.
