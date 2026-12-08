---
key: "UWM-11"
title: "Register the Nexar bets, gates and kill gates at M0 by one dated amendment: BET-WM-01, BET-WSP-01, GATE-WM-01..03, GATE-WSP-01..03, KILL-WM-NATIVE, KILL-WSP-BRICK"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "worldmodel", "frob-worldmodel", "wsp", "frob-weights", "nexar", "bet", "gate", "frob-conformance"]
parent: "WP-83"
deps: ["N00-28", "N40-01", "N40-03", "N40-10", "BD-025", "STD-E2E", "STD-TEST"]
needs: []
related: ["WP-82", "BET-WM-01", "BET-WSP-01", "UWM-01", "UWM-02", "UWM-03", "UWM-04", "UWM-05", "UWM-06", "UWM-07", "UWM-10", "UWM-12", "UWSP-01", "UWSP-02", "UWSP-03", "UWSP-04", "VERBS-wm", "VERBS-weights", "NWM-REF", "NWSP-REF", "N38a-07", "N38a-09"]
gates: []
plan_refs: ["§0.8", "§38.2", "§40"]
---
## Background

The world-model work package (`WP-83`) and the weight-space work package (`WP-82`) name two bets (`BET-WM-01`,
`BET-WSP-01`), six gates (`GATE-WM-01`..`GATE-WM-03`, `GATE-WSP-01`..`GATE-WSP-03`) and two kill gates
(`KILL-WM-NATIVE`, `KILL-WSP-BRICK`). FACT: none of them has a row today. `registries/gates.toml` (`N40-01`'s
record) has no row for any of the eight, and `N00-28`'s bet register lists thirty-seven bets, neither of these two.
The verdict function `N00-28` builds turns gate records into a bet verdict; with no rows it has nothing to read, and a
receipt cannot be recorded against a gate that does not exist.

FACT: the gates have parts due from M0 to M6, and the first are M0 parts: `GATE-WM-01`'s (recorded from `UWM-02`'s
tier run over the rows of `UWM-01`, `UWM-02`, `VERBS-wm` and `NWM-REF`), `GATE-WSP-01`'s (from `UWSP-02`'s) and
`GATE-WSP-02`'s (from `UWSP-03`'s). `N40-03`'s rule is that a row, threshold or fallback enters only by a dated
amendment made before the measurement it governs (`amendment_precedes_measurement`), so the rows are registered here,
at M0, before the first of those receipts. The two decision beads, `BET-WM-01` (M6) and `BET-WSP-01` (M3), keep their
pre-registration rows in `crates/frob-conformance/registry/pilots.toml`, frozen before their own arms run, and check
that the rows registered here are present and unamended.

This bead is the registration only. It measures nothing and decides nothing. It is a deliverable, not a process
artifact: the rows are data that `N00-28`'s verdict function, `N40-01`'s validator and the gate recorder read.

## Scope

In:
- Two `[[bet]]` rows in `crates/frob-conformance/registry/bets.toml` with the fields `N00-28` lists (`id`, `name`,
  `statement`, `tier`, `falsifier` clauses each with `quantity`, `comparator`, `threshold`, `unit` and `source`, `arms`,
  `potency_controls`, `fallback`, `no_kill_consequence = ""` (both bets have a kill gate), `deciding_gates`,
  `kill_gates`, `milestones`, `hypotheses`, `status`, `decision_record`). Content is taken
  from the decision beads as they stand when this bead runs: `BET-WM-01` (`tier = "Frontier"`, `milestones = ["M6"]`,
  `decision_record = "docs/adr/bet-wm-01-m6.md"`, arms A–D, the baseline-alone reference and the random-weight potency control, deciding gate
  `GATE-WM-02`, kill gate `KILL-WM-NATIVE`) and `BET-WSP-01` (`tier = "Frontier"`, `milestones = ["M3"]`,
  `decision_record = "docs/adr/bet-wsp-01-m3.md"`, clauses A–D, deciding gates `GATE-WSP-01`..`03`, kill gate
  `KILL-WSP-BRICK`). Potency controls are named by their `NC-` numbers from the controls registry once those exist;
  until then the field holds `to-register` and the decision bead fills it by a dated amendment before its first run.
- Six `[[gate]]` rows in `registries/gates.toml` in `N40-01`'s record, field for field: `kind = "convergence"`, one
  `claim` of the seven (rule 3), `claim_id`, `section` (the owner subsection; DESIGN: the plan has no subsection for
  the Nexar work, so each row names the one whose chapter owns the mechanism its first part measures), `consumers =
  []`, `threshold` (the brief; the full criterion is the recorder bead's), `milestone` (its first part's),
  `recurring = false`, `needs = "simulator"`, `blocks_exit = true`, `tier`, `controls`, and one `[[gate.part]]` per
  milestone, every part `not-run`. Each part's `scope` states the rows it covers and its one recorder: the bead whose
  script runs `e2e_tier <target> <gate> --mutations` and whose tier-run receipt the part is recorded from with
  `record_gate`, by a session that did not implement the mechanism (conventions 9 and 18). Every recorder lists this
  bead in its deps. `controls` holds the NC numbers of the gate's registered controls, each `due` at its part
  (`N38b-04` step 1): this bead registers `GATE-WM-01`'s M0 control (below), and every other control is registered by
  its part's recorder before that part runs.
  - `GATE-WM-01`: `known-answer`; section `33.3`; threshold "the known-answer rows of the airlock, release-fact
    manifest, bounded readers, verb cluster and refusal rows (M0), of the controller (M1) and of the decode, fusion
    and repair loop (M2) recover their stated answers"; tier `["G1:host"]`. Parts: M0, recorder `UWM-02` (the rows of
    `UWM-01`, `UWM-02`, `VERBS-wm` and `NWM-REF`); M1, recorder `UWM-03` (its own rows); M2, recorder `UWM-04` (its
    own rows); each through `e2e_tier g1_known_answers GATE-WM-01 --mutations` in its own script.
  - `GATE-WM-02`: `design-comparison`; section `22.7`; threshold "`BET-WM-01`'s clauses A to D as registered, on the
    arms' closed-loop rollouts"; tier `["G1:host"]`. One part: M6, recorder `UWM-10` (its `gate-wm-02` stage, `e2e_tier g1_known_answers
    GATE-WM-02 --mutations`, run on the trained arms inside `BET-WM-01`'s script), read by `BET-WM-01`.
  - `GATE-WM-03`: `parity`; section `23.8`; threshold "every tapped layer and head of Track B within `UWM-05`'s
    tolerance of the Track A oracle, and Track B p95 latency per input window at most 2× Track A p95 on the same host
    and window"; tier `["G2:host"]`. One part: M2, recorder `UWM-05` (its parity-and-latency stage, `e2e_tier
    g2_parity GATE-WM-03 --mutations`). The latency clause is measured in the parity part, whose claim the row takes
    (rule 3). An M6 part would exist only for a native-port claim: `UWM-07`'s claim is cloth transfer, and `UWM-06`'s
    reality band is `GATE-GROUND-01`'s.
  - `GATE-WSP-01`: `known-answer`; section `23.8`; threshold "the store, reader, stride, ULP and projector hand cases
    of `UWSP-01` and `UWSP-02` recover their stated answers"; tier `["G1:host"]`. One part: M0, recorder `UWSP-02`
    (`e2e_tier g1_known_answers GATE-WSP-01 --mutations`).
  - `GATE-WSP-02`: `known-answer`; section `23.8`; threshold "the symmetry identities of `UWSP-02` and the analytical
    compilers and surgery benchmark of `UWSP-03` recover their stated answers"; tier `["G1:host"]`. One part: M0,
    recorder `UWSP-03` (its tier stage, `e2e_tier g1_known_answers GATE-WSP-02 --mutations`).
  - `GATE-WSP-03`: `design-comparison`; section `24.13`; threshold "the anti-bricking gauntlet promotes no planted
    bricking patch (M1), and `BET-WSP-01`'s clauses A to D hold as registered (M3)"; tier `["G1:host"]`. Parts: M1,
    recorder `UWSP-04`; M3, recorder `BET-WSP-01`; each through `e2e_tier g1_known_answers GATE-WSP-03 --mutations`.
- One `[[control]]` record for `GATE-WM-01`'s M0 part in `crates/frob-conformance/registry/controls.toml`, in
  `BD-025`'s form: `id` the next free NC number (append-only, never chosen by hand), `seed = ""`, `gate =
  ["GATE-WM-01"]`, `kind = "mutation"`, `target` the member-name check of `UWM-01`'s bounded `.npz` reader, `defect`
  "the member-name check is skipped, so a member named `../x.npy` is read", `expect` "the `.npz` traversal row of
  GATE-WM-01 fails: the member is accepted where `FROB-REF-513` is required", `feature = "nc-<nnnn>"` after its own
  number (convention 17), `due = "M0"`. `UWM-02` writes the plant, a `cfg(feature = "nc-<nnnn>")` branch in that
  reader, and its tier run catches it (`--features gauntlet-mutations,frob-worldmodel/nc-<nnnn>`, never a release
  build).
- Two kill rows. Each is a `[[gate]]` row of `kind = "kill"` with `section` (its owner subsection), `consumers = []`,
  `trigger`, `fallback`, `decided`, `mode`, `reads` and `decision = { outcome = "", adr = "", date = "", session =
  "", receipts = [] }`, and no measurement field (`N40-01`). Each enters by `N40-03`'s `[[amendment]]` with `field =
  "introduce"`, `old = ""`, `new` = one inline table `{ trigger, fallback, decided, mode, reads }` in that key order,
  and a `reason` naming its work package:
  - `KILL-WM-NATIVE` (section `23.8`): trigger "Track B p95 latency per input window > 2× Track A p95 on the same host
    and window, or a G2 layer-parity failure, after one optimization pass"; fallback "keep the Track A worker for the
    backbone; heads, X-ray and weight-space math stay native"; `decided = "M6"`; `mode = "exit"`; `reads =
    ["GATE-WM-03"]` (its M2 part); reason `WP-83`.
  - `KILL-WSP-BRICK` (section `24.13`): trigger "null-space-projected WSP patches cause > 2.0% regression on blinded
    held-out qualification across >= 3 consecutive repair cycles, a repair cycle being one targeted mode's pass
    through `BET-WSP-01`'s step 4, ending with its `eval.qualify` reading (not `N40-03`'s 'one repair cycle', which is
    one re-measurement of a failed gate measurement)"; fallback as written in `BET-WSP-01`; `decided = "M3"`; `mode =
    "exit"`; `reads = ["GATE-WSP-03"]`; reason `WP-82`.
- The amendment date precedes every receipt any of these rows governs; this bead closes before any recorder records a
  receipt.

Out: measuring or deciding any of them (the carriers and the two decision beads); the pilot pre-registration rows
(frozen by each decision bead before its own arms run, `N38a-09`); the decision ADRs; any change to the thirty-seven
existing bets or to other gates.

## Technical approach

1. Read `N00-28`'s bet-row schema, `N40-01`'s gate record and seven statuses, `N40-03`'s amendment record and
   `N40-10`'s folding rule (how rows from later subsections join the compiled tables), so the new rows use the exact
   field names and orderings those validators expect. Never invent a field.
2. Write the two bet rows, six gate rows, the control record and two `introduce` amendments in one commit, dated by
   the commit. Statements, thresholds and fallbacks are copied verbatim from `BET-WM-01` and `BET-WSP-01` at that
   commit, the two kill triggers are the texts in Scope, and the commit message cites those beads' content digests.
   Any later change to a threshold, trigger or fallback is a new dated amendment, never an edit (`N40-03`).
3. Append a dated `[[revision]]` block to `crates/frob-conformance/registry/gate_counts.toml` (the file's own rule for
   any change to the `registries/gates.toml` row set; its `[plan_inventory]` is not edited) and update any count
   `N40-10` folds, so the register's own completeness checks pass with the new rows.
4. Run `N00-28`'s `gates_and_kill_gates_exist` check and the clauses of `preregistered` due at M0 (every falsifier
   clause numeric and with a source; an arm or a potency control; the fallback in the kill ledger; the record's digest
   and date), `N40-01`'s validator and `N40-03`'s ordering check; all must pass with every new part `not-run`. The
   remaining clause of `preregistered`, the six parts of `N38a-07`'s method experiment for each deciding gate of claim
   `design-comparison`, is due before that gate's first part is measured, because `N38a-07`'s register is M1:
   `GATE-WSP-03` before `UWSP-04`'s M1 part, `GATE-WM-02` before `UWM-10`'s M6 part. Each decision bead runs
   `preregistered` in full before its own arms.

## Acceptance criteria

- [ ] `bets.toml` (created by `N00-28`; FACT: the file does not exist yet) loads with `BET-WM-01` and `BET-WSP-01` in
      addition to `N00-28`'s thirty-seven; `thirty_seven_bets` still counts the plan's rows `BET-01` to `BET-37`, and
      `N00-28`'s checks due at M0 pass.
- [ ] `gates.toml` loads with the six gate rows under `N40-01`'s validator; every part is `not-run`; each row has
      exactly one claim and a numeric `section`, each part names its one recorder, and `GATE-WM-01` lists its M0
      control.
- [ ] The `GATE-WM-01` M0 control record loads under `BD-025`'s rules with its gate, kind, feature and `due`.
- [ ] `KILL-WM-NATIVE` and `KILL-WSP-BRICK` exist only through `introduce` amendments with the key order above; the
      ordering check passes; an amendment dated after a governed receipt is refused `amended-after-measurement`.
- [ ] No existing bet, gate or kill row changed (byte-identical outside the new rows, the appended revision block and the count fields).
- [ ] The e2e script below passes and logs every step.

## Test plan

Unit tests in `crates/frob-conformance/tests/` (names fixed):
- `nexar_bet_rows_load_and_preregister`: both bet rows parse, carry every `N00-28` field and pass the clauses of
  `preregistered` due at M0.
- `nexar_gate_rows_validate_not_run`: the six gate rows pass `N40-01`'s validator; all parts `not-run`; each row has
  one claim and a `section` matching `^\d+(\.\d+)*$`; each part names one recorder.
- `nexar_kill_rows_only_by_introduce`: each kill row resolves to exactly one `introduce` amendment with the key order
  `trigger, fallback, decided, mode, reads`, and carries no measurement field.
- `nexar_amendment_after_receipt_refused` (negative control): a planted receipt dated before the amendment makes the
  ordering check fail with `amended-after-measurement`.
- `nexar_registration_touches_nothing_else` (negative control): a planted edit to an existing gate row fails the
  byte-identity check.

E2E: `scripts/e2e/nexar_register_bets_gates.sh` (header: `bead=UWM-11 milestone=M0 labels=bet,gate seed=1
needs=cpu plants=late-amendment,edited-existing-row`; sources `scripts/e2e/lib.sh` of `STD-E2E`). Steps, each one
NDJSON line with step name, input digests, command, exit code and outcome: `load-bets`, `load-gates`,
`check-preregistered`, `check-gates-exist`, `check-amendment-order`, `plant-late-amendment` (expects refusal),
`plant-edited-row` (expects failure), `counts`. Exit 0 only when every expectation holds.

## Considerations

- This bead is M0 because its rows must exist before M0 recorders record receipts; it has no M1+ dependency.
- The decision beads change after this bead runs only by dated amendment. If `BET-WM-01` moves earlier (with the
  owner's RGB decision `N19bp2-01`) or `BET-WSP-01` gains a second reading, the milestone fields change by amendment.
- `KILL-WM-NATIVE` is registered as decided at M6 to match `BET-WM-01`. Its reads come from `UWM-05` (M2), so the
  owner may move the decision to M2 by a dated amendment if an earlier answer on the native port is wanted.
- The register's counts (37 bets, 76 gates and 25 kill gates folded by `N40-10`) are FACT for the plan; FACT:
  `registries/gates.toml` holds 6 rows today and `bets.toml` does not exist, because rows arrive with their beads.
  This bead adds to whatever the register holds when it runs and updates every place the counts are asserted;
  `N00-28`'s `thirty_seven_bets` counts the plan's rows `BET-01` to `BET-37`, so the two rows added here leave it
  passing.

## References

`N00-28`, `N40-01`, `N40-03`, `N40-10`, `N38a-07`, `N38a-09`, `BD-025`, `N38b-04`; `WP-83`, `WP-82`; `BET-WM-01`,
`BET-WSP-01`; recorders `UWM-02`, `UWM-03`, `UWM-04`, `UWM-05`, `UWM-10`, `UWSP-02`, `UWSP-03`, `UWSP-04`, `BET-WSP-01`;
rows of `UWM-01`, `VERBS-wm`, `NWM-REF`, `UWSP-01`; `registries/gates.toml`,
`crates/frob-conformance/registry/bets.toml`, `crates/frob-conformance/registry/controls.toml`,
`crates/frob-conformance/registry/gate_counts.toml`.
