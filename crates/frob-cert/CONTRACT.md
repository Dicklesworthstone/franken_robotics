# `frob-cert` Contract (`CONTRACT.md`)

## 1. Purpose

`frob-cert` (layer 6, subsystem Lemma) and its standalone binary `frob-verify` form the independent offline certificate auditor for FrankenRobotics (ADR-WS-02, ADR-LEMMA-03, ADR-AUGUR-04, ADR-AUGUR-05). They re-check `.frobcert` bundles against the Rust standard library and nothing else, without sharing a parser, hash implementation, arithmetic library, or units crate with any proposer, simulator, or core library.

## 2. Inputs

- Byte sequences representing canonical JSON certificate bundles (`.frobcert`), supplied either directly to the library API (`frob_cert::audit_bytes`, `frob_cert::json::parse_canonical`) or as file paths on the `frob-verify` command line.
- Optional `--reserialize <path>` output file path and `--json` output flag on `frob-verify`.
- Exact integer strings (`"p"`), rational pairs (`["p","q"]`), slash rationals (`"p/q"` or `"p"`), and dyadic precision declarations `p` (`u32`) for interval arithmetic (`frob-cert/dyadic-1`).
- The LP and finite-game payload profiles below require strict slash-string rationals for every scalar; their vector entries are never rational-pair arrays or JSON numbers. The envelope's domain coordinates retain their documented rational-pair encoding.
- `frob-verify` reads no environment variables, opens no network sockets, and spawns no child processes.

## 3. Outputs

- Library verdicts (`Verdict::Accept`, `Verdict::Reject { rule, refusal, path, message }`, `Verdict::Unsupported { kind, message }`) together with the canonical BLAKE3 digest, the compiled limits table, and the trusted-base statement.
- Re-serialized canonical JSON bytes (byte-identical to any accepted canonical input; PO-LEMMA-01, KA-222).
- Accepting `rational-ldlt` bundles include independently recomputed exact pivots in `AuditReport.recomputed_values` and the JSON report's `recomputed_values.pivots` array.
- Accepting `poly-identity` bundles report the independently normalized term count, zero residual term count, variable count, and consumed work budget in `recomputed_values`.
- Accepting `lp-primal` bundles report `recomputed_values.vertices` in submitted vertex order. Each entry contains `sum_force_newton`, `first_moment_x_newton_meter`, `first_moment_y_newton_meter`, and the three-component `support_torque_newton_meter`, all recomputed exactly.
- Accepting fixed-box `lp-farkas` bundles report the exact `z` vector, `beta`, `y_tw`, and strictly positive `gap` in `recomputed_values`. The affine RHS interval profile instead reports `z`, `beta`, and two `endpoints` in lower/upper order, each with `parameter`, `y_tw`, `gap`, and boolean `closed`. Exact scalar and vector entries are canonical rational strings. A zero gap at an open endpoint is a limiting value, not a claim of a positive uniform margin.
- Accepting `interval-box` bundles report the independently recomputed dyadic `enclosure`, `assertion`, actual canonical DAG's `dag_blake3`, and `variables`, `split_parameters`, `nodes`, and charged `work` counts. The enclosure is never copied from the producer's claimed bounds.
- Accepting `finite-game` bundles report `worlds`, `reachable_branches`, and `error_vertices`. Each endpoint replay contains the zero-based `world`, exact `gain`, `error`, `reading`, three `commands`, and terminal `position` and `velocity`, recomputed from the primitive transitions. Rationals use canonical slash strings.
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
- `lp-primal.bounds-query`, `lp-farkas.bounds-query` (`FROB-REF-829`): the checked mathematical inputs, bounds or ordered ports differ from the query. The Farkas bounds check precedes multiplier parsing and separation arithmetic.
- `lp-primal.balance`, `lp-primal.moment-x`, `lp-primal.moment-y`, `lp-primal.force-bounds` (`FROB-REF-829`): exact force or moment balance fails, or a force lies outside its declared floor and capacity.
- `lp-primal.authority`, `lp-farkas.authority` (`FROB-REF-829`): payload, policy or sole authority assumption does not admit independent normal forces.
- `lp-farkas.separation` (`FROB-REF-829`): the fixed-system gap is nonpositive, or the affine interval's endpoint evidence does not establish strict separation at every admitted parameter. Equality at a closed endpoint and an identically zero gap reject.
- `interval-box.check-failed` (`FROB-REF-829`): an empty or reversed box, invalid DAG, undefined interval operation, narrowed claimed enclosure, or independently recomputed enclosure that does not establish the requested sign.
- `finite-game.check-failed` (`FROB-REF-829`): an empty or invalid hidden-gain support, negative reading-error radius, malformed command table, an out-of-bounds command, or a reachable execution that fails the exact terminal equalities. A rejected candidate does not establish that no other policy exists.
- `hash.equations-digest`: the independently recomputed canonical JSON DAG digest differs from the statement's declared digest.
- `law.present`, `law.class-kind`, `law.arguments-arrive`, `law.convexity-named`, `law.multilinear` (`FROB-REF-829`): the stance law is missing, has an unsupported class, uses unobserved arguments, omits its convexity argument, or fails to cover exactly the declared load rectangle.
- `field.type`, `field.port-order` (`FROB-REF-829`): a typed moment or torque has incompatible metadata or components, or port associations disagree.
- `kind.out-of-scope`, `schema.unknown-field`, `side.condition-rejected`: a bundle claims unsupported scope or carries equations or metadata outside its closed profile.
- `query.mismatch`: an implemented proof's complete offered query differs from its embedded query, or its statement/model does not match the checked payload and declared model.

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

### Shared mission LP envelope (BD-132, partial)

The version-1 `lp-primal` and `lp-farkas` profiles check static statements for a
fixed stance, a fixed linear system, or one interval of structurally affine
right-hand sides. They use a complete `frob.cert/1` envelope with
`claim.horizon = "static"` and this exact ordered string prefix in both the
claim and embedded query:

```json
["exists_causal_policy_per_design","forall_admitted_worlds","forall_admitted_executions"]
```

Structured quantifier objects are outside these profiles. The claim class is at
most `Certified`, subject to the generic weakest-input rules. The mission
`review` marker is required, and all three authorization flags remain false.
Cost bounds, unresolved mass, alpha spending, auxiliary side-condition proofs,
`proof.equations_dag`, and `proof.receipt` are not admitted.

`query.bytes` is canonical `frob.mission.query/1` JSON with exactly `schema`,
`assumptions`, `domain`, `model`, `policy_class`, `quantifiers`, and `statement`;
the primal profile also requires `observation_contract`. `model` equals
`plant.model`; `plant.policy_class` is the digest of the complete policy object.
Every mathematical input in the closed statement must equal its payload field.
An externally offered query must match the entire embedded query. Both query
and bundle have exactly this authority assumption, with no `class` or hash:

```json
[{"id":"authority","survives":"grow","value":"independent-normal-force"}]
```

The fixed-stance and fixed-box profiles use the closed singleton zero as their
design domain. Use the following encoding, with the chart selected by the profile:

```json
{"cell":{"closed":[true,true],"hi":["0","1"],"lo":["0","1"]},"chart":"fixed stance design"}
```

Here `["0","1"]` is the rational pair for zero, not two coordinates.
These fixed profiles require this exact coordinate and closure representation;
fixed-box `lp-farkas` uses chart `"fixed box linear system"`. The affine RHS
profile below defines a parameter interval instead. Domains may contain only
`chart` and `cell`, and cells only `lo`, `hi`, and `closed`; legacy boundary
aliases are rejected. Definitions contain only `units`, `frame`, `clocks`, and
`ports_ordered`, with SI units, no clocks, the profile's fixed frame, and the
same ordered ports as the statement and payload. Extra origin, handedness, or
sign-convention annotations cannot silently alter the fixed frame.

These formats describe mathematical inputs to the auditor. They do not assert
automatic interoperability with the producer-side proof objects or establish
that the declared equations correctly model a physical robot.

### Fixed-stance `lp-primal` profile

This profile requires `claim.kind = "family-inclusion"` and frame
`"footprint centre, +z up"`. Its closed statement contains exactly `schema`
(`"frob.cert.payload.lp-primal/1"`), `ports_ordered`, `coordinates_m`,
`capacities_newton`, `force_floors_newton`, `weight_newton`, and `load_box`.
Coordinates are ordered two-component vectors. Capacities and floors each have
one entry per port, with `0 <= floor <= capacity`. Weight is strictly positive.
Positive force floors are supported and checked explicitly.

`load_box` has exactly `P_x` and `P_y`, each a two-entry `[lower, upper]` array
of first moments in N*m with strictly positive width. The design and force
bounds are fixed while the load varies over this closed rectangle.
The payload repeats every statement field and adds exactly `authority`,
`law_class`, `observed_before_decision`, `law`, and `vertices`. The policy is:

```json
{"authority":"independent-normal-force","kind":"causal","law":"adjustable","randomization":"none"}
```

The observation contract is
`{"clock":"static","observed_before_decision":["P_x","P_y"]}`. The payload's
`observed_before_decision` must be the same list. `law_class` is `"adjustable"`,
and `law` has exactly these fields:

- `kind = "multilinear-vertex"`;
- `arguments = ["P_x","P_y"]`;
- `box` equal to `load_box`;
- `convexity = "affine-command-constraints-on-load-box"`.

Exactly four distinct vertices must cover the four load-box corners. Each has
exactly `first_moment`, `forces_newton`, and `torque`. Force vectors follow the
declared port order. Moment and torque objects have exactly `frame`, `origin`,
`quantity`, `sign`, `unit`, and `value`: frame as above, origin
`"footprint centre"`, sign `"+z up right-hand"`, unit `"N*m"`, and quantity
`"first-moment"` or `"torque"`. Their values have two or three components,
respectively. The support torque must be `(P_y, -P_x, 0)`.

The primitive equations are exactly, in order, `sum f = W`, `sum x·f = P_x`,
`sum y·f = P_y`, and `force_floor <= f <= capacity`. The checker recomputes all
three equalities and every force bound at each corner. Bilinear interpolation
of the checked allocations preserves the equalities and the convex force box,
so this proves feasibility throughout the declared load rectangle. The same
vertices relabelled as an affine law, or chosen before observing either varying
load moment, are rejected. This is not a family of changing geometries, a
passive suspension model, or a dynamic controller certificate.

At most 64 unique ports, each with a nonempty name of at most 256 bytes, are
admitted. All exact payload scalars, including repeated law-box coordinates,
count toward the numeric-entry limit: `8*n + 29` entries for `n` ports. The
8,000,000-unit exact-work budget charges parsing and arithmetic before execution
with conservative cubic 32-bit-limb cost. Parsed integers, intermediate integer
products/sums, and reduced results obey the smaller of the caller's bit limit
and the compiled 16,384-bit cap. A large intermediate cannot evade that cap by
reducing to a small final rational. Entry, bit, and work exhaustion reject with
`limits.exceeded`.

The published stance specimen at half-width `3/14` uses forces
`["160","130","110","0"]` at first moments `["60","30"]`, with support
torque `["30","-60","0"]`; its other three corners are separately checked.

### Fixed-box `lp-farkas` profile

This profile requires `claim.kind = "family-exclusion"` and frame
`"scaled linear equations in force units"`. The closed statement contains
exactly `schema` (`"frob.cert.payload.lp-farkas/1"`), `ports_ordered`, `matrix`,
`rhs_newton`, `capacities_newton`, and `force_floors_newton`. The payload repeats
those fields and adds exactly `authority` and `multipliers`. The policy is:

```json
{"authority":"independent-normal-force","kind":"independent-box","randomization":"none"}
```

The matrix `A` is nonempty and rectangular, with one column per unique port;
`rhs_newton` (`w`) and `multipliers` (`y`) each have one entry per row. Floors
`l` and capacities `c` have one entry per port and obey `0 <= l <= c`. Matrix
coefficients and multipliers are dimensionless: all rows are already scaled
linear equations in force units. The exact ordered primitive equations are
`A*f = w` and `force_floors_newton <= f <= capacities_newton`.

The checker independently computes `z = transpose(A)*y`, `y_tw = y*w`, and
the support of the complete force box:

```text
beta = sum(z_i * c_i for z_i >= 0) + sum(z_i * l_i for z_i < 0)
gap = y_tw - beta
```

Acceptance requires `gap > 0` strictly. Zero multipliers, equality, and a
negative gap cannot prove exclusion. Positive floors contribute at negative
dual coordinates; discarding them would check a different system. At the
published stance point with half-width `1/5`, the independent results are
`z = ["1","0","0","-1"]`, `beta = "160"`, `y_tw = "165"`, and `gap = "5"`.

There are at most 64 rows and 64 ports. For `m` rows and `n` ports, the numeric
entry count is `m*n + 2*m + 2*n`. The exact-work budget is 8,000,000 units;
parsing and arithmetic are charged before execution using conservative cubic
32-bit-limb cost. Parsed integers and intermediate integer operations obey the
smaller of the caller's bit limit and the compiled 16,384-bit cap, including
intermediates that would disappear after rational reduction. Dimension, entry,
bit, or work exhaustion rejects with `limits.exceeded`.

This profile proves infeasibility of the declared fixed bounded linear system.
It has no `profile` field and retains its original wire format. A witness at
`v = 5` cannot establish the interval `v in (14/3, 6]`; that claim requires the
separate structural profile below. Passive authority, additional equations,
and an optimality claim remain outside both profiles.

### Affine RHS interval `lp-farkas` profile

The same proof kind and version admit `profile = "affine-rhs-interval"` under
payload schema `"frob.cert.payload.lp-farkas/1"`. This profile requires the same
static `family-exclusion` claim, scaled force-equation frame, independent-box
policy, and sole authority assumption as the fixed-box profile.

The closed statement contains exactly `schema`, `profile`, `parameter`,
`ports_ordered`, `matrix`, `rhs_affine`, `capacities_newton`, and
`force_floors_newton`. The payload repeats those fields and adds exactly
`authority` and `multipliers`. `rhs_newton` is not admitted alongside this
profile. The parameter object has exactly `name` and `unit`: the name matches
`[A-Za-z][A-Za-z0-9_]{0,63}`, and the unit is either `"1"` or `"1/m"`.

`rhs_affine` has exactly `offset` and `slope`, each a vector of strict rational
strings with one entry per matrix row. It defines
`w(t) = offset + slope*t`; offsets are in force units and slopes in force units
per parameter unit. The matrix, force floors, capacities, and one submitted
multiplier vector are constant throughout the interval. Their dimensions and
force bounds follow the fixed-box rules. Nonlinear expressions, varying
matrices or bounds, and endpoint-specific multiplier vectors are outside this
profile.

The exact ordered primitive equations are
`A*f = rhs_offset + rhs_slope*parameter` and
`force_floors_newton <= f <= capacities_newton`.
The domain chart is `"affine box linear system"`, with one reduced rational
pair for each endpoint and an explicit pair of closure booleans. For example:

```json
{"cell":{"closed":[false,true],"hi":["6","1"],"lo":["14","3"]},"chart":"affine box linear system"}
```

Slash-string endpoints, nested coordinate vectors, and extra domain or cell
keys are rejected. The complete raw domain in the bundle, embedded query, and
any offered query must agree before domain arithmetic. The complete statement,
including parameter name and unit, must also match before witness arithmetic.
Reversed intervals and singletons with either endpoint open are rejected.
A closed singleton is accepted only when its recomputed gap is positive.

The checker computes the fixed `z = transpose(A)*y` and complete box support
`beta`, including positive floors at negative dual coordinates. It then
recomputes both endpoint values of
`g(t) = y*(offset + slope*t) - beta`. For a nondegenerate interval, acceptance
requires all three conditions:

1. Both endpoint gaps are nonnegative.
2. Every closed endpoint has a strictly positive gap.
3. At least one endpoint gap is strictly positive.

Because `g` is affine, these conditions establish `g(t) > 0` at every admitted
parameter. A negative endpoint limit rejects even when that endpoint is open;
nearby interior points would still have negative gap. Zero gaps at both ends
reject even when both are open. An open zero endpoint gives no strictly
positive uniform lower bound for the gap over the interval.

For the stance matrix with rows `[1,1,1,1]`, `[1,1,-1,-1]`, and `[1,-1,1,-1]`,
use offset `[400,180,0]`, slope `[0,0,30]`, capacities `[160,160,160,160]`,
zero floors, and multipliers `[0,1/2,1/2]`. The exact gap is `15*t - 70`.
The domain `(14/3,6]` accepts with `z = [1,0,0,-1]`, `beta = 160`, and
endpoint gaps `0` and `20`; closing the lower endpoint rejects. No sampled
interior points or producer-supplied sign assertions establish this result.

The limits are 64 rows, 64 ports, and `m*n + 3*m + 2*n + 2` numeric entries,
including both domain endpoints. One 8,000,000-unit exact-work meter covers
domain parsing, interval-width validation, all payload parsing, fixed support,
and both endpoint computations. The envelope uses a separate bounded
8,000,000-unit pass for domain ingress, then compares raw query domains without
the legacy unmetered rational reader. The two passes together consume at most
16,000,000 charged units. Both enforce caller and compiled integer-bit limits,
including intermediate integer operations; the full computation uses the same
conservative cubic limb charges as the fixed-box checker. Limit exhaustion
rejects with `limits.exceeded`.

### Dimensionless single-constraint `interval-box` profile (BD-132, partial)

Version 1 independently evaluates one explicit scalar expression over a complete
rational parameter box using the auditor's outward-rounded dyadic arithmetic.
It certifies the inequality `expression <= 0` over that box, or strict failure
of that inequality everywhere in the box. It does not infer additional
constraints from a model name or establish that the expression describes a
physical robot. The profile is `single-constraint-box`; multiple simultaneous
constraints, physical quantity lowering, and broader mission specifications
require separate profiles.

The closed payload has exactly these fields:

| Field | Required value or encoding |
|---|---|
| `schema` | `"frob.cert.payload.interval-box/1"` |
| `profile` | `"single-constraint-box"` |
| `variables` | Ordered array of objects containing exactly `name` and `unit`; each unit is `"1"` |
| `split_set` | Array of unique declared variable names, with at most six entries |
| `box` | The complete domain object below, with one coordinate per variable in the same order |
| `comparator` | `"<="` |
| `dag_blake3` | Lowercase hexadecimal plain BLAKE3 digest of the actual canonical JSON DAG |
| `precision` | Positive integer dyadic precision `p`, within the integer-bit and work limits |
| `assertion` | `"holds"` or `"fails"` |
| `enclosure` | Object containing exactly `impl`, `precision`, `lo_grid`, and `hi_grid` |

Variable names are unique and match `[A-Za-z][A-Za-z0-9_]{0,63}`. There are
between one and 64 declared variables. The split cap applies only to the
declared `split_set`; a 20-variable expression with one split variable is in
scope. Every unsplit coordinate retains its full declared range and is still
included in interval evaluation. An empty split set is permitted. This checker
checks the supplied box; it does not perform a search or certify a subdivision
of a different parent domain.

The domain and payload box use this exact chart and nested coordinate encoding,
including for a one-dimensional box:

```json
{"cell":{"closed":[[true,true]],"hi":[["1","2"]],"lo":[["-1","2"]]},"chart":"dimensionless parameter box"}
```

The domain has exactly `chart` and `cell`; the cell has exactly `lo`, `hi`, and
`closed`. Coordinates are reduced integer-string pairs with positive
denominators. Each closure entry is an ordered lower/upper pair of booleans.
The three arrays have the same length. Reversed intervals and singletons with
an open endpoint reject. Open nondegenerate boxes are evaluated on their
closure, so an expression whose lower bound is zero at an excluded endpoint
does not receive a strict `fails` certificate from this profile.

The actual DAG is required in `proof.equations_dag`, with exactly `nodes` and
`root`. The root and all child references are zero-based integer indices.
References must point strictly backward. Every node is validated and evaluated,
including nodes unreachable from the root; evaluation is iterative. These are
the closed node forms:

| Operation | JSON node fields |
|---|---|
| Rational constant | `{"op":"const","value":"3/7"}`; integers use `"3"`, never `"3/1"` |
| Declared variable | `{"name":"x","op":"var"}` |
| Sum or product | `{"args":[0,1],"op":"sum"}` or `"product"`; nonempty argument list |
| Negation, absolute value, square root | `{"arg":0,"op":"neg"}`, `"abs"`, or `"sqrt"` |
| Subtraction, division, minimum, maximum | `{"lhs":0,"op":"sub","rhs":1}`, `"div"`, `"min"`, or `"max"` |
| Nonnegative integer power | `{"arg":0,"exponent":2,"op":"pow"}`; exponent at most 32 |

Unknown operations are rejected with `kind.out-of-scope`. Division rejects when
the denominator enclosure contains zero; square root rejects when its operand
enclosure includes a negative number. Each constant and box endpoint is rounded
outward at precision `p` before evaluation. Intermediate arithmetic uses the same
precision, also with outward rounding. Dependency overestimation can therefore
make a mathematically true statement inconclusive, in which case this profile
rejects the submitted certificate.

The declared digest is independently recomputed as
`hex(BLAKE3(serialize_canonical(proof.equations_dag)))`. The complete DAG is also
bound to the query; the checker never uses hash agreement as a substitute for
evaluating its nodes. This canonical JSON representation and its plain digest
are separate from the producer core's domain-separated binary `ExprDag`
representation. No automatic conversion or interoperability is asserted.

The claimed enclosure uses `impl = "frob-cert/dyadic-1"`, the same `precision`
as the payload, and canonical integer-string endpoints. A grid endpoint `m`
denotes `m * 2^-p`. Let the independently computed interval be `[L,U]` and the
claimed interval be `[C,D]`. Acceptance requires `C <= L <= U <= D`, together
with `U <= 0` for `holds`, or `L > 0` for `fails`. A broad claimed enclosure
cannot rescue an inconclusive independent computation. For example,
`x^2 - 1` over `[-1/2,1/2]` at precision 8 produces grid bounds `[-256,-192]`
and establishes `holds`; replacing the constant `-1` by `1` produces
`[256,320]` and establishes `fails`.

The mission envelope uses horizon `"static"` and the same ordered three
quantifiers as the mission LP profiles. `claim.kind` is `"family-inclusion"`
exactly when the assertion is `holds`, and `"family-exclusion"` exactly when it
is `fails`. The complete `frob.mission.query/1` object has exactly `schema`,
`model`, `assumptions`, `domain`, `policy_class`, `quantifiers`, and `statement`.
Its closed policy object is
`{"kind":"static-single-constraint","randomization":"none"}`. The model
matches `plant.model`, and the policy digest matches `plant.policy_class`.

The closed query statement copies exactly the payload's `schema`, `profile`,
`variables`, `split_set`, `box`, `comparator`, `dag_blake3`, and `precision`, and
adds `dag` containing the complete actual `proof.equations_dag`. It omits the
candidate's `assertion` and `enclosure`. The raw bundle domain, payload box,
embedded query domain, full statement, DAG, and any offered query are bound
before domain arithmetic. The claim and the computed sign are checked as part
of acceptance. An externally offered query must match the entire embedded
query canonically.

Definitions have exactly `units = "SI"`,
`frame = "dimensionless scalar parameter space"`, empty `clocks`, and empty
`ports_ordered`; extra origin, handedness, or sign annotations reject. Bundle
and query assumptions, side conditions, required side conditions, and alpha
spending are empty. Cost bounds, unresolved mass, and `proof.receipt` are absent.
The sole primitive equation is `"expression <= 0"`. Generic mission review,
class-cap, weakest-input, and false-authorization-flag rules continue to apply.

The DAG has at most 4,096 nodes and 16,384 child references. Parsing counts all
numeric inputs, including both parts of rationals, grid endpoints, precisions,
indices, and exponents. All integer inputs, results, and arithmetic
intermediates respect the tighter of the caller's bit cap and the compiled
16,384-bit cap. Conservative operation-specific scratch bounds are checked
before arithmetic, so an operation may be refused even if cancellation or
final dyadic rounding would produce a smaller result.

There are two independent 8,000,000-unit meters: one for envelope domain
ingress and one for the complete proof, including a second bounded pass over
the box. The two passes together consume at most 16,000,000 charged units. The
proof report's `work` is the latter meter's consumption. Numeric parsing and
arithmetic are charged beforehand using conservative cubic 32-bit-limb costs;
nodes and references also consume work. Limit exhaustion rejects with
`limits.exceeded`. The public `recompute_enclosure` helper checks a payload and
actual DAG with these limits; only the full auditor establishes envelope and
query binding.

### Three-tick docking `finite-game` profile (BD-132, partial)

Version 1 checks a supplied deterministic causal policy for one fixed docking
design. The hidden gain is chosen from a finite nonempty support and remains
fixed for the execution. Position is measured in metres, velocity and packet
error in metres per second, commands in metres per second squared, and time in
seconds. Gain is dimensionless. The initial state is `(x,v) = (0,0)`. Commands
are held over the three unit ticks, with exact transitions

```text
v[k+1] = v[k] + gain*u[k]
x[k+1] = x[k] + v[k] + gain*u[k]/2
```

The position transition uses the velocity before that tick's update. The only
informative packet samples `v[1]` at time 1 and reports `reading = v[1] + error`,
where every real error in the closed interval `[-reading_error, reading_error]`
is admitted. Decisions and immediate command latching occur at times 0, 1, and
2. Delivery precedes a decision at the same instant, so a packet arriving
exactly at time 1 is available to the second command. The required terminal
state at time 3 is exactly `(1,0)`.

The payload contains exactly `schema`, `profile`, `game`, and `policy`, with
`schema = "frob.cert.payload.finite-game/1"` and
`profile = "three-tick-docking"`. A complete `game` object is:

```json
{
  "command_bound": "3/4",
  "gain_persistence": "fixed-per-execution",
  "gain_support": ["1", "2"],
  "initial_position": "0",
  "initial_velocity": "0",
  "packet_arrival_time": "1",
  "packet_sample_time": "1",
  "reading_error": "1/4",
  "terminal_comparator": "==",
  "terminal_position": "1",
  "terminal_velocity": "0"
}
```

All keys are required and no additional keys are admitted. Scalars use reduced
slash rational strings; integers omit `/1`. The gain support has between one
and 64 unique positive rational entries. The profile requires
`1/2 <= command_bound <= 1`, a nonnegative error radius, and an arrival time at
or after sampling. Initial position and velocity, sampling time, terminal
position and velocity, persistence, and comparator are fixed to the values in
the example. Alternative dynamics, resampled gains, additional packets,
different units, and broader terminal predicates require another profile.

The closed policy has one common first command, a reading threshold, and one
pair of later commands for each possible information condition:

```json
{
  "probe": "5/8",
  "reading_gt": ["-3/4", "1/8"],
  "reading_le": ["-1/4", "-3/8"],
  "threshold": "7/8",
  "without_packet": ["0", "0"]
}
```

Pair entries are commands at decisions 1 and 2. Before the packet arrives,
the command comes from `without_packet`, independently of gain and reading.
After arrival, `reading <= threshold` selects `reading_le`; otherwise it
selects `reading_gt`. These sets partition the entire reading axis without
overlap at equality. This policy language makes equal arrived histories choose
equal commands by construction. There is no per-world command lookup. Every
candidate command, including a command on an unreachable branch, must respect
the actuator bound; the probe is checked first, followed by the three command
pairs in the order `without_packet`, `reading_le`, `reading_gt`.

For each gain `g` and probe `p`, the auditor independently computes the complete
possible reading interval `[g*p - error_radius, g*p + error_radius]`. The lower
branch is reachable exactly when the lower endpoint is at or below the
threshold; the upper branch is reachable exactly when the upper endpoint is
strictly above it. Every reachable branch is replayed through all three exact
transitions, with packet availability checked at each decision. Both terminal
equalities must hold. Error changes only the selected reading branch, and
commands are constant within a branch, so these replays cover the full error
interval. The checker separately recomputes both error-endpoint executions for
the report, including two entries when the error radius is zero.

`reachable_branches` counts the reachable reading branches separately for each
world, even when the packet is late and both branches produce the same blind
commands. It is not a count of distinct delivered histories. In this restricted
binary-threshold policy language every reachable branch also contains an error
endpoint; this fact would not justify endpoint sampling for arbitrary policy
tables, which are outside the profile.

For the example above, the reading intervals for gains 1 and 2 are `[3/8,7/8]`
and `[1,3/2]`. Their commands are respectively `(5/8,-1/4,-3/8)` and
`(5/8,-3/4,1/8)`, and both reach `(1,0)`. At error radius `5/16`, the reading
`15/16` is shared by both worlds; a threshold at `15/16` routes that reading
to one common continuation, which fails in one world. Equality cannot be
converted to strict separation. A late packet likewise cannot silently select
commands using a future reading.

The complete envelope uses only `claim.kind = "family-inclusion"`, horizon
`"three-unit-ticks"`, and the standard ordered mission quantifiers given above.
The domain is the exact fixed-design marker:

```json
{"cell":{"closed":[true,true],"hi":["0","1"],"lo":["0","1"]},"chart":"fixed three-tick docking design"}
```

Definitions contain exactly `units = "SI"`,
`frame = "docking rail 1D, +x toward dock"`, `clocks = ["docking-clock"]`, and
`ports_ordered = ["actuator"]`. Extra origin, handedness, sign, or timing
annotations reject. Assumptions, side conditions, required side conditions,
and alpha spending are empty. Cost bounds, unresolved mass, `proof.receipt`,
and `proof.equations_dag` are absent. The exact ordered primitive strings are:

1. `v[k+1] = v[k] + gain*u[k]`
2. `x[k+1] = x[k] + v[k] + gain*u[k]/2`
3. `reading = v[1] + error`
4. `abs(u[k]) <= command_bound`
5. `x[3] == 1`
6. `v[3] == 0`

The closed `frob.mission.query/1` object has exactly `schema`, `model`,
`assumptions`, `domain`, `policy_class`, `quantifiers`, and `statement`.
Its statement copies exactly the payload's `schema`, `profile`, and complete
`game`; the candidate `policy` is a witness rather than part of the requested
game. The policy class is exactly
`{"decision_makers":1,"indexing":"nominal-design","kind":"causal","randomization":"none"}`.
The model and policy digest match the plant declaration, and the full offered
query must match the embedded query canonically. The profile binds all game
fields before parsing its arithmetic, including gain support, persistence,
arrival time, reading error, bounds, and terminal predicates. Generic review,
class-cap, weakest-input, and false-authorization rules remain in force.

There are `2*(number_of_gains + 16)` numeric integer components in the payload,
counting numerator and denominator of each rational, including implicit
denominators of one. The caller's numeric-entry cap is checked before parsing.
All parsing and arithmetic use the same bounded `ExactWork` as the LP profiles,
with an 8,000,000-unit meter, conservative cubic limb charges, and the tighter of
caller and compiled integer-bit limits on inputs, intermediates, and results.
Even rational comparisons use bounded arithmetic. The fixed domain is
recognized without numeric parsing before the generic domain reader can run.
Unknown tagged schemas cannot fall back to the legacy numeric reader.

The `recompute_game` helper checks a payload with those limits; only the full
auditor establishes bundle and query binding. This is a witness checker, not a
policy synthesizer or an impossibility checker. Rejecting one candidate does
not prove a design infeasible. General scenario trees, continuous design cells,
multiple observations, arbitrary reading partitions, and automatic conversion
from the core `FiniteGamePayload` are not implemented by this profile.

## 9. Oracles

- **BLAKE3 (`KA-223`):** Official BLAKE3 published test vectors checked in under `tests/vectors/blake3_official_vectors.json` (plain, keyed, and derive-key modes with extended 131-byte output across all standard boundary input lengths).
- **Exact arithmetic (`PO-AUGUR-02`):** Independent in-crate schoolbook reference implementation in `tests/` differential-tested across `10^6` seeded random operations and fixture certificate values.
- **Interval outward rounding (`PO-AUGUR-03`):** Property tests verifying that exact rational results lie inside every computed dyadic enclosure and that each bound is within 1 ULP (`2^-p`) of the exact bound, plus the stance-dual worked case (`[14/3, 6]` vs `[47/10, 6]` at `2^-40`).
- **Canonical round-trip (`KA-222`):** Byte-exact re-serialization and negative-control mutation builds (`nc-skip-key-order`, `nc-interval-mul-nearest`, `nc-dup-key-first-wins`).
- **Rational LDLT (`BD-027`, partial):** `tests/rational_ldlt.rs` covers independent known answers, integer-built factorization oracles, permutations, nonpositive pivots, misleading producer annotations, strict encodings, resource limits, complete statement/query binding, and actual CLI verdicts and recomputed pivots.
- **Polynomial identities (`BD-027`, partial):** `tests/poly_identity.rs` covers the binomial identity and its coefficient mutant, the Hamilton quaternion product's multiplicative norm identity and its sign mutant, exact cancellation, variable renaming, malformed and unused cyclic nodes, bounded expansion/storage/work, query binding, and real CLI replay.
- **Stance inclusion (`BD-132`, partial; KA-207):** `tests/lp_primal.rs` contains the four independent published force allocations, interior bilinear-law checks, a feasible positive-floor case, and resealed mutations of port associations, bounds, moments/torque, observations, law class, coverage, query scope and metadata. It also exercises numeric limits, registry dispatch and standalone CLI replay in an empty environment.
- **Box exclusion (`BD-132`, partial; KA-208):** `tests/lp_farkas.rs` contains the exact 165-versus-160 stance dual, strict-boundary and perturbed-dual controls, negative dual coordinates with positive floors, 384 independently constructed feasible systems that must never be excluded, dimension/entry/bit/work limits, complete query binding, and standalone CLI reports and byte-preserving reserialization.
- **Affine interval exclusion (`BD-132`, partial; KA-208):** `tests/lp_farkas_interval.rs` contains the exact open stance threshold, increasing and decreasing gaps, zero and negative open endpoint controls, nonempty singleton and empty/reversed interval cases, positive-floor support, and 96 independently constructed feasible affine force segments that must never be excluded. It also covers complete parameter/statement/domain binding, unsupported profiles and coordinate aliases, caller bit limits through the complete envelope, intermediate overflow and work limits, fixed-profile compatibility, and standalone CLI verdicts and byte-preserving reserialization.
- **Single-constraint interval certificates (`BD-132`, partial):** `tests/interval_box.rs` covers independently known nonlinear inclusion and exclusion bounds, outward rational rounding, all admitted operations, strict/open boundaries, undefined operations, a 20-variable box with one split variable, and a strong-coupling inconclusive control. It includes independently integer-evaluated counterexamples, narrowed producer bounds, resealed DAG/hash/query/domain mutations, malformed and cyclic nodes, unsupported units and metadata, caller limits including intermediate overflow, and standalone CLI query binding and byte-preserving reserialization.
- **Causal docking witnesses (`BD-132`, partial):** `tests/finite_game.rs` uses exact known command sequences, an independent integer oracle for all 561 design points, exact boundary and late-packet controls, reachable reading branches, gain-support amendments, query and metadata mutations, caller resource limits, and standalone CLI replay with byte-preserving reserialization. The 217 rejected grid candidates are reported as rejected candidates, not as exclusion certificates.
- **Cross-implementation oracles (downstream, `N12-10`):** Differential comparison in `frob-conformance` against `fs-blake3` and FrankenSymPy.
- **Test and evidence conventions (`STD-TEST`):** All unit, property, negative-control, and end-to-end tests in `frob-cert` follow `docs/testing/CONVENTIONS.md`.

## 10. Known Gaps

- The closed proof-kind registry has 28 kinds and seven enabled checkers: `rational-ldlt`, `poly-identity`, `lp-primal`, `lp-farkas`, `interval-box`, `finite-game`, and the existing `weight-patch-audit`. In the default build the other 21 kinds remain `not-implemented` and return `unsupported`; unknown kinds reject. The test-only `registry-fixture` feature instead marks `alpha-root` disabled.
- `BD-132` remains partial. The LP profiles above cover a fixed stance with an adjustable rectangular-load law, fixed bounded linear systems, and one-dimensional affine RHS intervals with constant matrix, bounds, and dual. The interval profile covers one explicit dimensionless nonlinear constraint over a multidimensional box. The finite-game profile checks a causal threshold policy for a fixed three-tick docking design with finite persistent gains and bounded reading error. The independent `frob-lemma` writers emit fixed-stance primal, fixed-box Farkas, affine RHS Farkas, and three-tick docking candidates from explicit typed mathematical inputs; they return no auditor verdict. Configurable examples derive exact rectangular-stance corner allocations and two-gain docking policies, while production mission search remains outstanding. General geometry-to-constraint lowering, changing LP matrices/bounds, broader law/authority models, general finite scenario trees, the other three first-slice mission checkers, writers for the remaining profiles, automatic general `ProofObject` interoperability, and public `frob prove verify` integration remain outstanding. These profiles do not by themselves complete GATE-LEMMA-03.
- `BD-027` remains partial: polynomial identities modulo relations, proposer-side proof production, and public proof verbs are still outstanding. Broader theorem-card and analysis applications require their own statement derivations. The independent auditor does not prove that an input model matches a physical robot or authorize hardware execution.
- Transcendental functions (`sin`, `cos`, `exp`, `log`) are intentionally outside the M0 interval set and the `interval-box` grammar; nodes using them reject with `kind.out-of-scope`.
- Multiplication and division use straightforward schoolbook and Knuth Algorithm D routines (within the 12,000-line readability cap); asymptotically faster algorithms (e.g., Karatsuba) are deferred unless profiling shows a certificate budget breach.
- The fourth clause of `GATE-WS-03` (corpus-wide verdict parity between standalone `frob-verify` and in-daemon `prove.verify`) is measured at M1 by `N25bp4-01`.
