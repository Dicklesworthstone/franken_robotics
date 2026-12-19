# `frob-lemma` Contract (`CONTRACT.md`)

## 1. Purpose

`frob-lemma` is Lemma's producer-side certificate writer at layer 6, rank 3.
This partial BD-133 implementation serializes explicit rational candidates into
the fixed-stance `lp-primal` and three-tick docking `finite-game` inclusion
profiles, and the fixed-box and affine RHS interval `lp-farkas` exclusion
profiles accepted by the independent auditor's schema.

The `bundle::rigid` writer emits the unconditional polynomial profile
for frame identities. `RigidCard::write` returns canonical query and
bundle bytes, a query digest, the singleton Merkle root and a final
bundle digest. The `rigid_card` example writes one specimen to stdout
without a trailing newline. Its `--all` mode emits tab-separated names
and canonical bytes. An expected verdict is only a test expectation.
The statements and their independent checks cover
[adjoint composition](../../docs/math/cards/T-04.md),
[power pairing](../../docs/math/cards/T-05.md) and
[the coadjoint sign and parity](../../docs/math/cards/T-16.md).

The writer constructs a candidate, not an audited result. It does not solve a
linear program, establish separation, derive equations from a robot model, or
run `frob-verify`. The consumer must submit the returned bundle and query to
the independent auditor before treating the candidate as evidence.

The separate `stance_primal` example derives exact four-foot allocations before
calling the writer. Its constructive routine lives under `examples/support/` and
is not exported by this library. Production mission proof search remains the
responsibility of `frob-mission`.

The `docking_game` example similarly derives a two-gain threshold-policy
candidate under `examples/support/`. It leaves sensor ambiguity and packet
timing failures for the independent auditor to decide.

## 2. Inputs

### Farkas input profiles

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

### Fixed-stance input profile

`bundle::stance::write_stance_bundle(&StanceBundleInput)` takes a complete fixed
geometry and four supplied corner allocations. `StanceContext` carries the
explicit model identifier, ordered ports, independent normal-force authority,
and requested class. The remaining inputs are per-port two-dimensional
`coordinates_m`, `capacities_newton`, `force_floors_newton`, a positive fixed
`weight_newton`, and a `LoadBox` with strictly ordered closed ranges `px` and
`py` in N*m. Each `StanceVertex` carries its `first_moment`, separate
`support_torque`, and `forces_newton` in the same port order.

The format fixes a deterministic causal adjustable `multilinear-vertex` law
over that load rectangle, with both `P_x` and `P_y` observed before allocation.
Weight is a fixed input. The origin is the footprint centre with right-handed
axes and +z up. First moment and torque have separate quantity tags; supplied
torque values are preserved, not repaired. The writer accepts no passive
authority, alternate law, general proof object, or extra assumptions that could
be omitted during translation.

### Three-tick docking input profile

`bundle::docking::write_docking_bundle(&DockingBundleInput)` takes a
`DockingContext` with model identifier and requested class, a `DockingGame`,
and a supplied `ThresholdPolicy`. The game carries an ordered list of positive,
unique `gains`, `command_bound`, `reading_error`, and `packet_arrival_time`.
The gain is fixed per execution. The reading is velocity sampled at time 1
plus an error anywhere in the closed interval `[-reading_error, reading_error]`.
The cart starts at position and velocity zero and takes three one-second ticks;
the exact terminal target is position 1 and velocity 0 in the fixed SI frame.

The policy supplies a `probe` command at time 0 and a `threshold`, plus
two-entry command arrays `without_packet`, `reading_le`, and `reading_gt` for
the decisions at times 1 and 2. At each decision, the no-packet command applies
until arrival; arrival exactly at the decision time is available. Once the
packet has arrived, readings at or below the threshold use `reading_le`, and
strictly greater readings use `reading_gt`. The library preserves every supplied
command and threshold even when the policy cannot meet the mission.

Initial state, target state, comparator, gain persistence, sample time, clock,
actuator port, units, frame, deterministic causal policy class, and quantifier
prefix are fixed by this closed profile. Its game has no implicit defaults in
the emitted bytes: every normative value is written into the query and payload.
The policy is a witness, so changing it changes the bundle without changing the
queried game. General proof objects and extra assumptions are not accepted.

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

The `stance_primal` example constructs and writes an inclusion candidate:

```sh
cargo run -p frob-lemma --example stance_primal -- /tmp/stance-primal --half-width 3/14
frob-verify --json --query /tmp/stance-primal/stance-primal.query.json /tmp/stance-primal/stance-primal.frobcert
```

It accepts exact rational values for `--half-length`, `--half-width`, `--weight`,
`--px lo hi`, `--py lo hi`, `--capacities c0 c1 c2 c3`, and
`--floors l0 l1 l2 l3`. Its port order is `++`, `+-`, `-+`, `--`.
For each load corner it derives `Sx = (W + Px/a)/2` and `Sy = (W + Py/b)/2`,
then solves `f = [t, Sx-t, Sy-t, W-Sx-Sy+t]` by intersecting all eight floor
and capacity inequalities. It chooses the lowest feasible `t`, deterministically.
No force vector is hard-coded. The four allocations define a bilinear convex
interpolation over the load rectangle; they do not imply one affine allocation
law or a family of geometries.

The example uses checked `i128`/`u128` rational arithmetic with gcd cancellation.
An overflowing intermediate produces an arithmetic error, even if a larger
representation could express the final result. An empty feasible interval gives
a distinct `InfeasibleCorner` error. Neither error is an exclusion certificate.
Construction and writing to memory precede file I/O, so infeasibility or arithmetic
failure writes no candidate files. Changing the default half-width to `1/5`
finds that the first corner requires `t >= 165` and `t <= 160` and emits no bundle.

The `docking_game` example writes a threshold-policy candidate:

```sh
cargo run -p frob-lemma --example docking_game -- /tmp/docking --bound 3/4 --epsilon 1/4 --arrival 1
frob-verify --json --query /tmp/docking/docking-game.query.json /tmp/docking/docking-game.frobcert
```

For fixed gains 1 and 2 it derives `p = (U + 1/2)/2` and threshold
`p + epsilon`. For each gain `g`, the terminal equalities give
`u1 = 1/g - 2*p` and `u2 = p - 1/g`; these are the two continuation arrays.
The no-packet fallback is `[0, 0]`. At the defaults, the emitted probe is `5/8`,
threshold `7/8`, and continuations `[-1/4, -3/8]` and `[-3/4, 1/8]`.

The example accepts exact rational `--bound`, `--epsilon`, and `--arrival`
options. It emits a candidate when `--epsilon 5/16` makes a boundary reading
ambiguous, or when `--arrival 3/2` delays the packet past the first continuation
decision. It reports no verdict. These candidates exercise independent
rejection instead of treating failed observation separation as a serialization
error. Checked `i128`/`u128` arithmetic with gcd cancellation refuses an
overflowing intermediate without rounding; such refusal happens before file
I/O. Existing files are not overwritten.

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
- **Closed authority:** For the force profiles, query and bundle contain the authority
  assumption `independent-normal-force` with `survives = "grow"`. The policy
  is `independent-box` for the Farkas profiles, or `causal` with law `adjustable`
  for fixed stance. Both use `randomization = "none"`. `plant.policy_class` is
  the plain BLAKE3 digest of the complete canonical policy object. Docking uses
  empty assumption lists and a fixed causal class with nominal-design indexing,
  one decision maker, and no randomization; its class object is hashed in the
  same way.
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

The stance writer similarly returns `StanceError::InvalidInput` or
`StanceError::Canonical`. It checks model and port limits, complete vector
lengths, force-box shape, positive fixed weight, positive load-range widths, and
the class ceiling. A false supplied force allocation, duplicate corner, or
incorrect supplied torque still serializes so that the independent auditor can
reject the mathematical claim. The writer never runs the example's constructor.

Docking uses `DockingError::InvalidInput` or `DockingError::Canonical`. Shape
checks require a nonempty model of at most 4096 UTF-8 bytes, 1 through 64 unique
positive gains, `1/2 <= command_bound <= 1`, a nonnegative reading-error radius,
arrival at or after the time-1 sample, and a class at most `Certified`.
Command-bound violations, incompatible observation branches, late arrival,
and incorrect terminal motion remain mathematical failures for the auditor.
They do not prevent candidate serialization.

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
representability only. Even a correctly audited mathematical claim does
not establish that the submitted equations model a physical robot or authorize
execution, hardware use, or a transfer from simulation to reality.

## 8. Validity Domain

The Farkas profiles write `proof.kind = "lp-farkas"`, version 1, for a static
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

Farkas limits are 1 through 64 matrix rows and ports, 4096 UTF-8 bytes per model or
port identifier, and 64 ASCII bytes per parameter name. `OrderedPorts` ensures
nonempty, unique port names. Scalars are restricted to values representable
by the core `Ratio` type, including `i128::MIN` and a denominator of `2^127`.
The auditor's larger arbitrary-precision range and its own arithmetic work
budget are separate limits; writer success does not guarantee auditor acceptance.

The stance profile writes `proof.kind = "lp-primal"`, version 1, and a static
`family-inclusion` claim over the closed singleton zero in chart
`"fixed stance design"`. The queried load rectangle is the whole world set for
this profile, at one fixed geometry and weight. The library permits 1 through
64 ports, each at most 256 UTF-8 bytes, and exactly four candidate vertices.
The example's constructor is narrower: four rectangular feet with strictly
positive half lengths. Neither API claims passive contact, unobserved loads,
changing geometry, a spatial interval family, or a reviewed physical model.

The docking profile writes `proof.kind = "finite-game"`, version 1,
`profile = "three-tick-docking"`, horizon `"three-unit-ticks"`, and a
`family-inclusion` claim over the closed singleton zero in chart
`"fixed three-tick docking design"`. Its frame is
`"docking rail 1D, +x toward dock"`, clock `"docking-clock"`, and actuator
port `"actuator"`. The explicit game covers every listed fixed gain and the
whole continuous reading-error interval. It does not claim arbitrary scenario
trees, nonlinear dynamics, changing gains, different horizons or targets,
multiple packets, or a production mission lowering. Scalars have the same core
`Ratio` limits as the other writers; the auditor has independent resource limits.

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

`tests/bundle_stance.rs` checks exact threshold allocations, asymmetric floors
and capacities, non-centred load rectangles, and 36 bounded cases against an
independent exhaustive force-enumeration oracle. It distinguishes infeasibility
from arithmetic exhaustion and checks complete statement/query binding,
canonical bytes and hashes, full-width rational preservation, classes, false
flags, port-size limits, and serialization of false witnesses. The example's
support tests exercise signed integer extrema and gcd cancellation.

`tests/stance_interop.rs` has an explicit ignored external gate, requiring
`FROB_VERIFY_BIN` when invoked. It submits hand-written known-answer inputs
through this independent writer to the actual auditor, checks byte-identical
reserialization, and requires rejection of false allocations and resealed
statement, law, type, flag, class, and query mutations. The library and its tests
still have no dependency on `frob-cert`.

`tests/bundle_docking.rs` checks complete canonical game binding, independent
hash and empty-root preimage construction, ordered gain preservation, all fixed
profile fields, requested classes and false flags, exact numerical extrema,
structural refusals, and unchanged serialization of false policy witnesses.
It exercises the example at several actuator bounds and at the ambiguous
reading boundary, and verifies arithmetic exhaustion remains an explicit error.

Its explicit ignored external gate requires a separately built auditor. It
checks acceptance of the hand-written known answer, derived policies at both
actuator-bound endpoints, and a known single gain whose successful fallback
needs no timely packet. It checks independent rejection of equality-boundary
ambiguity, late-packet failure, terminal and command failures, changed gain and
threshold, resealed game/class/authorization mutations, and a different offered
query. Accepted bundles reserialize byte for byte, and the auditor reports the
exact terminal states. Run the gate with:

```sh
FROB_VERIFY_BIN=/absolute/path/frob-verify cargo test -p frob-lemma --test bundle_docking -- --ignored
```

## 10. Known Gaps

BD-133 remains partial. This slice provides fixed-stance and three-tick docking
inclusion writers, two explicit Farkas writer profiles, and runnable emission
examples. The rectangular witness and docking policy constructors are examples
only; no production mission engine or proof-search API has been added. This
slice does not supply the other first-slice
mission writers, a general `ProofObject` adapter, dependency-class aggregation,
review-marker construction, producer build provenance, multi-bundle Merkle
assembly, or golden parity across the complete mission corpus.

Public `prove.bundle`, `prove.verify`, and `prove.list` integration, stored
answer export and cancellation, withheld-entry handling, and the mandatory
check-before-answer gate remain outstanding. The examples export two files
without a transactional set-export protocol. This implementation does not
complete GATE-LEMMA-04 or GATE-AUGUR-05, and does not claim their multi-machine
or full-family acceptance criteria.
