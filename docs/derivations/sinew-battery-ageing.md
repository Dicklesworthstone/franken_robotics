+++
[[row]]
id = "KA-337"
carrier = "N15b-15"
tests = ["frob-conformance::sinew_ageing_ka_337_row (N15b-15)", "scripts/e2e/pilot_sinew_ageing.sh (N15b-15)"]
owing = "N15b-15"
+++

# Battery Capacity-Fade Ageing Law Pilot (Frontier, FACT)

## Protocol and Truth Status (KA-337)

`KA-337` compares the calendar + cycle capacity-fade ageing law against one published experimental
capacity-fade curve using that publication's own fitted coefficients (`N15b-15`, `KILL-SINEW-AGE`,
`GATE-GAUNT-08`, M6, G2 · host).

Because this row is a `FACT` sourced from an experimental pilot that has not yet been registered or
executed in `pilots.toml`, `N38a-12`'s loader holds `KA-337` in `obligation: rerun` (and not
eligible/passable) until `N15b-15` freezes its protocol, records the published curve, and attaches
the pilot ID and verified result receipt.

## Error Budget and Negative Control

- Falsifier tolerance: relative error at most $10\%$ of the published end-of-curve fade (`rel 0.10`).
- Negative control (`(set: N15b-15)`): perturbing the coefficient of the dominant fade term (the
  term carrying at least half of end-of-curve fade) by $30\%$ in the error-increasing direction
  (`N15b-15:dominant-coefficient-30pct`) shifts the endpoint by at least $15\%$ of the fade so
  the pilot must report falsified.
