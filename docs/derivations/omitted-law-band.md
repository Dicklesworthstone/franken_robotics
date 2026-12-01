+++
[[row]]
id = "KA-017"
tests = ["omitted_law_exchangeability_alarm (BET-28)", "omitted_law_refuses_band (BD-393)"]
carrier = "BET-28, BD-393"
+++

# Omitted-Law Fixture for Calibration Bands (`omitted-law-band`, KA-017)

- **Authority:** §4 `BET-28`, Appendix M.4, `N00-KA`.
- **Classification:** `FACT` — quotes a recorded planning pilot (`675/675` correct in-class,
  `0/225` on the omitted law); remains `obligation: rerun` until `BET-28` / `BD-393` execute the
  pilot in this repository and record a live rerun receipt.

## Fixture specification

A calibration-band fixture with an omitted physical law passes every in-family residual check yet
reverses the engineering decision on the omitted-law subset (`0` of `225` correct in the recorded
pilot, versus `675` of `675` in-class). Under the conformance contract, either the exchangeability
alarm fires or a refusal is returned; no calibration band may be issued on omitted-law cases.
