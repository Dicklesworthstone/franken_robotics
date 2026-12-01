+++
[[row]]
id = "KA-008"
tests = ["sharp_lip_witness_migration (BD-035)", "referee_transactional_witness_step (BD-093)"]
carrier = "BD-035, BD-093"
+++

# Sustained Articulated Contact Rolling Around a Sharp Lip (`sharp-lip-witness`, KA-008)

- **Authority:** §1.7, §16, §33.11, Appendix M.2, `N00-KA`.
- **Classification:** `FACT` — reported sibling limit in `frankensim/crates/fs-contact/`;
  stays `obligation: rerun` until `BD-035` / `BD-093` verify witness migration on the referee site.

## Defect report and pinned sibling commit

- **Sibling repository:** `frankensim` (`FD-FSIM` in `franken-stack.lock`).
- **Source area named in defect report:** `frankensim/crates/fs-contact/` (`CONTRACT.md`, `src/sustained/solve.rs`).
- **Inspection commit cited in §1.7 (2026-11-21):** `483d09c682f2`.
- **Pinned sibling commit in `franken-stack.lock`:** `08e9195c6faea3363377b7fdfb6d6b07f5b552f3`.
- **Reported limit:** The existing sustained articulated contact path assumes fixed material witnesses
  and a fixed contact frame. When an articulated body rolls around a sharp lip, both the material
  witness and the contact frame change, so the referee's transactional step must migrate the witness.
