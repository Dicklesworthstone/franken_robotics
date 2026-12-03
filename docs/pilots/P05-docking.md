# Plan-Time Pilots P04/P05/Three-Gain: Cart Docking Closed Form Re-Run Record (`BD-041`)

- **Bead:** `BD-041` (`WP-37`, Milestone `M0`, Gate `GATE-GAUNT-08`)
- **Ledger Records:** `PILOT-PT-06` (`SRC-CHK-06`, docking two gains) and `PILOT-PT-07` (`SRC-CHK-07`, docking three gains)
- **Evidence Class:** `Tested`, label `synthetic` (scalar 1-D zero-order-hold plant), determinism `D0` (exact reduced `i128` rational arithmetic in standalone standard-library-only crate `tools/pilots/docking_exact`; Python/SciPy/Z3 archive replays labelled `pilot`)
- **Scope & Limits (`synthetic`):** Scalar 3-tick 1-D cart model only. Uses **no** FrankenSim dynamics, **no** contact model, and **no** sensor pipeline; makes **no** speed claim and **no** physical product claim (an independently written scenario-tree linear program agrees on all 561 cells, so what survives is an interface and a discipline of counterexamples, not a new algorithm). No gate row cites these records as a product measurement.

---

## 1. Archive Fingerprints and Discrepancy Record (`SRC-REC-05`, `NAB-15`)

Both revisions of `planning/astra-10x-reproduction.zip` were fingerprinted, checked against `SRC-REC-05`, extracted into fresh isolated directories `target/pilots/<first-16-hex>/`, and verified against `SHA256SUMS`:

| Role | Git Revision | Size (bytes) | SHA-256 | Entries | `SHA256SUMS` Check | Match Status |
|---|---|---|---|---:|---|---|
| **Cited revision (compared first)** | `a635b91` | `241,568` | `0326e89d76b88a2aa7d198d53556f80ab131fe5a902113dd37f7f32e93b09a4f` | 161 (160 hashed) | ALL OK | Matched `SRC-REC-05` cited pair |
| **Working-tree revision (second result)** | `47e8e89` | `275,178` | `9620da42ec82c175209bbcea21ec71d376da31b687f4f2729e36c20476cd7980` | 179 (178 hashed) | ALL OK | Matched `SRC-REC-05` working-tree pair; all three docking drivers byte-identical to `a635b91` |

---

## 2. Replay Environment and Verbatim Archived Driver Output

- **Hardware fingerprint:** `Darwin-arm64` (Apple Silicon host)
- **Repository commit:** `4779fa68`
- **Interpreter / external tools (outside workspace):** `CPython 3.15.0`, `SciPy 1.18.1` (HiGHS LP backend), `NumPy 2.5.4`, `Z3 4.15.4` (64-bit)
- **Revision diff:** `0`-byte unified diff across `mor/repro/P04-docking.py`, `mor/repro/P05-docking-family.py`, and `followups/docking_support.py`, and identical stdout across both `a635b91` and `47e8e89`:

### `python3 -B -I mor/repro/P04-docking.py` (exit `0`)
```text
observed gain 1 commands 1/4 1/2 -3/4 final 1 0
observed gain 2 commands 1/4 0 -1/4 final 1 0
late-only observation: incompatible required base positions 1 and 1/2
```

### `python3 -B -I mor/repro/P05-docking-family.py` (exit `0`, 51 HiGHS LPs + 3 fixed-probe checks)
```text
{'cells': 561, 'admitted': 344, 'excluded': 217, 'equality': 9, 'late_excluded': 561}
U=3/4: fixed first command 1/4: epsilon < 1/8; optimized first command 5/8: epsilon < 5/16
at epsilon=5/16 both gains admit reading 15/16 but require distinct second commands -1/4 and -3/4
```

### `python3 -B -I followups/docking_support.py` (exit `0`, `Z3 4.15.4`)
```text
a first command avoiding this midpoint: unsat
common exact docking: unsat
common position error strictly under 1/65: unsat
bound attained for close pair at zero final velocity: sat
scale 1: nominal positives 34590/65536; rows forcing ambiguous close gains for every first pulse 65536/65536
scale 2048: nominal positives 34590/65536; rows forcing ambiguous close gains for every first pulse 65536/65536
```

---

## 3. Standalone Rust D0 Program (`tools/pilots/docking_exact`) and Source Hashes

The independent exact-rational re-derivation lives in the standalone standard-library-only crate `tools/pilots/docking_exact` (empty dependency tables, zero floating-point types enforced by `source_has_no_float_type`, conformance/mutation features `conformance` and `non-strict-docking-classifier` guarded by `compile_error!` in release builds per Round-4 review note 1 / `N41-24`), and is invoked directly by `crates/frob-conformance/tests/pilot_docking.rs` with zero duplicated arithmetic:

- `tools/pilots/docking_exact/Cargo.toml`: `sha256:828b3a39d9f61b6a4c0ec3684e16adb9675b66903dcc0cfa8b098fad4b3a846b`
- `tools/pilots/docking_exact/src/lib.rs`: `sha256:8603cdebf73a49d3f4a100cf40d8c0383ca81f5e0ca4c3bc6d1844aefa2fcc67`
- `tools/pilots/docking_exact/src/main.rs`: `sha256:5e009b7060842091a2aac7d9f16d70d1a0e03d94099365bbcc3010fe11eaeed4`
- `fixtures/pilots/cart_sill_dock_constants.toml`: `sha256:d40c774ff22631eaa507799a18e5e5ec2e90354f8494c3e9420ba9cf949a7c6a`

*(Note on `DEPENDENCY_ADMISSION.md`: under `N33a-07` / `N34p4-03` rule L-8, `DEPENDENCY_ADMISSION.md` is a purely generated view rendered exclusively from `receipts/admissions/` by `xtask check-generated`, so it is never hand-edited; the canonical program counts and hashes are recorded here, in `docs/derivations/docking-fixture.md`, and in the appended `PILOT-PT-06`/`PILOT-PT-07` ledger results.)*

### Exact Figure Reconciliation (Zero Discrepancies)

| Metric / Witness | Plan / Ledger Expected | Cited `a635b91` | Working `47e8e89` | Rust `docking_exact` (D0) | Status |
|---|---|---|---|---|---|
| Boundary formula (`boundary_formula`) | `ε < (U + 1/2)/4` | Exact | Exact | `2j < 32 + i` | Exact match |
| Grid cells (`cells_total`) | `561` | `561` | `561` | `561` | Exact match |
| Admitted cells (`cells_admitted`) | `344` | `344` | `344` | `344` | Exact match |
| Excluded cells (`cells_excluded`) | `217` | `217` | `217` | `217` | Exact match |
| Boundary cells (`cells_on_boundary`) | `9` (even `k`: `(0,16)..(16,24)`) | `9` | `9` | `9` | Exact match |
| LP cells agreed (`lp_cells_agreed`) | `561` | `561` | `561` | Python HiGHS (`pilot`) | Exact match |
| Late-packet excluded (`late_packet_cells_excluded`) | `561` | `561` | `561` | `561` | Exact match |
| Fixed-design LPs agreed (`lp_checks_agreed`) | `51` | `51` | `51` | Python HiGHS (`pilot`) | Exact match |
| Equality reading at `U=3/4, p=5/8, ε=5/16` | `15/16`, `u1 ∈ {-1/4, -3/4}` | Exact | Exact | Exact | Exact match |
| Added gain (`added_gain`) | `33/32` | `33/32` | `33/32` | `33/32` | Exact match |
| Exact docking satisfiable (`exact_docking_satisfiable`) | `false` (`unsat`) | `unsat` | `unsat` | `false` | Exact match |
| Worst error lower bound (`worst_error_lower_bound`) | `1/65 m` at `c = 64/65` | `1/65` (`sat`) | `1/65` (`sat`) | `1/65` (`(1/2, -1/65, -63/130)`) | Exact match |
| Corpus positives reversed (`s = 1`, `s = 2048`) | `34,590 / 65,536` | `34590/65536` | `34590/65536` | `(34590, 65536)` both scales | Exact match |
| Non-strict control (`<=` vs `<`) | `353` admitted (`9` changed) | — | — | `353` (`9` changed, all boundary cells) | Caught |

### Arithmetic Rows of `fixture:cart-sill-dock` (Exact Rationals + `u128` Integer Square Roots)

| Row | Design A (`r = 60 mm`) | Design B (`r = 75 mm`) | Exact Form |
|---|---|---|---|
| Total mass | `8.000 kg` | `8.225 kg` | `8`, `329/40` |
| Tread force cap (`2 × 0.2 N·m/A × 6 A / r`) | `40 N` | `32 N` | `40`, `32` |
| Lip lever `√(2rh − h²)` at `h = 12 mm` | `36.000 mm` | `40.694 mm` | `√1296 = 36` exact; `√1656` |
| Friction demand `lever / (r − h)` | `0.7500` | `0.6459` | `36/48 = 3/4` exact; `√1656 / 63` |

---

## 4. Ledger Results and `CX-018` Status

- **`PILOT-PT-06` (`SRC-CHK-06`):** Results appended via `cargo run -p frob-conformance --example pilots -- append-result` for both `a635b91` (cited, receipt `blake3:fedaf60762e8411249e813368bb06d8d53f7e8d8fd9fb27ff0a08238482c7551`) and `47e8e89` (working tree, receipt `blake3:c19a83f14497ccd6de2232c286617aee29a60acb726639f0f1788a5a53b3de26`); derives `reproduced` (`cited_revision_run: true`).
- **`PILOT-PT-07` (`SRC-CHK-07`):** Results appended via `cargo run -p frob-conformance --example pilots -- append-result` for both `a635b91` (cited, receipt `blake3:6efea1adc6c8926953736b67a1a2c341d3c048d987043ca5f85ebedbe84e63a5`) and `47e8e89` (working tree, receipt `blake3:a4e095d89400158c9c0aa4d4c46a6684351f69a8c47173487374d5e765ee3969`); derives `reproduced` (`cited_revision_run: true`).
- **D0 Determinism & Wall Time (`tools/pilots/docking_exact`):** Verified on Linux x86_64 (`ovh-b`, `j-30135709520103284`): debug runs `15.87 ms` / `15.92 ms`, release runs `2.42 ms` / `3.12 ms` (< 1 s target), all four producing byte-identical JSON digest `sha256:28427bb88125aefbb410bdb4e8fc410f07fa45ad7b1c2aed2fcfee3d8bc0aea1`.
- **`CX-018` (step 10):** `CX-018` depends on both `PILOT-PT-07` (docking third gain, now `reproduced`, cited receipt `blake3:6efea1adc6c8926953736b67a1a2c341d3c048d987043ca5f85ebedbe84e63a5`) and `PILOT-PT-17` (wheel-loop feedforward, owned by `N38a-11`, still `registered`). Per `BD-041` step 10, `CX-018` remains `rerun = false` until `N38a-11` reproduces `PILOT-PT-17` and records the ordered receipt pair; `scripts/e2e/pilot_docking.sh` logs `PILOT-PT-07`'s derived status and BLAKE3 receipt hash under `CX-018`.
