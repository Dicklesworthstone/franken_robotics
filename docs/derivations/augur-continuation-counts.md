+++
rows = ["KA-655"]
carrier = "N25d-21, N25d-22, N25d-23, N25d-24, N25d-39"
+++

# augur-continuation-counts (KA-655)

- **KA-655** (`GATE-AUGUR-22`, `M6`, `FACT: literature counts (Dietmaier/Raghavan-Roth 40 and 16; to be re-read before a gate cites it)`): Stewart-Gough forward kinematics; 6R inverse kinematics -> 40 and 16 solutions. Control: none stated.
  - Derivation: DESIGN proposed control (N25-KA/N38b-33): tracker dropping one path reports 39 roots and must be labelled Partial, never Complete.

What the control gives (`N38b-33`, `KA-655`, `NC-2680`, linked owner `N25-KA`/`N25d-39`, `frob-conformance/nc-2680`, due `M6`): dropping one path near a singular point without recording `lost = 1` reports `39` Stewart-Gough roots labelled `Complete` instead of `40`.
