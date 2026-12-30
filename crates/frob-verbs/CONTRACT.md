# `frob-verbs` Contract

`frob-verbs` is layer 6 (rank 4, tier Solid, cap 22,000 lines with tests) of the FrankenRobotics core workspace.

## Purpose

Compile `registries/verbs.toml` (schema `frob.verbs/1`) once at build time into the single authoritative static verb table (`VERBS`, `TASK_CLUSTERS`, `SCHEMAS`, `REGISTRY_DIGEST`) consumed by both `frob-cli` and `surface/frob-mcp` (ADR-TETHER-01), enforcing build-time registry lints `RL-01` through `RL-24` so neither surface can drift or admit malformed entries. Under `--no-default-features --features registry-only` (ADR-TETHER-02), expose the registry table, name map, schema identifiers, and strict parser/linter without linking `frob-fsim` or any physics or subsystem crate.

### Registry Format (`frob.verbs/1`) and Specimen Entry

Top-level tables admitted at M0 (closed schema; any other top-level key fails `RL-13` `unknown-field`): `schema = "frob.verbs/1"`, `[[verb]]`, `[[task_cluster]]`, `[[retired_name]]` (requiring `name`, `use`, `reason`), `[counts]`, and `[[addition]]` (`[[admission_check]]` is added by N32ax-01 at M2).

```toml
schema = "frob.verbs/1"

[[verb]]
name = "design.check"
cluster = "design"
kind = "read"
tier = "S"
capabilities = ["design:read"]
input_schema = "frob.design.check.in/1"
output_schema = "frob.design.check.out/1"
refusals = ["FROB-REF-101", "FROB-REF-104", "FROB-REF-107", "FROB-REF-110"]
idempotent = true
cost_model = "static: under 2 s for template-sized designs"
first_milestone = "M1"
task_clusters = ["author", "places"]
examples = ["frob design check quad-a --json"]
purpose = "Run the preflight stages and the analyses marked for check; return findings with ranked repairs."
use_when = "After any edit and before any simulation."
owner = "frob-design"
schema_version = 1
paginated = false
exports = false
estimable = false
```

Later-bead entry fields remain refused as `unknown-field` until their owning bead lands: `needs_groups` (N33c-32, M0), `memo` (BD-111, M1), `reports` (BD-139, M1), `threats` (N37-01, M1), `uses` (N35-07, M2), `consumes` and `claim_kinds` (BD-308, M3), `consumes_evidence` (N37-26, M3, scoped to non-pass-through/non-screening verbs plus `accepts = "verdict"` parameters), `max_wall_ms` (N37-13, M3), `same_engine_as` (N28c-29, M3), and `engines` (N32ax-02, M4).

## Inputs

- `eval.preanalyze` (N24b-06) answers with the record `frob.preanalysis/1` of `frob-arena` unchanged, so its hash is the one a study plan cites. More than 1,024 units receive `FROB-REF-215`. A declared verdict that no outcome leads to receives `FROB-REF-532`, whose repairs are commands. Without `--json` the CLI prints the record as a table (`preanalysis_lines`).
- RC2-10 adds `design.templates`, `design.new`, `design.import`, `design.edit`, `design.diff` and `design.view`. CLI and MCP share these handlers. Use a workspace-relative destination ending in `.fbot`. Imports may contain private source text and meshes. New documents and mesh blobs use mode `0600`, subject to the process umask. Repeating a write preserves permissions on identical files and refuses to overwrite different bytes. With the referee feature, a robot file may be supplied directly wherever the corresponding imported document is accepted.

- RC2-13 adds `design.check`. It reads a `.fbot` document, or with `referee` a robot file, and an optional `frob.task/1` file named by `--mission`, whose `world` and `randomization` sections set the thresholds. Every other section of that file is listed as not judged. A range counts at its hard end. Unknown names, units and values outside a stated range are refused, never clamped.
- RC2-14 adds `control.synth` (with `referee`). It works a controller out from a `.fbot` document or a robot file and lets it drive the robot's own simulation along a short course before it answers. The outcome is `ok`, `synthesized-failed` with the class of the failure, or `not-synthesizable` with the mode no rule here can hold. Exit 0 stands only for a finished `ok`; with `--require` a missing rule is `FROB-REF-421`. A failure under this baseline is not a verdict on the design, and every answer says so.

- With `referee`, `control.show`, `sim.run` and `eval.run` resolve the four N22b-39 synthetic controllers from an embedded `fixture:<name>` or a complete controller identity. The only accepted pairs are `two-latch` on its own task and `quad-sym` on `slippery-strip`. An unknown controller, mismatched task or partial fixture horizon is refused before the first physical step.
- With `referee`, `sim.run` steps `g1`, `quadruped-12`, a `.fbot` document or a robot file (`.xml`, `.mjcf`, `.urdf`). A template defaults to a flat floor. An imported robot keeps its own surroundings until a scene replaces them. Plain `g1` without `scene` and `hold` stays the contact-free BD-024 run. Paths must be relative without `..` or symbolic links. Other paths receive `FROB-REF-734`.
- RC2-15 adds `scene.gen` and worlds in runs. `scene.gen` works a world out from a family, its parameters and a seed, and writes its recipe as a `.fscene` file. A `sim.run` with `--scene FILE.fscene` puts the robot's first link above the start of that world and its lowest point on the ground. The world leads along x. Refused with `FROB-REF-802` are an unknown parameter, a value outside its range, an edge that is sharper than the contact profile allows, a robot that would already touch the first obstacle, and soft ground. The run's manifest carries the whole recipe, so a replay needs no file. The world's contacts have priority 1, or one more than the highest that the robot states, and `import_loss` says so.

- RC2-11 adds cells. `eval.run --cells PLAN.jsonl` and `eval.compare` with repeated `--design` turn every episode into an address, run what the ledger does not hold and store each result when its episode ends. The answer names every cell and counts all of them by status. `--budget cells=N` or `wall_s=S` ends a request early with exit code 2, `complete: false` and the command that finishes it. `--estimate` runs and writes nothing. A key stands for the content of its plan, so an edited plan under the same key is `FROB-REF-803`. `run.show CELL` prints the address and the results, and `sim.replay CELL` runs the cell again from the ledger alone. A cell of another engine pin or runner version is refused. Two results for one address are `FROB-REF-902`, and both are kept.

- RC2-22 adds missions. `task.new` writes a `.ftask` file from a template, and `task.check` reads one back and lists what in it judges nothing, is judged by nobody yet, or cannot run (exit code 2). `sim.run`, `eval.run` and `eval.compare` take `--mission FILE.ftask`. Such a run is a cell of a drawn world. It ends when the mission is decided, and its record keeps every requirement as satisfied, violated or unknown, with its margin and the step that decided it. An unknown requirement is never counted as met. The mission states world, time and task, so `scene`, `seconds`, `task` and `start` beside it are `FROB-REF-802`. The contact profile is the first one that passes the laws which the ground needs, and a named one that fails such a law is refused. An input schema may leave a default out while another argument is given: `x-frob-default-unless-present`.

- RC2-16 adds motors. `motor_card`, `gear` and `battery` of a `.fbot` document name cards of the catalogue or `.fcard` files beside the document, whose bytes are kept with the run. The referee then drives the joints through these motors, and `result.scene.motors` states the cards and the account of the energy. `telemetry.energy` reads that account back for a run, for one world of a batch or for a cell. An account that misses more than 1 % of the energy, or one with an ideal joint, is a finding (exit code 2) and settles no requirement on energy, battery or bus. The digest of the cards, the charge and the temperature of the windings at the start are part of the address of a cell. A robot with motors is solved in steps of at most 0.5 ms, which `result.scene.step_s` states: at 2 ms the motors and the body ring against each other. The answer lists the laws that its contact profile fails at that step, a mission chooses its profile by them, and all robots of one batch or one comparison run in the same steps.

- `registries/verbs.toml` (or the negative-control override `FROB_VERBS_REGISTRY`, rejected in release verification by `N34p4-03`'s `xtask check-generated`).
- Referenced JSON Schema files under `schemas/` (`<schema id with / replaced by .>.json`, or `FROB_VERBS_SCHEMAS_DIR`).
- `registries/refusals.toml` through `frob_core::registry::refusals::RefusalRegistry`.
- Optional `registries/scopes.toml` (warning-only for `RL-15` until M2 `N32b-01` lands it, error thereafter).
- Cargo feature flags `registry-only`, `handlers` (default; links `frob-weights` and `frob-worldmodel` and no FrankenSim crate beyond `frob-core`'s bedrock), `referee` (opt-in, UBR-03: links `frob-fsim` with its `referee` group and `frob-chronicle`, and runs `sim.run`; without it `sim.run` answers `FROB-REF-790`), and `conformance` (debug/test builds only); `gauntlet-mutations` and the planted-defect features `nc-bare-unknown-verb`, `nc-second-envelope` (`GATE-TETHER-03`, N32a-03) and `nc-omit-805`, `nc-key-in-required`, `nc-append-990` (`GATE-TETHER-02`, NJL-01) are forbidden in release builds and never enabled in production.
- Envelope (N32a-03): a verb handler's outcome (a result with its `frob_core::evidence::ClaimProduct`, a `frob_core::refusal::Refusal` or a code with its fields, or a job report), the verb's output schema, and the caller's writer.
- Dispatch (N32a-04): a `dispatch::Request` (verb name, optional action, JSON arguments, `CommonArgs`, session auth/scopes, session budget, `RunTier`), pluggable `NameResolver` and `FixtureResolver` (`N34p3-01` hook), a `HandlerTable` (under `feature = "handlers"`), and an optional mode-`0600` Unix domain socket path for `frobd`.

### Measuring an action head with `weights.xray`

Run the saved tug example from the repository root.

```sh
frob weights xray crates/frob-verbs/tests/fixtures/tug-100011-tied-8.safetensors \
  --spec crates/frob-verbs/tests/fixtures/tug-xray.json --key tug-xray-1 --json
```

The [spec](tests/fixtures/tug-xray.json) pairs two nonempty, finite matrices of the same
shape, `fail_traces` and `pass_traces`. Each row is one observation. The singular values
describe their difference. The Jacobian condition number measures the declared head at
the mean failing observation. An optional `anchor_spectral_floor` must be finite and nonnegative.

* Omit the head to measure traces alone. The condition number defaults to 1 in this mode.
* For a single ReLU layer, supply both legacy strings `w1_tensor` and `b1_tensor`.
* For an explicit network, supply `head.weight_id` from `weights.inspect` and a nonempty
  `head.layers` array in execution order. Each entry names a unique `weight_tensor`
  of shape `[out, in]`, a unique `bias_tensor` of shape `[out]` and an `activation`
  of `tanh`, `relu` or `linear`. The first input width must match the trace width.
  Each later layer consumes the preceding output. Use exact archive names throughout.
  The handler rejects mixed modes, unknown fields and stale checkpoint identities.

The fixture is the unchanged `100011-tied-8.safetensors` from the `frob-sole-transport-77ic2`
support study, seed 100011 at 96 transitions. Its two illustrative trace pairs probe
the steering, throttle and brake outputs at 0 m lateral error and 0.30 m/s.
This offline diagnostic gives an estimate and makes no claim about driving performance
or hardware safety.

### Replaying a mirrored Ackermann action head

For the offline straight-lane experiment, pass `--symmetry-mode output-reynolds`
to `weights.patch` and include a `paired_head` object in the patch spec. The
following example uses the tensor names from the tug fixture above.

```json
{
  "mode": "output-reynolds",
  "context": "zoo-ackermann/straight-empty-lane/vehicle-state/1",
  "channels": ["lateral_error_m", "speed_mps", "steer_rad", "throttle", "brake"],
  "signs": [-1, 1, -1, 1, 1],
  "layers": [
    {"weight_tensor": "hidden.weight", "bias_tensor": "hidden.bias", "activation": "tanh"},
    {"weight_tensor": "output.weight", "bias_tensor": "output.bias", "activation": "linear"}
  ],
  "held_out": [
    {"id": "left-01", "error_m": 0.2, "speed_mps": 0.3},
    {"id": "right-02", "error_m": -0.1, "speed_mps": 0.4}
  ]
}
```

Use the same object and the returned `paired_head_blake3` with the patch ID
in the interim `weights.eval` suite and promotion manifest. Supply the patched
file so evaluation can reload the selected weights and biases. Omit the
suite scalar `symmetry_defect`. Changing the ordered states, layer keys,
context, checkpoint ID or patch ID invalidates the pin. Each state needs a
distinct ID, at most 1 m absolute error and forward speed from 0 to 12 m/s.

For each pair the frozen network runs twice. The projection reverses steering
and preserves throttle and brake when transforming the reflected output back
before averaging. The result includes the first action pair, worst absolute
mirror residuals and mean squared lateral error after one 100 ms step of
the obstacle-free bicycle model from both sides. The paired gate requires
residual below 1e-14, within `eps_sym`, and no increase in mean squared error.
The serialization probe and the other gauntlet checks remain separate.
Omitting both paired fields keeps the legacy evaluation with no paired claim.
Run `scripts/e2e/weights_paired_head.sh` for the seeded 1,000-pair test.

## Outputs

- `sim.estimate` sizes a template from its compiled bodies, joints and collision shapes without stepping physics. A resolved file gets a canonical `design_id` and a cost fingerprint independent of its path. Without the referee importer, raw XML sizing remains available using static element counts and a source digest only.

- `design.view` returns side and top SVG by default, canonical text with `--as json` and a not-linked refusal for `--as sexpr` pending BD-057. The file verbs report design identity, mass, centre of mass, reach, stance, assumptions, import losses and the contact table. Simulation and sill comparison report the same design identity and disclose guessed contacts. These observations grant no execution or safety approval.

- `$OUT_DIR/verbs_table.rs` included by `frob_verbs::registry`:
  - `VERBS: [VerbEntry; N]` sorted strictly by `name` (UTF-8 / code-point order) for `O(log N)` binary search (`lookup`, `lookup_tool`).
  - `TASK_CLUSTERS: [TaskCluster; K]` (empty at M0; populated by NJL-05 at M1).
  - `SCHEMAS: [(SchemaId, &str); S]` carrying canonical JSON schema text (with `conformance_only` properties stripped whenever `feature = "conformance"` is disabled).
  - `REGISTRY_DIGEST: [u8; 32]` and `REGISTRY_DIGEST_HEX: &str`: domain-separated BLAKE3 digest over the canonical JSON serialization of sorted entries under `frob.verbs/1`.
- Pure parser, linter, derivation engine, and deterministic code generator (`frob_verbs::registry::{entry, derive, lint, names, schema_id, codegen}`) shared directly with `build.rs`, plus the canonical entry schema `schemas/frob.verbs.entry.1.json` (`frob.verbs.entry/1`, NJL-01).
- Derived members on `VerbEntry` (NJL-01, included in `registry-only`): `common_properties`, `input_schema_with_common_fields`, `envelope_schema` (delegating to N32a-03), `all_refusals`, `short_doc`, `tags`, `annotations`, `PROCESS_OPTIONS`, and the post-strip lint `common-property-shadowed` plus `RL-11` (`description-too-long`).
- `registry::lookup_entry_json` returns the canonical JSON row for a registered name. The build generates those rows with the serializer used for the registry digest.
- `frob_verbs::envelope` (N32a-03): `frob.envelope/1` and `frob.progress/1` (hand-written schemas in `crates/frob-verbs/schemas/`), the `Envelope` builder and canonical serializer, `ExitCode`, the reader `read_envelope`, the per-verb schema `envelope_schema(entry)`, the output guard `serve`, and the stream checker `check_stream`.
- `frob_verbs::dispatch` and `frob_verbs::rpc` (N32a-04): `Dispatch` trait (`submit`, `cancel`, `stream`), `DispatchCx`, `Request`, `CommonArgs`, `ResolvedRequest`, `JobStream`, `Pipeline` (steps 1–5), `InProcess` back end (`#[cfg(feature = "handlers")]`), `Socket` back end and `DaemonClient` (available under both `handlers` and `registry-only`), `rpc` (`frob.rpc/1` canonical NDJSON framing and `serve` / `RpcServerHandle`), `granularity::check_control_plane_granularity`, `mask_envelope_for_parity`, and the synthetic dispatch fixture (`dispatch::fixture`).

### Verb-Entry Derivation by Kind (NJL-01)

`frob_verbs::registry::derive` derives every surface-visible property, refusal, annotation, tag, and description purely from an entry (importing only `std`, `frob-core`, and `registry::entry`, never reading `first_milestone`, compiled by `build.rs` and under `registry-only`).

#### Kinds Table and CLI Spellings

| Kind | Common input properties (fixed order) | CLI flags | Appended surface-wide refusals |
|---|---|---|---|
| `read` | none (paginated `read`: variation 1) | — | 720, 723, 724, 802 |
| `run` | `sync_wait_ms`, `idempotency_key`, `budget`, `estimate_only`, `on_cancel`, `envelope_scope` | `--sync-wait-ms`, `--key`, `--budget`, `--estimate`, `--on-cancel`, `--envelope-scope` | 701, 702, 703, 704, 720, 723, 724, 761, 802, 803, 805 (plus 808 via `sync_wait_ms`) |
| `mutate` | `idempotency_key`, `expected_parent` | `--key`, `--expected-parent` | 720, 723, 724, 725, 802, 803, 804, 805 (805 omitted if `key_optional = true`) |
| `admin` | none | — | 720, 723, 724, 802 |

- `sync_wait_ms` (`int53`, `0..=wait.mcp_max_ms <= 30_000`, MCP default `wait.mcp_ms`, CLI default `"to-completion"`): out-of-range values fail as `FROB-REF-802` (exit 3).
- `idempotency_key` (`string`, `--key`): never listed in JSON Schema `required`; carries `x-frob-key: "required"` (or `"optional"` when `key_optional = true`) so missing keys reach admission and fail uniformly as `FROB-REF-805` on both surfaces.
- `on_cancel` (`string`, default `"leave"`): admits exactly `"leave"` and `"cancel_job"`; retired `"leave_running"` fails schema validation (`FROB-REF-802`).
- `envelope_scope` (`string`, optional, `--envelope-scope`): matches `^(gate|campaign|pretrain):[A-Za-z0-9._-]+$`; `"adhoc"` and unprefixed strings fail as `FROB-REF-802`.
- `FROB-REF-990` (internal fault) is never appended to any generated list.

#### Variations Driven by Fields and Tables (1–16)

| # | Driven by | Adds to input schema | Appends | Lands with |
|---|---|---|---|---|
| 1 | `paginated = true` on `read` default or `read` action | `cursor` (`--cursor`), `limit` (`--limit`, `int53`), `follow` (`--follow`) | 806, 807 (action-scoped) | NJL-01 |
| 2 | `estimable = true` on non-`run` | `estimate_only` (`--estimate`); no `budget`, no `70x` | none | NJL-01 |
| 3 | `key_optional = true` (`RL-21`) | `idempotency_key` gets `x-frob-key: "optional"` | omits 805 | NJL-01 |
| 4 | Any `int53` (or unrecognized type, fail-closed) at any schema depth | none | 808 | NJL-01 |
| 5 | Non-empty `actions` list | `action` (`--action`, sorted enum) + action-scoped union | union of action codes | NJL-01 |
| 6 | Non-empty `needs_groups` | none | 790 | N33c-32 |
| 7 | `params`: `artifact-input<F>`, `artifact-ref<F>`, `artifact-identity<F>` | none | 891 (`artifact-identity` also 892) | NJL-01 |
| 8 | `params`: `foreign-file` | none | 893 | NJL-01 |
| 9 | `params`: path-taking (`artifact-input`, `artifact-identity`, `foreign-file`) | none | 734, 828 (only when in `registries/refusals.toml`) | NJL-01 / N37-REF |
| 10 | `registries/loop.toml` `requires` row | `override`, `override_reason` (`<= 500` chars) | none | N28a-02 (M1) |
| 11 | Every `run` entry | `from_proposal` (`--from-proposal`) | 804 | N28c-14 (M4) |
| 12 | Every `run` entry | `machine` (`--machine`) | `MACHINE_NOT_LOCAL` (6xx) | N41-12 (M4) |
| 13 | `engines` beyond `["native"]` | `engine` (`--engine`) | `engine-*` (6xx) | N32ax-02 (M4) |
| 14 | `memo = true` | `no_memo` (`--no-memo`, default `false`) | none | BD-111 (M1) |
| 15 | `reports = true` or artifact-reading `params` | none | 814, 816, 819, 873, 889, 895, 897 | BD-139 (M1) |
| 16 | `[[admission_check]]` rows naming the verb | `admission_checks`; `diagnostic_override` when declared | check `refusals` | N32ax-01 (M2) |

#### Actions, Annotations, Tags, `short_doc`, Shadowing, and Not-Implemented Rule

- **Actions:** Selected solely with `action` / `--action <name>` (sorted enum; omitted runs the default action; no per-action flags or positional words). Common properties, capabilities, and appended refusals follow the selected action's kind and fields; `eval.ledger` actions (`open`, `close`, `seal`) keep kind `admin` with no key (`--key` fails as `802`). The flat MCP input schema describes each non-universal common property with its owning action(s) and enforces cross-action exclusions via `allOf` (`FROB-REF-802` at `/<prop>`).
- **Annotations & tags:** `read_only` iff default and all actions are `read`; `idempotent` iff `entry.idempotent` and no action is `run` or `mutate`; `destructive` iff an `admin` default or action has `destructive = true` (default on `admin` actions); `open_world_hint` is always `false`. `tags` emits `cluster:<c>`, sorted distinct `kind:<k>`, deduplicated `task:<t>`, and `tier:<S|F|M>`.
- **`short_doc` & `RL-11`:** `<purpose> <use_when> Cost: <static_bound|estimated (<estimator>)>. Refusals (FROB-REF-): <ascending comma-separated numbers>. Example: <examples[0]>`, capped at 800 characters and enforced at build time by `RL-11` (`description-too-long`).
- **`PROCESS_OPTIONS` & `common-property-shadowed`:** `PROCESS_OPTIONS = ["json", "session", "registries-root", "session-token-file", "no-daemon"]`. After `conformance_only` stripping, any row input property whose name or kebab-case CLI flag collides with a generated common property, a process option, or `--help` fails the build with `common-property-shadowed`.
- **Not-implemented rule:** Whether a registered verb or declared option answers is decided solely by handler/feature presence in the build, never by `first_milestone`; absent handlers/options answer one envelope `FROB-REF-724` (exit 5), never `FROB-REF-801` or `802`.

### Envelope (`frob.envelope/1`)

Every verb answers with exactly one envelope; a long job writes zero or more `frob.progress/1` lines (`{"done","job","schema","state","total","unit"}`) before it, and the envelope is always the last line. Serialization is canonical (sorted members, minimal escapes, exact numbers), so equal envelopes are equal bytes.

| Field | Rule |
|---|---|
| `schema`, `verb`, `ok`, `exit` | Always present. `exit` equals the process exit code on the CLI; `ok` is true exactly for exits 0, 2 and 8. |
| `result` | Present exactly for exits 0 and 2; its schema is the verb's output schema (`envelope_schema(entry)`). |
| `evidence` | Always present with `stack_receipt` (`sr:` form of `BUILT_UNDER`) and `stack_dev: true` exactly on a dev identity. Beside a result it also carries the serialized claim product: `class`, `tier`, `model_id`, `determinism` (printed as the class, `D0`..`D4`), `claims`, `reality`, and where they apply `seed` (decimal string), `weakest`, `conditions`. Built only from a `ClaimProduct`. |
| `bound` | Mutable names resolved to immutable identifiers; `fixtures` (array of `{param, reference, path, digest}`) after the Resolve step, on refusals of later stages too. |
| `refusal` | Exactly when `ok` is false: `code` (`FROB-REF-[1-9][0-9]{2,3}`, compared as a whole token), `message`, `pointer`, `observed`, `required`, `unit`, `affected_claims`, `retry`, ranked `repairs`, and `detail` only when set (an interim raise). |
| `job` | Exit 8 (required), job verbs, and a budget stop's acknowledgement: `id`, `state`, `progress {done, total, unit}` with `done <= total` and `total >= 1`, `eta_s {point, lo, hi}`, `poll_after_ms`, `last_committed`. |
| `cursor`, `frontier` | Paginated results only; `cursor` requires `frontier`. |
| `idempotent_replay` | `true` when the envelope is the stored answer to an earlier request with the same key. |
| `authorization` | Exporting verbs (required on their results): `execution_authorized`, `hardware_safety_signoff`, `sim_to_real_certified`, plus `fabrication_released` for a build packet; all constant `false`. |
| `cost`, `budget` | `cost {wall_ms, cpu_core_s, gpu_s}`; `budget` maps `<unit>_left` to non-negative amounts. `cost.wall_ms` is the only wall-clock field. |
| `warnings`, `next_actions` | Always present arrays: `{code, message}` notes that do not change `exit`; ranked `{command, why}`. |
| `delta` | After a run: what changed since the compared run (object; field names DESIGN). |

| Exit | Meaning | Refusal codes (N35-33 `[exit_rule]`, read from the registry) | Failure class |
|---|---|---|---|
| 0 | Completed, nothing to flag | | none |
| 2 | Completed with findings or flags | | none |
| 3 | Refused input or question | `1xx`-`5xx`, `8xx` | domain |
| 4 | Budget refused at admission or stopped; nothing partial published | `70x`, `74x`, `76x` | domain |
| 5 | Capability not implemented, not admitted, or outside the token's scopes | `72x`, `73x`, `79x`; 840 | domain |
| 6 | Backend or device unavailable | `6xx` | domain |
| 7 | Conflict: key reuse with different content, stale parent, lineage | 112, 803, 804, 809 | domain |
| 8 | Accepted and still running; the envelope carries a job handle | | none |
| 9 | Indeterminate: never retry blindly, recover by key; integrity faults | 810, `9xx` (990 `internal-fault`) | transport |

Exit 1 is not representable (`ExitCode` has the nine values above and no conversion from an integer); an unhandled abort is its only source.

### Dispatch Interface and `frob.rpc/1` (N32a-04)

Both surfaces (`frob-cli` and `surface/frob-mcp`) submit requests through one `dispatch::Dispatch` service (ADR-TETHER-03) with two back ends:

- **`InProcess`** (`#[cfg(feature = "handlers")]`): runs `read` and `mutate` verbs in-process; routes `run` verbs to an attached `DaemonClient` when available; on CPU-tier `run` without a daemon, executes in-process with `executor-in-process` and `no-job-record` warnings; on device-tier `run` without a daemon, refuses with `FROB-REF-601` (exit 6, `pointer: "daemon"`, `retry: "backoff"`, first repair naming `frobd`). Missing handlers refuse with `FROB-REF-724` (exit 5); handler panics become `FROB-REF-990` (exit 9).
- **`Socket`** (compiled under both `handlers` and `--no-default-features --features registry-only`): connects to a Unix domain socket verified to be mode `0600` and owned by the calling UID (zero `unsafe`), speaks `frob.rpc/1` canonical NDJSON frames (`request`, `cancel`, `stream`, `progress`, `envelope`, `error`, max 4 MiB per frame), and runs the same seven-step pipeline (1 Locate → 2 Validate with `forbidden_keys` checked before schema validation → 3 Authorize scopes before budget charge → 4 Resolve mutable names and `N34p3-01` fixtures → 5 Digest canonical BLAKE3 `frob.request/1` → 6 Execute → 7 Emit progress + one envelope).
- **Control-plane granularity lint (`dispatch::granularity`):** refuses any verb whose name/purpose/schema exposes per-step simulation stepping (`step`, `tick`, `advance_dt`, `reset_step`, `dt_step`, `step_size`) rather than a complete run/check.

## Invariants

- World draws depend on the run seed and address. Invocation keys and controller spellings are absent from the resolved manifest. The run, ordered episodes, scorecard, execution receipt and physical step count commit together. Reusing a key with different input fails with 803. A fresh key recomputes every draw and compares the persisted trajectory and verdict bytes on the same stack.
- The single-task scorecard counts requirement satisfaction independently of return. The stance task additionally integrates and meters a mirrored trajectory in each world. These synthetic results carry no authorization or physical qualification.

- **Zero `unsafe`, zero stdout/stderr printing in library code (L-7), zero `serde`, zero async runtime.**
- **Parity by construction (ADR-TETHER-01):** One build-time static table governs both CLI and MCP surfaces; no per-verb code belongs in surface crates.
- **Closed schema (`RL-13`):** Unknown top-level keys, entry fields, action members, wait members, or later-bead fields fail the build immediately rather than defaulting.
- **One-to-one MCP tool-name map (`RL-01`, `RL-02`):** Verb names contain no underscores, match segment grammar `^[a-z][a-z0-9]*(-[a-z0-9]+)*(\.[a-z][a-z0-9]*(-[a-z0-9]+)*)?$`, and map injectively (`.` and `-` → `_`) across all registered entries and the three base tools (`session_focus`, `job_wait`, `job_cancel`).
- **Task-cluster cap (`RL-04`):** Every verb belongs to at least one task cluster; no task cluster exceeds 7 non-base tools.
- **Conformance isolation (`RL-24`):** `feature = "conformance"` is a compile error in release builds; without it, `conformance_only` properties are removed from embedded `SCHEMAS` while `REGISTRY_DIGEST` remains invariant.
- **One envelope (INV-TETHER-02, N32a-03):** `serve` writes the handler's progress lines and then exactly one envelope; a panic, an error that maps to no code, or an envelope for another verb becomes `FROB-REF-990` (exit 9, `retry: never`, repairs: recover by key when the call carried one, then `frob doctor`); an unknown verb becomes `FROB-REF-801`.
- **Exit from the registry (N32a-03):** the exit of a refusal is the `exit` of its row in `registries/refusals.toml`; the envelope chooses no value and the reader refuses an envelope whose exit differs from the row.
- **Evidence only from a claim product (N32a-03):** no envelope entry point takes a class, tier, determinism or reality as text (compile-fail doctests in `envelope::evidence` and `envelope::exit`).
- **One third-party package (N37-31):** `cap-std` `=4.0.3`, linked by `handlers`, is named only in `src/jail/` and in its admission test `tests/admit_cap_std.rs`. `cargo xtask check-deps` enforces this and the admission record. [The decision](../../docs/adr/ADR-DEC-N37-31-cap-std-path-jail.md) states the fallback.
- **Registry-only boundary (ADR-TETHER-02):** `--no-default-features --features registry-only` links only `frob-core` (plus `frob-core`'s own layer-0 utilities `fs-blake3` and `fs-qty`), with zero `frob-fsim`, zero FrankenSim physics crates, and zero subsystem crates. Under `registry-only`, `dispatch::Socket` and `rpc` are exposed while `dispatch::InProcess` is absent.
- **Dispatch parity & pipeline order (ADR-TETHER-03, N32a-04):** Every step executes strictly in order 1→7; steps 1 and 2 charge zero budget; `forbidden_keys` are checked in document order at every depth before unknown-parameter validation; resolved `bound` names and fixture digests enter the `frob.request/1` digest and echo in the envelope; `InProcess` and `Socket` produce byte-identical envelopes after masking `cost.wall_ms`, `job.id`, and `job.eta_s`.
- **Socket security & transport isolation (N32a-04):** Unix domain sockets are bound mode `0600`, refused if mode bits outside `0600` or UID mismatch; oversized (`> 4 MiB`) and malformed `frob.rpc/1` frames return structured `FROB-REF-802` envelopes; mid-call client drops never wedge or terminate the server loop.

## Refusals

`FROB-REF-761` (exit 4, retry after change) precedes session reservation and
follows device fit. It names the exceeded memory, cores, devices, upper wall
time, scope or cumulative device-hours. The four ranked repairs are to shrink
the job, split it into bounded runs, request the named class and cite the
approved scope, or use the request's recorded fallback. A scratch approval
above the record reports `scratch_verdict: admitted` and starts nothing.

A run launched under `FROB_ENVELOPE_TOKEN` adopts its live declaration if
resources and remaining wall time fit. A contradictory citation raises 761 at
`/envelope_scope`. Drop the citation or use the launcher for the cited scope.
An expired, settled or unknown token warns and falls back to direct admission.
After a token, scope precedence is citation, verb-derived scope, then `adhoc`.
The `delta.compute` object contains the declaration, the run's own upper
estimate and the scope source. Only its owner writes `delta.envelope_meter`.
The M0 referee uses one CPU device, two cores, one GiB and an upper allowance
of 60 seconds plus 60 seconds per simulated second. `doctor` reports the
committed step counter and per-scope totals under `envelope_class.meter`.
`stack_lock.admitted_third_party` lists each third-party package that has an admission
record, with its version, the one module it is confined to and the record hash.

- Build-time failures only in N32a-02 (all `RL-01`..`RL-24` violations fail `build.rs` with non-zero exit naming the offending entry, lint ID, slug, and value).
- `VerbEntry::resolve_action` returns `FROB-REF-802` (exit 3) when passed an undeclared action name (including naming an unnamed default action, per NJL-01 action rule 1).
- `FROB-REF-990` is explicitly forbidden in any chapter `refusals` list (`RL-06` `internal-fault-not-listable`).
- Envelope (N32a-03): every refusal code carried in an envelope takes the exit of its registry row (`FROB-REF-802` → 3 today); `FROB-REF-816` when the reader finds authorization flags missing or not `false`; `FROB-REF-990` (exit 9) for a handler fault; `FROB-REF-801` (exit 3) for an unknown verb (the 990 envelope, exit 9, under a registry without 801's row).

## Determinism class

`D0` (Exact). `verbs_table.rs` and `REGISTRY_DIGEST` are pure functions of the sorted registry entries and canonicalized schema files with zero timestamps, zero host paths, and permutation invariance over entry order in `registries/verbs.toml`.

## Evidence class of outputs

`Tested`. The build script, lints, round-trip serialization, permutation invariance, and planted negative controls are verified by unit tests and `scripts/e2e/tether_registry.sh` (generation half of `GATE-TETHER-02`).

## Validity domain

- `registries/verbs.toml`: UTF-8 without BOM inside the strict `frob-core::registry::toml` subset (`<= 16 MiB`, depth `<= 64`).
- `purpose`: `1..=200` Unicode scalar characters.
- `wait` (required iff default kind or any action is `run`): `cli == "to-completion"`, `0 <= mcp_ms <= mcp_max_ms <= 30_000`.
- `schema_id`: `^frob(\.[a-z0-9-]+)+/[1-9][0-9]*$` with major matching `schema_version`.
- Build budget: `< 1 s` for 300 entries.

## Oracles

- Under `referee`, `analyze.symmetry` enumerates the signed channel actions of the planar velocity layouts and reapplies each proposed calibration or payload edit. `train.start --dry-run` validates those layouts and counts independent actor and critic parameters. The `frontier-equivariant` feature additionally admits `--tying equivariant`. Its widths count copies of the regular representation. `handlers::train::tests` and `scripts/e2e/learn_equivariant_net.sh` check the schemas, counts, excluded generator and identity-group refusal.

- The `handlers::control::tests` module exercises the registered input and output schemas, physical latch and strip trials, same-key replay, a second invocation, conflicting keys and unknown fixture controls against a fresh Chronicle store. `scripts/e2e/control_equivariance.sh` drives the CLI and parity negative controls.

- Known-answer name mappings (`design.check` → `design_check`, `telemetry.inspect-pixel` → `telemetry_inspect_pixel`, `robot-docs` → `robot_docs`) and base-tool set `{session_focus, job_wait, job_cancel}`.
- Planted negative controls for `RL-01`..`RL-24` (unit suite `cargo test -p frob-verbs registry` and `scripts/e2e/tether_registry.sh` via `FROB_VERBS_REGISTRY`).
- Byte-identical regeneration and entry-order permutation invariance (`D0`).
- Envelope (N32a-03, `cargo test -p frob-verbs envelope`): golden envelopes in `tests/golden/envelope/` (completed, completed with findings, refused, deferred, paginated, idempotent replay, export, internal fault, and the plan's `design.check` example) compared byte for byte and round-tripped; the eighteen Tether codes and 990 against a synthetic mirror of N32-REF (`exit_table_exact`); the `crates/frob-conformance/fixtures/tether/exit_table.toml` rows (KA-755, `exit_fixture_rows`); the property `one_envelope_always` (10⁴ random handler programs); negative controls `control_bare_error_unknown_verb`, `control_second_envelope_serve` (fail under the `nc-*` features) and `control_wrong_exit_row_*`; end to end `scripts/e2e/tether_envelope_exit.sh`.
- Dispatch (N32a-04, `cargo test -p frob-verbs dispatch` and `--test dispatch_conformance` under both default and `--no-default-features --features registry-only`): 7-step pipeline order, `forbidden_keys`, misspelt-parameter refusal, resolution echo + fixture digest entry into `frob.request/1`, zero budget charge on steps 1–2 + scope enforcement on step 3, `FROB-REF-724` unlinked handler, `FROB-REF-601` device-tier no-daemon, mode-`0600` + wrong-UID socket refusal, `frob.rpc/1` roundtrip/oversize/malformed frames, 100 random-offset mid-call client drops, `two_backends_equal` parity across the 11-verb synthetic fixture, control-plane granularity lint, negative controls (`negative_control_process_global_handler_diverges`, `negative_control_step_granular_verb_fails_lint`), and end-to-end `scripts/e2e/tether_dispatch.sh`.
- Derivation (NJL-01, `cargo test -p frob-verbs --test registry_schema` under default and `registry-only`): kind/variation property and refusal tables, `envelope_scope`, `sync_wait_ms` bounds, `on_cancel` enum, `idempotency_key` never in `required`, `int53` → `808`, `params` variations 7–9 with staging gate on 734/828, `FROB-REF-990` exclusion, multi-action schemas and cross-action pointer errors, annotations/tags/`short_doc`/`RL-11` 801-char control, `common-property-shadowed` (including post-strip `conformance_only`), `envelope_schema` delegation, `first_milestone` independence, `schemas/frob.verbs.entry.1.json` regeneration and validation, `prop_derivation_closed` (256 cases + action permutation invariance), planted mutant features (`nc-omit-805`, `nc-key-in-required`, `nc-append-990`), and `scripts/e2e/verbs_registry_schema.sh`.
- Unit-test conventions (`STD-TEST`): [docs/testing/CONVENTIONS.md](../../docs/testing/CONVENTIONS.md) governs test placement, registry-bound naming, the no-mocks rule, and determinism lanes.

## Known gaps

- The native flat-velocity training command handles architecture admission only. It never collects a transition or submits a job. The empirical observation check runs during physical collection in the native learner. The training job executor and other task and backend options require N23a-14.

- `registries/verbs.toml` begins schema-valid with zero `[[verb]]` rows at N32a-02; M0 operator verb entries (`doctor`, `capabilities`, `schema`, `robot-docs`) land in BD-022 and milestone verb rows in BD-137..BD-409.
- Derivation (NJL-01). Variation 9 adds `FROB-REF-734` and `FROB-REF-828` when their N37-REF rows enter the refusal registry. NJL-02 runs the CLI stages with the BD-022 binary. BD-023 owns MCP parity, and N32a-09 and BD-138 supply the M1 session admission needed by stage 7. The script exits 77 when the CLI binary is absent.
- Envelope (N32a-03): `112` (N14-REF) and `840` sit in N35-33's `conflict` and `capability` exception lists but are not yet rows of `registries/refusals.toml`, so the registry's lists hold only 803, 804, 809 and 810 and `Envelope::from_code` refuses 112 and 840 as unregistered until their rows land; the unit tests exercise both lists through the synthetic `MIRROR` registry. The `frob` binary and its argument parser (BD-022) do not exist, so `one_envelope_always` drives the output guard with random handler programs rather than random argument vectors, the flag-reordering metamorphic relation is not checked, and the e2e script records its CLI rows as not exercised. `GATE-TETHER-03` is not yet a row of `registries/gates.toml`. The schemas live in `crates/frob-verbs/schemas/` because `schemas/frob.*.json` is reserved for generated output.
- Dispatch (N32a-04): `DispatchCx` provides zero-dependency cancellation checkpoints until `asupersync::Cx` lands via `BD-008`/`N33c-35`; `FROB-REF-601` is supplied in `dispatch::fixture::synthetic_refusals` until `N21-REF` enters row `601` into `registries/refusals.toml`; the real `frobd` daemon binary lands in `N32a-14`.
- `RL-INT` (`integer-type`) lands in N32a-07; `xtask check-generated` verb-table rule (`N34p4-03` check) is wired in BD-022.
- `frob-core` unconditionally links layer-0 utilities `fs-blake3` and `fs-qty` from FrankenSim, so `cargo tree -p frob-verbs --no-default-features --features registry-only -e normal` carries those two non-physics utilities transitively through `frob-core` and zero physics or subsystem crates.
