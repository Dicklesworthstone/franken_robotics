+++
rows = ["KA-656"]
carrier = "BD-355, BD-030, N25c-09, N25a-28, N25d-38"
+++

# augur-boundary-screen-65536 (KA-656)

- **KA-656** (`GATE-AUGUR-19`, `M4`, `FACT: planning pilot docking boundary 65,536 rows (to be re-run before a gate cites it)`): Guarded strict predicate on 65,536 rows of the docking boundary -> 34,590 admitted and 30,946 excluded, of which 1,820 are exact ties; no error after exact fallback; identical bytes on all placements. Control: Unguarded single precision: 452 false admissions and 23,438 false exclusions on the near grid (BD-355, BD-030, N25c-09).
  - Derivation: S = 2^28, H = 2^27, U_i = H + (i*65537 mod (H+1)), E_i = floor((U_i+H)/4) + ((i mod 9) - 4)*k; exact 4*E_i < U_i + H gives 34,590 admitted, 30,946 excluded (1,820 exact ties).
