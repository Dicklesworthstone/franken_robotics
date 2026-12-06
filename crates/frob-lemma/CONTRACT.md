# `frob-lemma` Contract (`CONTRACT.md`)

## 1. Purpose

`frob-lemma` is Lemma's producer-side certificate writer at layer 6, rank 3.
This initial, partial BD-133 implementation serializes explicit rational
box-separation candidates into the fixed-box and affine RHS interval
`lp-farkas` profiles accepted by the independent auditor's schema.

The writer constructs a candidate, not an audited result. It does not solve a
linear program, establish separation, derive equations from a robot model, or
run `frob-verify`. The consumer must submit the returned bundle and query to
the independent auditor before treating the candidate as evidence.

## 2. Inputs

`bundle::mission::write_farkas_bundle(&FarkasBundleInput)` takes these explicit
mathematical inputs:

- `FarkasContext`: a nonempty model identifier, `frob_core::proof::OrderedPorts`,
  `ForceAuthority::IndependentNormalForce`, and the caller's requested
  `EvidenceClass`.
- A fixed, nonempty row-major matrix. Its columns follow the declared port
  order exactly, and all equations are already scaled into force units.
- One nonnegative force floor and capacity per port, with `floor <= capacity`,
  and one constant multiplier per matrix row.
- `FarkasRhs::Fixed { rhs_newton }`, with one target per row; or
  `FarkasRhs::Affine { parameter, offset, slope, domain }`, representing
  `rhs(t) = offset + slope*t` on one explicit rational interval.

Every scalar uses the producer's exact `frob_core::proof::Ratio`: a reduced
signed `i128` numerator and positive `u128` denominator. The affine parameter
has an ASCII identifier matching `[A-Za-z][A-Za-z0-9_]{0,63}` and typed unit
`ParameterUnit::Dimensionless` (`"1"`) or `InverseMetre` (`"1/m"`). Offsets
are in force units; slopes are in force units per parameter unit. The interval
specifies both endpoints and their membership booleans.

The caller supplies the complete normalized mathematical statement. This API
accepts no arbitrary `ProofObject`, dependency support, model/input evidence
records, additional assumptions, frame overrides, or expression DAGs. Such
records cannot enter the writer and then be silently omitted. In particular,
`context.class` must already reflect the caller's evidence; this slice cannot
derive the weakest class of a physical model's dependencies.

## 3. Outputs

On successful serialization, `WrittenBundle` contains:

| Field | Meaning |
| --- | --- |
| `bundle_bytes` | Canonical UTF-8 `frob.cert/1` bytes, with no trailing newline. |
| `query_bytes` | Canonical UTF-8 `frob.mission.query/1` bytes, also embedded verbatim as the bundle's query string. |
| `bundle_digest` | Plain BLAKE3 of the complete final bundle bytes. |
| `query_digest` | Plain BLAKE3 of the canonical query bytes. |
| `merkle_root` | The single-leaf root: plain BLAKE3 of the canonical bundle with `lineage.merkle_root` set to the empty string. |

The writer first serializes the policy and query and computes their hashes. It
then writes the empty-root bundle preimage, hashes it, and writes the final
bundle with that root. The final file digest and Merkle root identify different
byte sequences. Hashing uses plain BLAKE3, not schema-derived artifact identity.

The library performs no file I/O. The `stance_farkas` example writes a bundle
and matching query to an explicit output directory, with mode `fixed`,
`affine`, `closed-threshold`, or `bad-dual`; the default is `affine`. Existing
output files are not overwritten. For example:

```sh
cargo run -p frob-lemma --example stance_farkas -- /tmp/stance affine
frob-verify --json --query /tmp/stance/stance-affine.query.json /tmp/stance/stance-affine.frobcert
```

The example's printed hashes describe emitted candidates. They do not report
an auditor verdict. Its last two modes deliberately emit invalid mathematical
arguments for rejection by the auditor.

## 4. Invariants

- **Independent producer and reader:** The crate depends on `frob-core`, and
  has no dependency on `frob-cert`, including in tests. Serialization uses the
  producer's `CanonWriter`/`CanonInt`; hashing uses `frob_core::id::hash_blob`.
  Neither the auditor's parser nor its arithmetic or hashing code is reused.
- **Complete field binding:** Query statement and proof payload are written
  field by field from the same typed system. Model, port order, domain, and
  authority are preserved wherever required. Arrays retain their order.
- **Exact encoding:** Payload numbers use reduced slash strings, omitting
  `/1` for integers. Domain endpoints use reduced `["numerator","denominator"]`
  pairs. No numerical field passes through a floating-point representation.
- **Closed authority:** Both query and bundle contain exactly the authority
  assumption `independent-normal-force` with `survives = "grow"`. The policy
  is `independent-box` with `randomization = "none"`, and `plant.policy_class`
  is the plain BLAKE3 digest of that complete canonical policy object.
- **No authorization or review claim:** `NoAuthorization::VALUE` supplies all
  three false authorization flags. `review.equations_reviewed` is always false.
  No input can turn either into a positive assertion.
- **Class ceiling:** `Estimated`, `Tested`, and `Certified` requests are
  preserved. `Proved` is rejected. The requested class is a statement inside a
  candidate, not a receipt showing that a checker ran.
- **No fabricated provenance:** The emitted checker name `frob-verify` and
  build label `0.0.1` identify the intended target format. They do not attest
  to an executed checker, a producer build hash, or reviewed equations.
- **Deterministic library behavior:** No host, path, timestamp, worker identity,
  environment value, network response, or random value enters the bytes.
  The library prints nothing, spawns no process, and denies unsafe code.

## 5. Refusals

`BundleError::InvalidInput { field, detail }` rejects an empty or oversized
model identifier, excessive dimensions or port-name length, inconsistent
matrix/vector lengths, negative or inverted force bounds, an invalid parameter
identifier, a reversed or empty interval, or a class above `Certified`.
`BundleError::Canonical` preserves errors from the independent canonical
writer. Errors return no `WrittenBundle` and perform no library file writes.

These errors are representation and scope refusals. A zero multiplier, an
insufficient separating gap, or equality at an included threshold is a
mathematical failure left to the independent auditor. Those structurally valid
candidates still serialize with `expected_verdict = "accept"`; that field is
the producer's expectation, not a computed result. The auditor's separation
refusal remains `lp-farkas.separation` / `FROB-REF-829`.

## 6. Determinism Class

**D0.** The same typed input and writer version produce identical bundle bytes,
query bytes, and all returned digests. Canonical object-key order, escaping,
exact rational forms, and ordered arrays determine the wire representation.

## 7. Evidence Class of Outputs

`WrittenBundle` carries candidate bytes and integrity digests, with no auditor
verdict and no validated-evidence constructor. Serialization success establishes
representability only. Even a correctly audited mathematical separation does
not establish that the submitted equations model a physical robot or authorize
execution, hardware use, or a transfer from simulation to reality.

## 8. Validity Domain

This slice writes `proof.kind = "lp-farkas"`, version 1, for a static
`family-exclusion` claim with the exact mission quantifier prefix. The fixed
frame is `"scaled linear equations in force units"`, units are SI, clocks and
alpha spending are empty, and there are no auxiliary side-condition proofs.

The fixed profile writes `rhs_newton` and the closed singleton `[0,0]` in chart
`"fixed box linear system"`. The affine profile writes
`profile = "affine-rhs-interval"`, the parameter and `rhs_affine` vectors, and
the submitted interval in chart `"affine box linear system"`. Its matrix,
force bounds, and one multiplier vector remain constant over the interval.
Closed singletons are representable; a singleton with either endpoint open is
empty and rejected. The primitive equations match the respective profile.

Limits are 1 through 64 matrix rows and ports, 4096 UTF-8 bytes per model or
port identifier, and 64 ASCII bytes per parameter name. `OrderedPorts` ensures
nonempty, unique port names. Scalars are restricted to values representable
by the core `Ratio` type, including `i128::MIN` and a denominator of `2^127`.
The auditor's larger arbitrary-precision range and its own arithmetic work
budget are separate limits; writer success does not guarantee auditor acceptance.

## 9. Oracles

`tests/bundle_mission.rs` covers repeated deterministic emission, independent
construction of the empty-root preimage, query and policy digests, canonical
round trips, preserved classes and force bounds, Unicode and escaped text,
ordered ports, exact rational extrema, constant-false flags, unreviewed markers,
structural refusals, and emission of deliberately invalid dual arguments.

The explicit interoperability test launches a separately built `frob-verify`
process with an empty environment. It checks fixed and affine acceptance,
recomputed gap evidence, canonical byte-preserving reserialization, invalid
dual and closed-threshold rejection, resealed statement/flag/class mutations,
and a mismatching offered query. Run this separately from the default unit lane:

```sh
FROB_VERIFY_BIN=/absolute/path/frob-verify cargo test -p frob-lemma --test bundle_mission -- --ignored
```

The current auditor CLI reports a single input's declared Merkle root without
recomputing set membership. The external test therefore establishes independent
mathematical/query auditing and canonical byte agreement; the producer-side
preimage test checks this writer's single-leaf root construction. These are
distinct checks. Test definitions here do not constitute a recorded test run
or a second-machine gate result.

## 10. Known Gaps

BD-133 remains partial. This slice provides two explicit Farkas writer profiles
and a runnable emission example. It does not supply the other first-slice
mission writers, a general `ProofObject` adapter, dependency-class aggregation,
review-marker construction, producer build provenance, multi-bundle Merkle
assembly, or golden parity across the complete mission corpus.

Public `prove.bundle`, `prove.verify`, and `prove.list` integration, stored
answer export and cancellation, withheld-entry handling, and the mandatory
check-before-answer gate remain outstanding. The example exports two files
without a transactional set-export protocol. This implementation does not
complete GATE-LEMMA-04 or GATE-AUGUR-05, and does not claim their multi-machine
or full-family acceptance criteria.
