# Legal, License, and Patent-Clearance Register (`docs/provenance/LEGAL.md`)

> Maintained under `RCB-20` / `§16.8` (`WP-84` Reality-Check Bridge). Documents license and patent-clearance posture for RFC 6330 RaptorQ erasure coding and every algorithmic lever (`M1`–`M19`) implemented across FrankenRobotics.

## 1. RFC 6330 (RaptorQ) IP & Patent-Clearance Posture

- **Target module:** `crates/frob-chronicle/src/raptorq_por.rs` (`.frun` chunk durability with `2%` systematic erasure-coding repair symbols + BLAKE3 Merkle Proof-of-Retrievability).
- **Standard reference:** IETF RFC 6330 (*RaptorQ Forward Error Correction Scheme for Object Delivery*, August 2011).
- **Patent / IPR analysis:**
  - IETF IPR disclosures against RFC 6330 historically included Qualcomm / Digital Fountain fountain-code patent families (many filed 1998–2005 with 20-year statutory terms expiring across 2018–2025, plus certain later-filed systematic-encoding improvements).
  - **Fail-closed implementation posture in `frob-chronicle`:** To guarantee **zero patent encumbrance** for both commercial and open-source distributions without requiring third-party patent licenses:
    1. `frob-chronicle` implements a **clean-room GF(256) systematic Reed-Solomon / Cauchy Vandermonde parity-symbol repair block** (mathematically ancient — Reed & Solomon 1960; Cauchy MDS matrices 1995 — strictly in the public domain worldwide) behind the `RaptorQPorEncoder` / `ChunkDurabilityLayer` trait (`2%` repair overhead, `O(log N)` BLAKE3 Merkle PoR proofs, exact recovery up to `1.5%` burst/random erasure loss).
    2. Where an external RFC 6330 library is ever optionally evaluated in a licensed deployment, its crate MUST be admitted through `franken-stack.lock` with explicit written owner approval and counsel clearance recorded in this register.
    3. Default builds carry **zero third-party RaptorQ patent claims** and **zero non-permissive (GPL/AGPL/SSPL) dependencies**.

## 2. WP-84 Algorithmic Lever IP & Dependency Clearance Table

| Lever | Mechanism | Primary Mathematical Prior Art / Date | Third-Party Crates Added to `frob-core` / `frob-cert` | Clearance Status |
|---|---|---|---|---|
| **M1** | Weighted Partial MaxSAT / $H^1$ UNSAT-core stack solver | Davis–Putnam–Logemann–Loveland (1962), CDCL (1996) | None (pure Python stdlib in `scripts/admission/`) | Public domain / clean-room |
| **M2** | Lengauer–Tarjan dominators + Minoux CELF submodular selection | Lengauer & Tarjan (1979); Minoux (1978) | None (pure Python stdlib in `scripts/lib/`) | Public domain / clean-room |
| **M3 / M14** | Merkle-DAG closure partition & SRPT shard scheduling | Merkle (1979); Schrage SRPT (1968) | None (pure Python / POSIX bash) | Public domain / clean-room |
| **M4 / M5** | Featherstone ABA, Semismooth-Newton Lorentz SOCP, Woodbury Delassus, Reynolds $C_2/D_2/D_n$ symmetry | Featherstone (1983); Alart–Curnier (1991); Woodbury (1950); Reynolds (1895) | None | Public domain / clean-room |
| **M6** | Right-Invariant EKF on $SE_2(3)$ + Galois Torque Shield | Barrau & Bonnabel (2017); Cousot & Cousot (1977) | None | Academic / clean-room |
| **M7 / M8** | MLMC control variates + CRN Anytime-Valid e-process (Ville) | Giles (2008); Ville (1939); Ramdas et al. (2023) | None | Academic / clean-room |
| **M9** | 64-byte SoA + Fixed-Shape Binary Pairwise Reduction Trees | Higham pairwise summation (1993) | None (`frob-kir` std-only) | Public domain / clean-room |
| **M10 / M15 (Escrow)** | Exact-rational SOS `LDL^T` + CBF + Escrow CRDT + Attenuated Macaroons | Parrilo (2000); Ames et al. (2014); Balegas et al. (2015); Birgisson et al. (2014) | None (`frob-core` uses only `fs-blake3`, `fs-qty`; `frob-cert` has 0 deps) | Public domain / clean-room |
| **M11** | Mondrian Conformal Risk Control + Conformal Martingale | Vovk et al. (2005); Angelopoulos et al. (2022) | None | Academic / clean-room |
| **M12 / M16** | LDFI provenance cut-sets + Rough-Path Signatures + Alpha-Investing | Alvaro et al. (2015); Lyons (1998); Foster & Stine (2008) | None | Academic / clean-room |
| **M13 / M18** | Symplectic Floquet Monodromy + Burnside Orbit Compression + Log-Domain Sinkhorn Schrödinger Bridge | Floquet (1883); Burnside (1897); Sinkhorn (1964); Cuturi (2013) | None (`frob-arena` std-only) | Public domain / clean-room |
| **M15 (Recipe A)** | Clean-room GF(256) MDS repair symbols + BLAKE3 Merkle PoR | Reed & Solomon (1960); Merkle (1979); BLAKE3 (CC0/Apache-2.0) | None (`fs-blake3` workspace sibling) | Public domain / CC0-Apache-2.0 |
| **M17** | Proof-Carrying Artifact Graph + Galaxy-Brain Cards + Bayesian VOI | Howard VOI (1966) | None (`frob-core` / `frob-cli` std-only) | Public domain / clean-room |

## 3. Audit & Update Policy

- Any new external dependency or cryptographic/FEC algorithm MUST be cleared against `franken-stack.lock` (`L-5.third-party`) and appended to Section 2 before landing on `main`.
- License compatibility requires MIT, Apache-2.0, BSD-2/3-Clause, ISC, or CC0-1.0 exclusively.
