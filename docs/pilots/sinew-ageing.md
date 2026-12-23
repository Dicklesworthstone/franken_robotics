# PILOT-SINEW-04 · Battery capacity fade between episodes

N15b-15 tests one Frontier proposal in WP-33. This protocol covers KA-337,
GATE-GAUNT-08 and the measurement branch of KILL-SINEW-AGE. The dated entry in
`crates/frob-conformance/registry/pilots.toml` freezes this file at sequence
`0001`. A result must cite that digest and a later sequence.

## Decision

Can a two-term model reproduce one published capacity-fade curve using the
authors' coefficients? The largest absolute error at any registered point may
be at most 10% of the measured fade at the last registered point. Equality
passes. A larger error falsifies the proposal for this condition.

The most this law could add is a design-margin calculation at end of life.
It has no effect on a new robot's verdict and offers no speed benefit. If
the falsifier holds, N15b-17 stays unfunded and N15b-14 supplies scenario
constants for both capacity fade and resistance growth. Even a successful
comparison leaves the second kill condition open. Lifecycle funding still
requires a card with coefficients better than `assumed`.

## Source and sampling rule

Use [Rotas et al., *Batteries* 12, 63 (2026)](https://doi.org/10.3390/batteries12020063),
equations (9)–(12), Table 3, sections 3.2.2–3.2.4 and Figure 5. The paper
fits this condition. Agreement counts at most as Parity on one curve. It
does not validate other cells, robot performance or resistance growth.
Page numbers below refer to the publisher's [28-page PDF](https://mdpi-res.com/d_attachment/batteries/batteries-12-00063/article_deploy/batteries-12-00063.pdf).

Use the experimental records from [Luh and Blank, RADAR4KIT,
2024](https://doi.org/10.35097/1947), licensed [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).
Their [data descriptor](https://doi.org/10.1038/s41597-024-03831-x) describes
the check-ups and cumulative charge counters. Attribute the extracted table
to Matthias Luh and Thomas Blank. The selection, units and calculations below
are changes made for this pilot. Neither the source archive nor a copy of
the journal figure belongs in the repository.

Select the nominal room-temperature, symmetric 1C, full-depth condition and
the first replicate by index, independently of its capacity readings. The
archive's *Cycling Experiment Cell Overview*, Parameters sheet, gives the
following selection.

| Field | Fixed value |
| --- | --- |
| Cell | LG INR18650HG2, NMC / graphite–SiO, nominal capacity 3 Ah |
| Condition | Parameter 43, replicate 1, slave 11, channel 04 |
| Cycling | 25 °C, 0–100% state of charge, 100% depth of discharge, 2.5–4.2 V |
| Charge and discharge | 1C each, 3 A magnitude |
| Source | `cell_eocv2_P043_1_S11_C04.csv` in `cell_eocv2.zip` |
| Archive member | BagIt manifest MD5 `f104826467bd846d2f71b4bd7d517b0c` for that ZIP |

The [RADAR archive, version 1](https://www.radar-service.eu/radar-backend/archives/zYYmSEIWMwoELRCK/versions/1/content)
stores the selected cell's ZIP local header and compressed data at bytes
59,891,513,055 through 59,891,628,307 inclusive. The pilot uses just this
range. Its SHA-256 is `c16a2f8cd04124fa253e06b14f2df7efed94817a87b1bf22518032ea0ef9adc8`.
The ZIP central directory gives CRC-32 `9abcb295` for the uncompressed
543,304 bytes. Their SHA-256 is `b9bfb9eb4845c1e0dbc18e7c4d601f9a389ef09d48f25344e370c518b8cf10a9`.
The whole-ZIP checksum is checked only on the alternate full-ZIP path.

Take **every** room-temperature check-up discharge, in time order, with
`cyc_condition = 2` and `cyc_charged = 0`. These are comparable 1/3 C
capacity measurements at 25 °C. Preserve the source rows in
`sinew-ageing-source.csv`. Include all points with measured capacity
strictly above 80% of nominal in the comparison, matching the domain of
section 3.2.4. Keep the initial check-up. No interpolation, averaging,
rounding to graph pixels, removal of outliers or substitution of another
cell is allowed.

Follow the data authors' [plotting code](https://github.com/energystatusdata/bat-age-data-scripts/blob/main/plot_result_data_comparison.py#L2442-L2455)
and [experiment configuration](https://github.com/energystatusdata/bat-age-data-scripts/blob/main/config_main.py#L258).

- Time in days is `(timestamp_s − 1665593100) / 86400`.
- Throughput in Ah is `total_q_chg_sum_Ah + total_q_dischg_sum_Ah`. This
  counts both directions, including check-ups, as prescribed by the absolute
  current in equation (12). The plot's equivalent full cycles divide this
  sum by twice nominal capacity. Equation (10) takes the sum in Ah.
- Measured fade is `1 − cap_aged_est_Ah / 3`. The dataset's `soh_cap`
  rescales capacity using an end-of-life floor, as documented on page 15
  of the data descriptor. It cannot be substituted for capacity retention.

Missing or nonfinite measurements, duplicate check-ups, decreasing counters,
fewer than two distinct eligible points or nonpositive terminal fade prevent
a verdict. Report the cause without changing the selection.

## Fixed law and units

For elapsed days `t` and charge throughput `A`, the proposal is
`f_Q = k_cal √t + k_cyc A` and `f_R = r_cal √t + r_cyc A`.
Only the capacity equation is tested. Use the temperature `T = 298.15 K`
and rate `C = 1`. Following section 3.2.3, the **model** uses an assumed
constant state of charge of 100% even though the experiment cycles through
the full window. Section 2.3.3 labels both state of charge and loss as
percentages. This pilot interprets them as dimensionless ratios, with
`s = 1` for 100%, following the units printed beside the coefficients.
Multiply by 100 only for percentage display. This interpretation is part
of the test. Do not fit a scale or offset to the measurements.

| Coefficient | Published value | Units | Source |
| --- | ---: | --- | --- |
| f | 0.4634 | day⁻¹ᐟ² | p. 12, §3.2.2 |
| g | 0.4917 | 1 | p. 12, §3.2.2 |
| h | −1416 | K in h/T | p. 12, §3.2.2 |
| a | 0.00000001398 | Ah⁻¹ K⁻² | p. 13, §3.2.3 |
| b | −0.00001131 | Ah⁻¹ K⁻¹ | p. 13, §3.2.3 |
| c | 0.002239 | Ah⁻¹ | p. 13, §3.2.3 |
| d | −0.02033 | K⁻¹ per C-rate | p. 13, §3.2.3 |
| e | 7.106 | per C-rate | p. 13, §3.2.3 |

Use the sign and exponent in equation (11) for `h/T`. The paper labels
`h` as inverse kelvin beside the fitted value. Dimensional consistency of
the printed quotient requires kelvin.

```text
k_cal = f exp(g s + h/T)
k_cyc = (a T² + b T + c) exp((d T + e) C)
error_i = |k_cal √t_i + k_cyc A_i − measured_i|
statistic = max_i(error_i) / measured_last
```

## Reproduction and control

After preregistration, use Python 3.11 or newer and `b3sum` in a fresh
scratch directory. Set `ARCHIVE` to the version 1 content URL above and
`OUT` to that directory. The data endpoint must return HTTP 206.

```sh
curl --fail --location --range 59891513055-59891628307 --max-filesize 115253 \
  --output "$OUT/P043.member" "$ARCHIVE"
python3 -IB tools/pilots/sinew_ageing.py build "$OUT/P043.member" "$OUT/replay"
```

The builder uses 42 significant decimal digits. It accepts the original
cell CSV or the full ZIP as alternatives and checks the same cell digest
on every path. After the result lands, `python3 -IB tools/pilots/sinew_ageing.py verify`
checks the registered values, spreadsheet, CSVs and receipt offline.

The spreadsheet `sinew-ageing.ods` must expose its inputs and formulas.
Export the points to `sinew-ageing.csv` and independently recompute them
with `bc -l`. Require agreement to 10⁻¹¹ absolute in fractional fade and
the same verdict. Report the earliest threshold violation and keep all
points in the record. An independent reviewer must recompute the first
and last eligible points by hand before acceptance.

For `dominant-coefficient-30pct`, compare the calendar and cycling
contributions at the final point. Choose the larger, calendar on a tie.
Multiply its coefficient by 1.30 if the endpoint prediction is at least
the observation, otherwise by 0.70. Leave every input and the other
coefficient unchanged. Rerun the entire comparison. The endpoint moves
by at least 15% of the original predicted fade. Its error must also reach
at least 15% of measured terminal fade. Require a falsified comparison
with that specific endpoint effect. A crash or missing output fails the
control.

The E0 host calculation uses one CPU core, no GPU and at most 10 minutes.
Record the source table, spreadsheet and CSV digests along with the point
values and the verdict. Convention 15 of `KNOWN_DRIFTS.md` governs script
exit status. A completed reproduction of a recorded falsification succeeds.
Missing evidence, a different verdict or a missed control fails.
