+++
rows = ["KA-658"]
pilot = "PILOT-PT-01"
carrier = "N25c-12, N25c-10, BD-130, BD-042, N25d-37"
+++

# augur-stance-second-lowering (KA-658)

- **KA-658** (`GATE-AUGUR-01`, `M1`, `FACT: planning pilot BD-042 stance cross-check (to be re-run before a gate cites it)`): Stance classifiers against a conventional solver -> 11,520 of 11,520 states agree between two exact classifiers; 102 of 102 spot checks agree. Control: none stated.
  - Derivation: DESIGN proposed control (N25-KA/N38b-33): substituting weak support-polygon screen disagrees on 1,596 bodies.

What the control gives (`N38b-33`, `KA-658`, due `M1`): `NC-2683` (owner `N25-KA`/`N25d-37` first control, `frob-conformance/nc-2683`, substituting the weak screen that admits `1,596` bodies) and `NC-2684` (second record, `frob-conformance/nc-2684`, dropping the normal-force floor `f_i >= 0` in the second exact classifier) both break `11,520/11,520` agreement.
