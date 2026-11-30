# `frob-cert` Contract (`CONTRACT.md`)

## 1. Purpose

`frob-cert` (layer 6, subsystem Lemma) and its standalone binary `frob-verify` form the independent offline certificate auditor for FrankenRobotics (ADR-WS-02, ADR-LEMMA-03, ADR-AUGUR-04, ADR-AUGUR-05). They re-check `.frobcert` bundles against the Rust standard library and nothing else, without sharing a parser, hash implementation, arithmetic library, or units crate with any proposer, simulator, or core library.

## 2. Inputs

- Byte sequences representing canonical JSON certificate bundles (`.frobcert`), supplied either directly to the library API (`frob_cert::audit_bytes`, `frob_cert::json::parse_canonical`) or as file paths on the `frob-verify` command line.
- Optional `--reserialize <path>` output file path and `--json` output flag on `frob-verify`.
- Exact integer strings (`"p"`), rational pairs (`["p","q"]`), slash rationals (`"p/q"` or `"p"`), and dyadic precision declarations `p` (`u32`) for interval arithmetic (`frob-cert/dyadic-1`).
- `frob-verify` reads no environment variables, opens no network sockets, and spawns no child processes.

## 3. Outputs

- Library verdicts (`Verdict::Accept`, `Verdict::Reject { rule, refusal, path, message }`, `Verdict::Unsupported { kind, message }`) together with the canonical BLAKE3 digest, the compiled limits table, and the trusted-base statement.
- Re-serialized canonical JSON bytes (byte-identical to any accepted canonical input; PO-LEMMA-01, KA-222).
- Accepting `rational-ldlt` bundles include independently recomputed exact pivots in `AuditReport.recomputed_values` and the JSON report's `recomputed_values.pivots` array.
- Accepting `poly-identity` bundles report the independently normalized term count, zero residual term count, variable count, and consumed work budget in `recomputed_values`.
- `frob-verify` text or JSON verdict report on stdout, optional canonical re-serialization to `--reserialize <path>`, and exit codes: `0` (all accepted), `2` (none rejected, at least one unsupported), `3` (any rejected, unreadable input, or usage error).

## 4. Invariants

- **Zero dependencies (ADR-WS-02, INV-WS-02, GATE-WS-03):** `crates/frob-cert/Cargo.toml` has empty `[dependencies]` and `[dev-dependencies]` tables and inherits no keys from the workspace (`workspace = true` is absent). A standalone copy of `crates/frob-cert/` builds offline with `cargo build --release --offline` on the pinned stable release named in `crates/frob-cert/rust-toolchain.toml` (`1.99.0`), and the same sources build as a workspace member on toolchain `T`.
- **Memory safety:** `#![forbid(unsafe_code)]` at both library and binary crate roots.
- **Process/network/environment isolation:** No use of `std::net`, `std::process::Command`, or environment-variable readers (`std::env::var*`, `std::env::current_dir`, `std::env::temp_dir`); library modules contain no `std::env` references at all.
- **No floating point:** Neither `f32` nor `f64` appears anywhere in `frob-cert`. All arithmetic is exact arbitrary-precision integer/rational arithmetic or outward-rounded dyadic interval arithmetic (`frob-cert/dyadic-1`).
- **Canonical uniqueness:** Accepted JSON inputs have no UTF-8 BOM, no insignificant whitespace, no trailing newline, unique decoded member names at every level, keys in ascending Unicode code-point order, minimal string escapes (`\"`, `\\`, `\u00XX` lowercase for `< 0x20`), and integers within `±(2^53 - 1)` only.
- **Closed proof-kind dispatch:** Unknown or unregistered proof kinds are rejected (`kind.unknown`), never accepted on hash consistency alone. An enabled checker executes after envelope validation; schema-less proof snippets cannot bypass the envelope or statement binding.
- **Strict resource bounds:** Every integer operand/result above `16,384` bits, JSON depth above `64`, numeric count above `1,000,000`, or bundle file above `64 MiB` fails closed with `limits.exceeded`.

## 5. Refusals

- `limits.exceeded`: file > 64 MiB, JSON nesting > 64, numeric entries > 1,000,000, or integer > 16,384 bits.
- `input.unreadable`: named input file cannot be opened or read.
- `json.bom`, `json.syntax`, `json.duplicate-key`, `json.key-order`, `json.whitespace`, `json.escape`: canonical JSON violations.
- `num.float-in-bundle`, `num.int-range`, `num.int-form`, `num.rational-form` (`FROB-REF-849`): malformed or non-exact certificate arithmetic (floating-point JSON numbers, integers outside `±(2^53 - 1)`, leading zeros, `-0`, non-reduced rationals, non-positive denominators, `"p/1"` slash form).
- `kind.unknown`: bundle names an unknown or unregistered proof kind.
- `rational-ldlt.check-failed`: the matrix is empty, nonsquare, asymmetric, or has a zero or negative exact pivot, or the requested matrix property is outside the checker payload's closed claim.
- `poly-identity.check-failed`: expression structure is invalid or exact normal forms differ; a failed identity reports a nonzero residual coefficient and its exponent vector.
- `query.mismatch`: an implemented proof's complete offered query differs from its embedded query, or its matrix statement/model does not match the checked payload and declared model.

## 6. Determinism Class

**D0 (bit-exact deterministic across machines, operating systems, and build profiles).** Identical input bytes yield identical verdicts, rules, digests, and re-serialized bytes on macOS arm64 and Linux x86-64 in both debug and release builds.

## 7. Evidence Class of Outputs

The auditor produces **verdicts**, not claims. It does not run physics or attest that a real-world experiment occurred. When an implemented proof-kind checker accepts a bundle, the evidence class of that bundle is the class stated by the bundle capped by its proof kind's registry row. Every report states the trusted computing base: `frob-verify`, the Rust standard library, and the Rust compiler.

## 8. Validity Domain

- Canonical JSON documents up to `64 MiB` and nesting depth `64`.
- Arbitrary-precision integers up to `16,384` bits; exact rationals over `Q` within that bit limit.
- Outward-rounded dyadic intervals `m * 2^-p` (`frob-cert/dyadic-1`) for operations: addition, subtraction, negation, multiplication, division excluding zero, non-negative integer powers, non-negative square root, absolute value, minimum, and maximum.
- Cryptographic BLAKE3 hashing in plain, keyed, and derive-key modes with arbitrary XOF output length.

### Fixed-matrix `rational-ldlt` profile (BD-027, partial)

Version 1 independently checks a nonempty symmetric rational matrix using exact
LDL-transpose elimination without pivoting. Every pivot must be strictly positive.
Zero pivots are rejected; this profile makes no semidefinite claim.

The complete `frob.cert/1` envelope must use `claim.kind = "kernel-identity"`,
`claim.quantifiers = []`, and `claim.horizon = "none"`, with no cost-bound,
unresolved-mass, or auxiliary side-condition claims. Its class cannot exceed
`Certified`, and all three no-authorization flags remain mandatory and false.
`lineage.alpha_spend` must be empty. Alternate `proof.equations_dag` and
`proof.receipt` fields are outside this profile and are rejected.

The closed payload schema `frob.cert.payload.rational-ldlt/1` has required
`claim` and `matrix` fields and optional `pivots`. For example:

```json
{"claim":"symmetric with positive pivots","matrix":[["2","1"],["1","2"]]}
```

Each matrix entry uses the strict slash-string encoding: a reduced `"p/q"` with
positive denominator, or `"p"` for an integer. Rational-pair arrays and JSON
numbers are not matrix entries. Optional supplied pivots must be a dimension-matched
array of canonical rational strings. They are annotations: the checker recomputes
all pivots and neither trusts nor copies the supplied values into its result.

`query.bytes` must be canonical JSON with exactly the keys `assumptions`,
`domain`, `model`, `policy_class`, `quantifiers`, `schema`, and `statement`.
Its schema is `frob.kernel.query/1`; its model equals `plant.model`. The closed
statement contains `schema = "frob.cert.payload.rational-ldlt/1"` and the exact
`claim` and `matrix` from the payload. The generic envelope rules also compare
quantifiers, domain, assumptions, and the policy-class digest. When an external
query is supplied, its entire canonical value must equal the embedded query.
These checks certify the supplied matrix property; deriving that matrix from a
physical model, a theorem card, or an energy claim requires additional checkers.

`proof.primitive_equations` must contain exactly, in order:

1. `A = transpose(A)`
2. `A = L*diag(d)*transpose(L)`
3. `diag(L) = 1`
4. `d > 0`

The matrix dimension is at most `64`, bounding cubic exact elimination. Matrix
entries plus optional pivot annotations count against the numeric-entry limit.
Every arithmetic operation uses the independent bounded rational implementation;
all parsed values and intermediate rational results also respect any tighter
caller-supplied bit limit. Limit exhaustion rejects with `limits.exceeded`.
For the example above, the recomputed pivot report is `["2","3/2"]`.

The full envelope and arithmetic are checked by `audit_bytes`; Merkle membership
for a collection remains the responsibility of `verify_bundle_set_bytes` and
the CLI's existing bundle-set verification.

### Plain polynomial `poly-identity` profile (BD-027, partial)

Version 1 checks unconditional equality of two polynomial expression DAGs over
exact rationals. It independently expands both sides to sparse maps from exponent
vectors to nonzero coefficients. It accepts only exact equality of those maps;
sampled evaluation and producer-supplied normal forms cannot establish acceptance.
This certifies the declared algebraic identity. Extraction from a particular
executable kernel remains a separate producer capability.

The payload has exactly `variables`, `lhs`, and `rhs`. Variable names are unique,
nonempty strings in an explicitly ordered list. Each expression has exactly
`nodes` and `root`; `root` is a zero-based node index. Every referenced child index
must be smaller than its parent index, even for nodes not reachable from the root.
All nodes are validated and normalized. The following are the six closed node forms:

| Operation | JSON node fields |
|---|---|
| Rational constant | `{"op":"const","value":"3/7"}`; integers use `"3"`, never `"3/1"` |
| Declared variable | `{"name":"x","op":"var"}` |
| Sum | `{"args":[0,1],"op":"sum"}`; nonempty argument list |
| Product | `{"args":[0,1],"op":"product"}`; nonempty argument list |
| Negation | `{"arg":0,"op":"neg"}` |
| Nonnegative integer power | `{"arg":0,"exponent":2,"op":"pow"}` |

This JSON representation is the auditor's documented input format. The existing
producer `ExprDag` canonical binary encoding is a different representation; no
automatic producer interoperability is asserted.

The complete envelope uses `claim.kind = "kernel-identity"`, empty quantifiers,
and horizon `"none"`. Assumptions, side conditions, required side conditions,
and alpha spending must be empty; cost and mass claims are absent. The primitive
equation list is exactly `["lhs = rhs over Q"]`. `relations` and `cofactors`
payload fields are explicitly rejected, including empty lists. Alternate
`proof.equations_dag` and `proof.receipt` fields are also rejected.

The embedded query follows the same closed `frob.kernel.query/1` envelope as the
matrix profile. Its model matches `plant.model`; its statement has exactly
`schema = "frob.cert.payload.poly-identity/1"`, `variables`, `lhs`, and `rhs`,
with those three payload fields reproduced exactly. The entire external offered
query must match the embedded query canonically. Generic class and false-flag
rules continue to apply before arithmetic.

This bounded profile supports at most 64 variables, 4,096 nodes and 16,384 child
references across both DAGs, total degree and power exponent 256, 16,384 terms in
any normal form, and 65,536 cumulative cached terms across all nodes of both
DAGs. Coefficients respect the compiled 16,384-bit cap and tighter caller limits.
The generic numeric-entry budget also counts constants, roots, child references,
and exponents.

The work limit is 1,000,000 units. Every node, edge, sum, clone, and zero-product
path consumes work. Multiplication charges its full term-pair count before
performing the Cartesian product, even if terms subsequently cancel. Cloning
cost grows with coefficient size; arithmetic cost grows quadratically in the
larger operand's number of 64-bit words. Constant parsing is charged beforehand
using a conservative decimal-length estimate. These caps intentionally support
less than the plan's general million-term target and reject exhausted inputs with
`limits.exceeded`.

## 9. Oracles

- **BLAKE3 (`KA-223`):** Official BLAKE3 published test vectors checked in under `tests/vectors/blake3_official_vectors.json` (plain, keyed, and derive-key modes with extended 131-byte output across all standard boundary input lengths).
- **Exact arithmetic (`PO-AUGUR-02`):** Independent in-crate schoolbook reference implementation in `tests/` differential-tested across `10^6` seeded random operations and fixture certificate values.
- **Interval outward rounding (`PO-AUGUR-03`):** Property tests verifying that exact rational results lie inside every computed dyadic enclosure and that each bound is within 1 ULP (`2^-p`) of the exact bound, plus the stance-dual worked case (`[14/3, 6]` vs `[47/10, 6]` at `2^-40`).
- **Canonical round-trip (`KA-222`):** Byte-exact re-serialization and negative-control mutation builds (`nc-skip-key-order`, `nc-interval-mul-nearest`, `nc-dup-key-first-wins`).
- **Rational LDLT (`BD-027`, partial):** `tests/rational_ldlt.rs` covers independent known answers, integer-built factorization oracles, permutations, nonpositive pivots, misleading producer annotations, strict encodings, resource limits, complete statement/query binding, and actual CLI verdicts and recomputed pivots.
- **Polynomial identities (`BD-027`, partial):** `tests/poly_identity.rs` covers the binomial identity and its coefficient mutant, the Hamilton quaternion product's multiplicative norm identity and its sign mutant, exact cancellation, variable renaming, malformed and unused cyclic nodes, bounded expansion/storage/work, query binding, and real CLI replay.
- **Cross-implementation oracles (downstream, `N12-10`):** Differential comparison in `frob-conformance` against `fs-blake3` and FrankenSymPy.
- **Test and evidence conventions (`STD-TEST`):** All unit, property, negative-control, and end-to-end tests in `frob-cert` follow `docs/testing/CONVENTIONS.md`.

## 10. Known Gaps

- The closed proof-kind registry has 27 kinds and two enabled arithmetic checkers: the fixed-matrix `rational-ldlt` and plain `poly-identity` profiles above. Full generic envelope validation is present. The other 25 proof kinds remain `not-implemented` and return `unsupported`; unknown kinds reject. `BD-027` remains partial: polynomial identities modulo relations, proposer-side proof production, and public proof verbs are still outstanding. Broader theorem-card and analysis applications also require their own statement derivations.
- Transcendental functions (`sin`, `cos`, `exp`, `log`) are intentionally outside the M0 interval set and yield `unsupported` unless rewritten in algebraic form by the producer.
- Multiplication and division use straightforward schoolbook and Knuth Algorithm D routines (within the 12,000-line readability cap); asymptotically faster algorithms (e.g., Karatsuba) are deferred unless profiling shows a certificate budget breach.
- The fourth clause of `GATE-WS-03` (corpus-wide verdict parity between standalone `frob-verify` and in-daemon `prove.verify`) is measured at M1 by `N25bp4-01`.
