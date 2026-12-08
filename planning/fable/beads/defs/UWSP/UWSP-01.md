---
key: "UWSP-01"
title: "frob-weights foundation: bounded frob-core-only SafeTensors reader and content-addressed store, BD-036 stride-safe bridge, .fwpatch format, ULP guard, inspect/diff/compose/bisect"
type: "feature"
priority: 0
milestone: "M0"
labels: ["m0", "wsp", "frob-weights", "frontier"]
parent: "WP-82"
deps: ["BD-005", "N37-REF", "NWSP-REF", "UBR-01", "VERBS-weights", "STD-E2E", "STD-TEST"]
needs: []
related: ["BD-036", "BD-307", "N23a-13", "N23a-15", "N33a-07", "N33a-22", "N37-05", "N37-07", "N37-08", "N37-14", "UWSP-02", "UWSP-03", "UWM-01"]
gates: ["GATE-WSP-01"]
plan_refs: ["§6.3", "§23.8", "§33.3", "§33.11", "§34.2"]
---
## Background

Weight-Space Programming (WSP) only becomes trustworthy engineering when every neural checkpoint and every surgical weight delta is immutable, content-addressed, lineage-tracked, precision-honest, and interoperable with the rest of FrankenRobotics's evidence ledger. Without a canonical patch container and precision guard, surgical edits silently corrupt across `bf16`/`fp16`/`f32` conversions, collide when stacked, or break byte-stride vs. element-stride boundaries between `FrankenNumPy` and `FrankenTorch` conventions.

This bead creates **`crates/frob-weights`** (`Layer::Core(4)`, rank 8, admitted by `ADR-WS-09`) natively in safe Rust. At M0 the crate depends on **`frob-core` only** (FACT, read 2026-11-29: `crates/frob-weights/Cargo.toml` lists `frob-core` as its one dependency). It interoperates with two owner sibling formats without linking them:
- **SafeTensors (the format `FrankenTorch`'s `ft-serialize` reads and writes):** read and written by this crate's own hand-written, bounded reader and writer (`crates/frob-weights/src/safetensors.rs`), byte-compatible with the standard layout, so a checkpoint written here loads in `ft-serialize` and a standard file loads here.
- **Stride conventions (`FrankenNumPy`'s signed byte strides vs `FrankenTorch`'s unsigned element strides):** handled by typed stride types in `crates/frob-weights/src/stride.rs` (`ByteStrides`, `ElementStrides`, `ADR-WSP-04`) that implement `BD-036`'s rule (no bare stride tuple crosses the boundary), preventing the known element-12 vs. element-3 corruption defect `FD-FNP-01`.

Any link to an `ft-*` or `fnp-*` crate needs its own admission record (`N33a-07`: an admission is never inherited). None exists for `frob-weights`: `N33a-22` admits FrankenTorch CPU crates at M2 for `frob-learn` only, and `BD-036` confines franken_numpy to `frob-chronicle`, `frob-conformance` and `bindings/frob-gymnasium`.

A checkpoint is hostile data until a bounded reader has accepted it (the safety chapter's rule, `N37-07`: "weights are hostile data"). The reader in this crate is therefore written for hostile input: every length, offset, count and value is checked before it is used, and its two readers have fuzz targets in `N37-05`'s form.

Metadata keys are the learning chapter's checkpoint keys (`N23a-13`) plus one. Every checkpoint and `.fwpatch` this crate writes carries `frob.digests/1` in `N23a-13`'s value form and `frob.authorization/1` (all three no-authorization flags constant `false`); a patched checkpoint keeps its parent's `frob.policy/1` manifest unchanged; every `.fwpatch` and patched checkpoint also carries `frob.weightpatch/1`. `N37-07`'s reader registers all four keys.

## Scope

In:
- Crate skeleton `crates/frob-weights` (`Cargo.toml` with `frob-core` as the one dependency, `CONTRACT.md` with all ten mandatory sections, `contract.toml`), zero `unsafe`, admitted by `cargo xtask check-layers` and `check-contracts`, governed by the five decision records on disk: `docs/adr/ADR-WSP-01-algebraic-vs-gradient-boundary.md`, `docs/adr/ADR-WSP-02-tikhonov-soft-nullspace.md`, `docs/adr/ADR-WSP-03-dual-symmetry-modes.md`, `docs/adr/ADR-WSP-04-stride-and-ulp-guards.md`, `docs/adr/ADR-WSP-05-safetensors-and-fwpatch-format.md`.
- `WeightId` (`w:<blake3-hex>`) and `PatchId` (`wp:<blake3-hex>`) content-addressed canonical identity types + SafeTensors store over this crate's bounded reader and writer (byte-compatible with `ft-serialize` and the standard layout).
- **Bounded hostile-input reader** for SafeTensors checkpoints and `.fwpatch` containers: header-length cap, file-size cap, tensor-count cap, code-payload sniff, offsets in bounds and non-overlapping (the tensors tile the buffer exactly), dtype × shape product in checked arithmetic, finiteness scan, dtype and rank allowlist, metadata-key rule, authorization-flag check; refusals `FROB-REF-828` (code payload or weight layout, `N37-REF`), `FROB-REF-832` (over a size limit, `N37-REF`), `FROB-REF-816` (authorization flags missing or not `false`, `N37-REF`) and `FROB-REF-503` (digest or lineage mismatch, `NWSP-REF`).
- Fuzz targets in `N37-05`'s form for the two readers (`crates/frob-weights/fuzz_targets/`), with a crafted hostile-file corpus and a seeded smoke run in the unit tests.
- Typed stride-safe conversion module `frob_weights::stride` (with `frob_weights::bridge` as its boundary entry) converting between unsigned element strides (`FrankenTorch` convention) and signed byte strides (`FrankenNumPy` convention) by `BD-036`'s rule.
- Canonical `.fwpatch` format (`schema = "frob.weightpatch/1"`): SafeTensors container storing sparse/dense delta tensors (`<tensor_name>.delta` or `(indices, values)` sparse representation), `parent_weight_id`, `patched_weight_id`, `operator_kind`, `target_dtype`, `params_modified` (elements of the parent the patch changes), `params_appended` (elements of the `append.<tensor>` entries: residual slots and compiled modules), `edit_dof` (degrees of freedom of the change to existing tensors: k(m + d) for a factored rank-k delta of an m × d tensor, the changed-element count for every other delta), `params_total` (the parent's element count), `frobenius_norm_delta`, `ulp_fidelity_ratio`, `lineage_parents`, `frob.digests/1`, and `frob.authorization/1`; read through the same bounded reader with the patch-specific checks below.
- **Dtype-Aware ULP Underflow Guard (`FROB-REF-504`):** exact IEEE-754 `f32`, `fp16`, and `bf16` rounding simulator checking $\|\operatorname{quant}(\theta + \Delta\theta) - \operatorname{quant}(\theta)\|_F$ against $\|\Delta\theta\|_F$ before committing any patch.
- Deterministic patch algebra & verbs wired into `frob-verbs` (behind `frob-weights` handler): `weights.inspect`, `weights.diff`, `weights.compose` (with pairwise subspace/index conflict detection raising `FROB-REF-506`), and `weights.bisect` (`O(log N)` binary search over a patch stack given a typed, content-addressed predicate file; never a command line).
- Comprehensive unit tests + E2E script `scripts/e2e/wsp_store_and_patch.sh`.

Out: counterfactual X-Ray, dormant-neuron scanner, Tikhonov $P_\lambda$, and Dual Symmetry projection (`UWSP-02`); the 5 surgical edit operators and `weights.patch` (`UWSP-03`); 5-stage gauntlet and `frob-cert` `weight-patch-audit` (`UWSP-04`); the world-model runtime for the partner's model (reported at 1B parameters, HYPOTHESIS; `UWM-01`); the 10⁷-execution fuzz campaign and gate record of `GATE-SAFE-07` (`BD-307`); the import-profile registry (`N37-05`); the policy-family allowlist (`N37-08`); any `ft-*` or `fnp-*` link (each needs its own `N33a-07` record).

## Technical approach

1. **Five governing decision records (the files on disk under `docs/adr/`):**
   - `ADR-WSP-01-algebraic-vs-gradient-boundary.md`: direct algebraic weight surgery is a first-class, non-gradient repair plane restricted to five typed operators; broad distribution shifts belong to gradient training (`frob-learn`); frontier agents act strictly offline on `<= 4096 B` briefs and never sit in a control loop; every checkpoint and `.fwpatch` carries constant-`false` `frob.authorization/1`.
   - `ADR-WSP-02-tikhonov-soft-nullspace.md`: the Tikhonov soft null-space projector $P_\lambda$, the empirical leakage gate (`FROB-REF-505`) and the incremental `AnchorBank` that protects earlier patches.
   - `ADR-WSP-03-dual-symmetry-modes.md`: the three symmetry modes (exact group, empirical Procrustes with `FROB-REF-509`, output-level mode) (`UWSP-02`).
   - `ADR-WSP-04-stride-and-ulp-guards.md`: distinct `ByteStrides` / `ElementStrides` types (`BD-036`, `CX-218`) and the dtype-aware ULP guard (`FROB-REF-504`).
   - `ADR-WSP-05-safetensors-and-fwpatch-format.md`: SafeTensors as the canonical checkpoint and `.fwpatch` container (no pickle, no ONNX), `frob.digests/1` and `frob.authorization/1` verified on decode (`FROB-REF-503` for a digest mismatch and `FROB-REF-816` for the flags, as this bead builds them), `.fwpatch` composition with conflict refusal (`FROB-REF-506`) and $\lceil \log_2 N \rceil$ bisection.

2. **Core Rust types (`crates/frob-weights/src/`):**
   ```rust
   #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
   pub struct WeightId(pub [u8; 32]); // displays as "w:<64-hex>"

   #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
   pub struct PatchId(pub [u8; 32]);  // displays as "wp:<64-hex>"

   #[derive(Clone, Copy, Debug, PartialEq, Eq)]
   pub enum TensorDtype { F64, F32, Bf16, F16 }

   pub struct UlpFidelityReport {
       pub target_dtype: TensorDtype,
       pub raw_delta_frobenius: f64,
       pub quantized_delta_frobenius: f64,
       pub retained_ratio: f64,      // quantized / raw; < 0.50 or == 0.0 => FROB-REF-504
       pub zeroed_elements: usize,
   }

   pub struct WeightPatchManifest {
       pub schema: String,           // "frob.weightpatch/1"
       pub patch_id: PatchId,
       pub parent_weight_id: WeightId,
       pub patched_weight_id: WeightId,
       pub operator_kind: String,
       pub target_dtype: TensorDtype,
       pub params_modified: u64,         // elements of the parent the patch changes
       pub params_appended: u64,         // elements of the append.<tensor> entries
       pub edit_dof: u64,                // sum of k(m+d) over factored deltas + changed elements of the others
       pub params_total: u64,            // elements of the parent
       pub frobenius_norm_delta: f64,
       pub ulp_fidelity_ratio: f64,
       pub authorization: NoAuthorizationFlags, // execution_authorized/hardware_safety_signoff/sim_to_real_certified ALL false
   }

   pub struct ReaderCaps {               // one profile; no verb flag changes it
       pub max_bytes: u64,
       pub max_header_bytes: u64,
       pub max_tensors: u32,
       pub max_rank: u8,
       pub dtypes: &'static [TensorDtype],
   }
   ```
   - Canonical hashing (D0): tensors sorted lexicographically by name; `WeightId = BLAKE3("frob.weight/1" || sorted(name, dtype, shape, canonical_le_bytes))`. Metadata re-ordering cannot alter `WeightId`.

3. **Bounded reader (`frob_weights::safetensors::decode_and_verify`, the one entry for checkpoints and patches).** Checks run in this order and stop at the first failure (the order follows `N37-07`'s `read_plain` and every code has `N37-REF`'s or `NWSP-REF`'s meaning; where this reader's answer differs from `N37-07`'s, the check says so):
   1. Sniff the first 16 bytes against the code-payload table (pickle stream `80 02` to `80 05`; zip `50 4B 03 04`; HDF5 `89 48 44 46 0D 0A 1A 0A`; NumPy array file `93 4E 55 4D 50 59`; executables and bitcode) → `FROB-REF-828`, `observed` = the kind. The pickle signatures are not applied when `8 + N <= len` and byte 8 is `{`: a SafeTensors header length of 640, 896, 1,152 or 1,408 bytes (plus any multiple of 65,536) begins with `80 02` to `80 05`, and such a file is a SafeTensors container, not a pickle stream (`N37-07`'s table has no such exception, so its reader refuses these files).
   2. `len <= caps.max_bytes`, header length `N <= caps.max_header_bytes`, `8 + N <= len` (checked addition) → `FROB-REF-832` (`limit`, observed, limit, profile) for the two caps; `FROB-REF-828` (`not-plain-layout`) for an inconsistent length.
   3. Header JSON through `frob_core::json::admit` with nesting depth at most 4, duplicate member names an error, and at most `caps.max_tensors` tensor entries (`FROB-REF-832` above the cap).
   4. Per tensor: name matches `^[A-Za-z0-9_.]{1,256}$`; `dtype` in `caps.dtypes`; rank at most `caps.max_rank`, every dimension at least 1 (a rank-0 scalar holds one element); `end - begin = (prod dims) * sizeof(dtype)` computed in checked 128-bit arithmetic; `begin <= end <= buffer length` → otherwise `FROB-REF-828` (`layout-mismatch`, naming the tensor).
   5. No hidden bytes: sorted by `begin`, the tensors tile the buffer exactly (the first begins at 0, each begins where the previous ends, the last ends at the buffer length). A gap, an overlap or trailing bytes is `FROB-REF-828` (`unaccounted-bytes`).
   6. Finiteness: every element of every floating tensor is finite, checked on the bit pattern (exponent field all ones is non-finite, for `F64`, `F32`, `BF16` and `F16`); the first offender is reported as tensor name and flat index, with the count → `FROB-REF-828` (`non-finite-value`).
   7. `__metadata__`: values are strings; the registered keys are `frob.policy/1` (the policy manifest, kept as data and never parsed here), `frob.digests/1`, `frob.authorization/1` and `frob.weightpatch/1` (read by the same bounded JSON reader). On a file this system wrote (it carries `frob.digests/1`) any other key is `FROB-REF-828` (`unknown-metadata-key`); on an external file other keys are kept as untrusted text, shown by `weights.inspect`, never interpreted and never part of `WeightId` (`N37-07` refuses them).
   8. `frob.authorization/1` through `frob_core::auth::check_carried`, the check `N37-07`'s `admit` uses: on a file this system wrote the key is required, and a missing key, `true`, `"false"` or an extra member is `FROB-REF-816`; on an external file the key is optional and, when present, passes the same check. Then `frob.digests/1`, whose value has `N23a-13`'s form `{"manifest":"<blake3>","weights":"<blake3>"}`: `weights` is BLAKE3 over the tensors' bytes in buffer order, which is the layout order a trainer-written checkpoint is stored in (`N23a-15`), and the writer keeps a parent's tensor order in its patched checkpoint, appended tensors after the parent's; `manifest` is BLAKE3 of the canonical JSON of `frob.policy/1`, or of `frob.weightpatch/1` on a file without a policy manifest, or of `{}` on a file with neither. When the key is present both members must equal the recomputed digests, and on a patched checkpoint `patched_weight_id` must equal the recomputed `WeightId` (a `.fwpatch`'s is checked when it is applied to its parent) → otherwise `FROB-REF-503` (`N37-07`'s `admit` answers a digest mismatch with `FROB-REF-828`, `layout-mismatch`).
   - DESIGN caps, under the importer name `wsp-checkpoint` (distinct from `N37-07`'s importer `weights`, whose `default` profile is 64 MiB and 1,024 tensors). Profile `default`: `max_bytes` 4,294,967,296 (4 GiB; a 1B-parameter checkpoint in `bf16` is about 2 GiB), `max_header_bytes` 1,048,576, `max_tensors` 16,384, `max_rank` 6, dtypes `F64`, `F32`, `BF16`, `F16`. Profile `fuzz`: `max_bytes` 1,048,576, `max_header_bytes` 65,536, `max_tensors` 64, same rank and dtypes. At M0 the two profiles are constants of this crate, raised only by a change to the crate; when `N37-05`'s import-profile registry is in force (M1) they become rows of that registry under importer `wsp-checkpoint`, with the same values.
   - **`.fwpatch` bounds (on top of the eight checks):** the `frob.weightpatch/1` value is admitted by the same bounded JSON reader; `params_modified` equals the recount of changed elements in the `delta.<tensor>` entries (the nonzero elements of a dense delta, or the count of a sparse pair), `params_appended` equals the element count of the `append.<tensor>` entries, `edit_dof` equals the sum of k(m + d) over factored deltas plus the changed-element count of the other deltas (a factored rank-k delta of an m × d tensor is stored as `delta.<tensor>.u`, m × k, and `delta.<tensor>.v`, d × k, applied as U Vᵀ, with k ≥ 1 and both factors finite), and `params_total` the parent's element count; every `delta.<tensor>` names a tensor of the parent with an equal shape and every `append.<tensor>` is declared in the manifest; a sparse `(indices, values)` pair has equal counts, indices strictly increasing (no duplicates) and every index below the parent tensor's element count (checked); `lineage_parents` holds at most 1,024 entries (DESIGN). A violation is `FROB-REF-828` (`layout-mismatch`).
   - **Fuzz targets (`N37-05`'s form):** `safetensors_reader(&[u8])` and `fwpatch_reader(&[u8])` in `crates/frob-weights/fuzz_targets/`, each running the real reader under the `fuzz` profile with the oracle: `Ok`, or `Err` with a registered refusal (`503`, `816`, `828`, `832`); no panic; no call longer than 1 s; peak allocation at most 64 times the input length plus 1 MiB; on `Ok`, the canonical re-encoding yields the same `WeightId`. At M0 the unit tests drive both targets over the crafted corpus plus a seeded mutational loop (bit flips, byte insertions and deletions, length-field rewrites) whose stream is a counter-based function of (seed, target, index). From M1 the same functions are driven by `cargo run -p frob-conformance --example fuzz -- --target <t> --executions <N> --seed <s>` (`N37-05`), and the 10⁷-execution campaign of `GATE-SAFE-07` is `BD-307`'s.

4. **Exact `bf16`/`fp16` rounding & ULP guard:**
   - Implement exact IEEE-754 round-to-nearest-even conversion `f64 -> bf16 -> f64` and `f64 -> f16 -> f64` in pure safe Rust (zero external crates required, tested against hand-computed rounding tables).
   - When applying $\Delta\theta$ to $\theta$ at `target_dtype`, compute `quant_delta = quant(theta + delta) - quant(theta)`. If `raw_delta_frobenius > 0.0` and (`quantized_delta_frobenius == 0.0` or `retained_ratio < 0.50`), refuse with **`FROB-REF-504`** naming the tensor, dtype, observed ULP retention ratio, and recommending `SafeResidualSlot` in `f32`!

5. **Patch composition & `O(log N)` bisection:**
   - `weights.compose(parent, [p1, p2, ...])`: verifies every patch's lineage/digest (`FROB-REF-503`), checks pairwise tensor-slice overlap & active subspace cosine similarity (`|cos| > conflict_thresh` on overlapping non-orthogonal blocks raises **`FROB-REF-506`** with exact colliding tensor name & cosine!), applies deltas in deterministic order, runs ULP guard (`FROB-REF-504`), and emits a composed `.fwpatch` recording all constituent `PatchId`s.
   - `weights.bisect(parent, [p1..pN], predicate)`: applies prefix `p1..p_mid` in a scratch store, evaluates the deterministic pass/fail predicate, and locates the exact first failing patch index in $\lceil \log_2 N \rceil + 1$ steps, verifying that excising that single patch restores `pass` (or honestly reporting a multi-patch interaction!).
   - The predicate is a `frob.weights.predicate/1` file read by the bounded JSON reader: a kind from a closed list compiled into this crate with typed parameters and content-addressed inputs (at M0 one kind, `tensor-check`: named tensors of the patched checkpoint against expected values within a declared tolerance, the expected values held in a SafeTensors file read by the bounded reader). No field is a command line, a shell string, an environment variable or a host path outside the path jail, and the verb spawns no process (the rule `N37-14` states for workers). A member outside its kind's schema (a `cmd` field, for example) or a kind outside the list is `FROB-REF-802` (input validation, `pointer` at the member or the kind), and a path outside the jail is `FROB-REF-734` (`N37-REF`), each before any patch is applied. Later beads add kinds to the list.

6. **Evidence & layer discipline:**
   - Outputs carry `ClaimProduct` with evidence class `Tested` (or `Known answer` for exact digest/diff/ULP arithmetic), determinism class `D0` for canonical hashing/diff/ULP checks and `D2` for tensor operations, `reality: no-claim`, and all three authorization flags `false`.
   - Allowed Cargo dependencies at M0: `frob-core` only. Internal crates of a lower layer or rank (`frob-lie`, `frob-algebra`) may be added when a mechanism needs them. An `ft-*` (`ft-serialize`, `ft-nn`, `ft-autograd`) or `fnp-*` (`fnp-io`, `fnp-linalg`) crate is linked only after its own admission record (`N33a-07`) cites a commit whose `Cargo.lock` contains it. Forbidden: `frob-fsim`, `frob-worldmodel`, any Layer 5–7 crate.

## Acceptance criteria

- [ ] `crates/frob-weights` builds cleanly via `rch` with zero warnings and zero `unsafe`, passes `cargo xtask check-layers` and `check-contracts`, and ships `CONTRACT.md` (all 10 sections); its `CONTRACT.md` cites the five decision records by their file names on disk (`ADR-WSP-01-algebraic-vs-gradient-boundary.md` through `ADR-WSP-05-safetensors-and-fwpatch-format.md`), and every file it cites exists.
- [ ] `docs/adr/ADR-WSP-05-safetensors-and-fwpatch-format.md` states what this bead builds: `frob.digests/1` in `N23a-13`'s value form (no per-tensor digest map inside it), the registered metadata keys of check 7, `FROB-REF-816` for the authorization flags, `FROB-REF-828` and `FROB-REF-832` for the reader's layout and size checks, `FROB-REF-503` for digest and lineage mismatches only, and the writer's tensor order (FACT, read 2026-11-29: its decision 2 puts a per-tensor digest map plus `WeightId` in `frob.digests/1` and sends every decode failure, flags included, to `FROB-REF-503`, and its decision 1 sorts the buffer by tensor name).
- [ ] `docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md` states the admission of `frob-weights` as built: a crate that links `frob-core` only, with a boundary justification that holds for it (FACT, read 2026-11-29: its decision 1 gives `Reason::Dependency` and justifies the crate as isolating the `FrankenTorch` and `FrankenNumPy` dependencies, which the crate does not link).
- [ ] `cargo xtask check-deps` and `cargo tree -p frob-weights -e normal` show `frob-core` as the only direct dependency and no `ft-*` or `fnp-*` crate anywhere in the tree.
- [ ] SafeTensors checkpoints and `.fwpatch` artifacts round-trip bit-for-bit through this crate's reader and writer with deterministic `WeightId` / `PatchId`, `frob.digests/1`, and `frob.authorization/1` (all three flags `false`); a committed fixture written by an independent standard SafeTensors writer reads back with identical tensors; a fixture in `N23a-13`'s layout (`frob.policy/1`, `frob.digests/1` in its value form, `frob.authorization/1`) reads with both digests verified and its manifest kept; a single flipped byte raises `FROB-REF-503`.
- [ ] Each crafted hostile file of the corpus is refused with its stated code and `observed` value: code payloads (`828`, the kind), header-length, file-size and tensor-count caps (`832`, naming the limit), out-of-bounds, gapped, overlapping and trailing offsets (`828`, `unaccounted-bytes` or `layout-mismatch`), a dtype × shape product that overflows 64 bits (`828`), a non-finite value (`828`, naming tensor and flat index), a dtype or rank outside the allowlist (`828`), an unknown metadata key on a file this system wrote (`828`); authorization flags missing on a file this system wrote, `true`, or the string `"false"` (`816`); a `.fwpatch` with duplicate or out-of-range sparse indices, or a `params_modified`, `params_appended` or `edit_dof` that differs from its recount (`828`). A SafeTensors file with a 640-byte header (first bytes `80 02`) is accepted.
- [ ] The two fuzz targets run the seeded smoke loop (10⁴ executions per target at M0) with zero panics, zero calls over 1 s and peak allocation within 64 × input + 1 MiB.
- [ ] Stride conversion between the two conventions goes exclusively through the typed stride types (`BD-036`'s rule): the 2×2 `f32` fixture reads element `3` at `[1, 1]` (never element `12`), and negative-stride arrays materialize or refuse cleanly.
- [ ] The dtype/ULP guard catches a planted `1e-4` delta on a `1.0` `bf16` weight (`bf16` ULP = `2^-7 = 7.8125e-3`), refusing with `FROB-REF-504`, while admitting a `0.02` delta with exact retained Frobenius norm reported.
- [ ] `weights.compose` cleanly composes two orthogonal patches and refuses two colliding patches with `FROB-REF-506`; `weights.bisect` isolates 1 planted bad patch out of 16 in `<= 5` evaluations and confirms pass after excision; a predicate file carrying a command-line field or an unknown kind is refused with `FROB-REF-802` before any patch is applied.
- [ ] `frob weights inspect`, `frob weights diff`, `frob weights compose --key ...`, and `frob weights bisect --key ...` work end-to-end returning single valid `frob.envelope/1` JSON objects.

## Test plan

### Unit tests
`cargo test -p frob-weights`:
- `store_safetensors_roundtrip_and_weight_id_order_independent`: proves bit-exact round-trip and identical `WeightId` when input tensor map order is permuted.
- `store_reads_independent_writer_fixture`: the committed fixture from an independent SafeTensors writer loads with identical names, dtypes, shapes and bytes.
- `store_tampered_byte_refuses_503`: flips 1 bit in payload/metadata and asserts `FROB-REF-503`.
- `store_auth_flags_checked_816`: `execution_authorized: true`, `"false"` as a string, an extra member and, on a file carrying `frob.digests/1`, a missing key are each refused with `FROB-REF-816`; an external file without the key is admitted.
- `store_digests_in_n23a13_form`: a fixture in `N23a-13`'s layout verifies both members of `frob.digests/1`; a changed manifest byte or tensor byte is `503`; a patched checkpoint keeps its parent's `frob.policy/1` and tensor order, with appended tensors after the parent's.
- `reader_code_payload_sniff_refuses_828`: a pickle stream, a zip header and a NumPy array file header each refused with `828` and the kind.
- `reader_pickle_sniff_skips_safetensors_640_byte_header`: a valid SafeTensors file whose header is 640 bytes (first bytes `80 02 00 00 00 00 00 00`, byte 8 `{`) is accepted; a pickle stream with the same first two bytes is refused with `828` (`pickle`).
- `reader_header_len_cap_refuses_832`: header length `2^64 - 1` and header length `max_header_bytes + 1` refused with `832` before any allocation of the header.
- `reader_file_size_and_tensor_count_caps_refuse_832`: a file one byte over `max_bytes` (fuzz profile) and a header with `max_tensors + 1` entries.
- `reader_offsets_out_of_bounds_gap_overlap_trailing_refuse_828`: four planted layouts, each refused with its `observed` value.
- `reader_shape_product_overflow_refuses_828`: shape `[2^32, 2^32]` `F32` (2^66 bytes in checked 128-bit arithmetic) refused, never wrapped.
- `reader_non_finite_value_refuses_828_with_tensor_and_index`: a NaN at flat index 5 of tensor `b.weight` in each of `F64`, `F32`, `BF16`, `F16`.
- `reader_dtype_and_rank_allowlist`: `I64` dtype and rank 7 refused; rank 0 accepted with one element.
- `reader_metadata_key_rule`: an unknown key on a file carrying `frob.digests/1` refused; on an external file kept as untrusted text and absent from `WeightId`; `frob.policy/1` on a fixture in `N23a-13`'s layout accepted and kept.
- `fwpatch_reader_sparse_and_count_bounds`: duplicate sparse indices, an index equal to the element count and a `params_modified`, `params_appended` or `edit_dof` that differs from its recount (a factored rank-1 delta of a 224 × 256 tensor recounted as 57,344 instead of 480, an appended element counted as modified, for example) each refused with `828`.
- `fuzz_targets_smoke_no_panic`: both targets, 10⁴ seeded executions each under the `fuzz` profile; zero panics, every `Err` a registered code.
- `bridge_stride_fixture_reads_element_3_not_12`: exercises `BD-036` 2×2 `f32` fixture (byte strides `(8, 4)` → element strides `(2, 1)`).
- `ulp_guard_catches_bf16_underflow_504`: hand case $\theta = 1.0, \Delta\theta = 10^{-4}$ in `bf16` rounds to zero → `FROB-REF-504`; $\Delta\theta = 0.015625$ ($2 \times 2^{-7}$) in `bf16` retains ratio `1.0` → passes.
- `ulp_guard_f16_boundary_exact`: tests exact IEEE-754 `f16` subnormal & half-to-even ties.
- `compose_orthogonal_passes_and_colliding_refuses_506`: tests disjoint vs. cosine `0.95` overlapping patches.
- `bisect_finds_planted_bad_patch_in_16_within_5_steps`: constructs 16 synthetic patches with patch #11 injecting a deterministic sign-flip bug; asserts `weights.bisect` returns index 11 in `<= 5` evaluations and verifies excision passes.
- `bisect_predicate_is_typed_never_a_command`: a predicate file with a `cmd` field, one with an unknown kind and one naming a path outside the jail are refused with `FROB-REF-802`, `FROB-REF-802` and `FROB-REF-734`; the `tensor-check` predicate is accepted.

### End-to-end script and logging
`scripts/e2e/wsp_store_and_patch.sh`: creates a deterministic 3-layer MLP SafeTensors checkpoint (`synthetic`), runs:
```bash
frob weights inspect "$CKPT" --json
frob weights diff "$CKPT" "$CKPT_PATCHED" --json
frob weights compose "$CKPT" --patches "$P1,$P2" --out "$COMPOSED" --key wsp01-comp-1 --json
frob weights bisect "$CKPT" --patches "$STACK16" --predicate "$PREDICATE_JSON" --key wsp01-bis-1 --json
```
and exercises negative controls: tampered SafeTensors (`e2e_expect_refusal FROB-REF-503 3`), a file with `execution_authorized: true` (`e2e_expect_refusal FROB-REF-816 3`), `bf16` underflow patch (`e2e_expect_refusal FROB-REF-504 3`), colliding patch pair (`e2e_expect_refusal FROB-REF-506 3`), and the crafted hostile corpus through `frob weights inspect` (one `e2e_expect_refusal FROB-REF-828 3` or `e2e_expect_refusal FROB-REF-832 3` per file, the corpus generated into the script's scratch directory by the crate's corpus generator and named by digest). A step runs `cargo test -p frob-weights --lib -- fuzz_targets_smoke_no_panic` and logs executions and panics with `e2e_metric`; a step runs `cargo tree -p frob-weights -e normal` and asserts no `ft-*` or `fnp-*` line. Sources `STD-E2E` helper and logs NDJSON to `target/e2e-logs/wsp_store_and_patch/<utc>.ndjson`: one `step` line per stage, each `cmd` line with the exact command, exit, `wall_ms` and the BLAKE3 digest of every input file, `refusal` lines with code, `observed` and pointer, `WeightId`/`PatchId`, ULP ratio, bisect eval count, and `summary`.

### Known answers and negative controls
Known answers: `bf16` ULP at `1.0` is `2^-7 = 0.0078125`; `1.0 + 1e-4` rounds identically to `1.0` (retained ratio `0.0`); `BD-036` element `[1, 1]` is `3` (not `12`); binary search over 16 patches takes at most `5` evaluations; shape `[2^32, 2^32]` `F32` needs `2^66` bytes, which exceeds every cap and overflows 64-bit arithmetic. Negative controls: tampered tensor byte (`503`); `bf16` underflow delta (`504`); colliding patches (`506`); non-false authorization flag (`816`); the hostile corpus (`828`, `832`); a predicate file carrying a command (`802`). Determinism: D0 for `WeightId`, `PatchId`, diff, ULP arithmetic, reader verdicts, and bisect path on repeated runs and debug/release.

## Considerations

- FACT (read 2026-11-29): the hand-written reader in `crates/frob-weights/src/safetensors.rs` checks offsets against the buffer and the per-tensor byte length, but has no header-length or file-size cap, does not check that tensors tile the buffer (overlaps and gaps pass), multiplies the shape without overflow checking, scans no values for finiteness on decode, and maps every failure to `FROB-REF-503`. This bead closes those gaps with the mapping above; `503` stays for digest and lineage mismatches, and the flags are `816`.
- `FROB-REF-816`, `FROB-REF-828` and `FROB-REF-832` are `N37-REF`'s codes, raised here under the meanings that registry gives them; checks 1, 7 and 8 state where this reader's answer differs from `N37-07`'s. `828` also reaches every verb with a file argument through `NJL-01`'s variation 9.
- From M2 `N37-07`'s `read_plain` is the reader of policy files. Which weight layouts and families are admitted is `N37-08`'s decision (OPEN-SAFE-1); until a row admits `frob-weights` checkpoints there, this crate keeps its own reader with the same checks, fail-closed.
- Interoperability is by format, not by linkage: a checkpoint is byte-compatible with `ft-serialize` (`N23a-15`'s interchange) without this crate linking FrankenTorch. Do not pull `frob-fsim` into `frob-weights`; `check-deps` must confirm zero `fs-mbd` link.
- The caps are DESIGN values; a 1B-parameter checkpoint in `f32` (about 3.7 GiB plus header) fits just under the `default` cap, so a larger checkpoint needs a deliberate change to the profile, never a verb flag.
- Edges to later beads are related, not dependencies: the fuzz targets take the form of `N37-05` (M1) and join its registry when it lands; the 10⁷-execution campaign and the `GATE-SAFE-07` record are `BD-307`'s (M3); the typed bisect predicate follows `N37-14`'s rule (M3) that a worker input is never a command; `N33a-22` (M2) admits FrankenTorch for `frob-learn` only and is cited to show that no admission covers this crate; `N23a-13` (M2) is the source of the `frob.digests/1` value form and of the trainer's key set.

## References

`docs/adr/ADR-WS-09-worldmodel-and-weights-crates.md`, `docs/adr/ADR-WSP-01-algebraic-vs-gradient-boundary.md`, `docs/adr/ADR-WSP-02-tikhonov-soft-nullspace.md`, `docs/adr/ADR-WSP-03-dual-symmetry-modes.md`, `docs/adr/ADR-WSP-04-stride-and-ulp-guards.md`, `docs/adr/ADR-WSP-05-safetensors-and-fwpatch-format.md`, `NWSP-REF`, `N37-REF` (`FROB-REF-734`, `FROB-REF-816`, `FROB-REF-828`, `FROB-REF-832`), `VERBS-weights`, `BD-005`, `BD-036`, `BD-307`, `N23a-13`, `N23a-15`, `N33a-07`, `N33a-22`, `N37-05`, `N37-07`, `N37-08`, `N37-14`, `UBR-01`, `STD-E2E`, `STD-TEST`; `GATE-SAFE-07`.
