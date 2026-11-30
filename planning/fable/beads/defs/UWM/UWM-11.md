---
key: "UWM-11"
title: "Register the Nexar bets, gates and kill gates at M0 by one dated amendment: BET-WM-01, BET-WSP-01, GATE-WM-01..03, GATE-WSP-01..03, KILL-WM-NATIVE, KILL-WSP-BRICK"
type: "task"
priority: 0
milestone: "M0"
labels: ["m0", "worldmodel", "frob-worldmodel", "wsp", "frob-weights", "nexar", "bet", "gate", "frob-conformance"]
parent: "WP-83"
deps: ["N00-28", "N40-01", "N40-03", "N40-10", "STD-E2E", "STD-TEST"]
needs: []
related: ["WP-82", "BET-WM-01", "BET-WSP-01", "UWM-01", "UWM-02", "UWM-03", "UWM-04", "UWM-05", "UWM-06", "UWM-07", "UWM-10", "UWSP-01", "UWSP-02", "UWSP-03", "UWSP-04", "VERBS-wm", "VERBS-weights", "NWM-REF", "NWSP-REF", "N38a-09"]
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

FACT: the gates are carried by beads at M0 to M6. `GATE-WM-01` is carried by `UWM-01`, `UWM-02`, `VERBS-wm` and
`NWM-REF` (all M0); `GATE-WSP-01` by `UWSP-01`, `UWSP-02`, `VERBS-weights` and `NWSP-REF` (all M0); `GATE-WSP-02` by
`UWSP-02` and `UWSP-03` (M0). Before this bead the registration sat inside the two decision beads, `BET-WM-01` (M6)
and `BET-WSP-01` (M3). `N40-03`'s rule is that a row, threshold or fallback enters only by a dated amendment made
before the measurement it governs (`amendment_precedes_measurement`). Registering at M3 or M6 would therefore either
block every M0 gate receipt until then, or put the amendment after receipts it governs. Neither is acceptable, so the
registration moves here, to M0, ahead of every carrier. The two decision beads keep their pre-registration rows in
`crates/frob-conformance/registry/pilots.toml`, which are frozen before their own arms run, and check that the rows
registered here are present and unamended.

This bead is the registration only. It measures nothing and decides nothing. It is a deliverable, not a process
artifact: the rows are data that `N00-28`'s verdict function, `N40-01`'s validator and the gate recorder read.

## Scope

In:
- Two `[[bet]]` rows in `crates/frob-conformance/registry/bets.toml` with the fields `N00-28` lists (id, name,
  statement, tier, falsifier clauses each with quantity, comparator, threshold, unit and source, arms, potency
  controls, fallback, deciding gates, kill gates, milestones, hypotheses, status, decision record). Content is taken
  from the decision beads as they stand when this bead runs: `BET-WM-01` (`tier = "Frontier"`, `milestones = ["M6"]`,
  `decision_record = "docs/adr/bet-wm-01-m6.md"`, arms A–D and the random-weight potency control, deciding gate
  `GATE-WM-02`, kill gate `KILL-WM-NATIVE`) and `BET-WSP-01` (`tier = "Frontier"`, `milestones = ["M3"]`,
  `decision_record = "docs/adr/bet-wsp-01-m3.md"`, clauses A–D, deciding gates `GATE-WSP-01`..`03`, kill gate
  `KILL-WSP-BRICK`). Potency controls are named by their `NC-` numbers from the controls registry once those exist;
  until then the field holds `to-register` and the decision bead fills it by a dated amendment before its first run.
- Six `[[gate]]` rows in `registries/gates.toml` under `N40-01`'s record (one claim each, every part `not-run`,
  each naming its measuring beads and its controls):
  - `GATE-WM-01` (`known-answer`, M0): the airlock, release-fact manifest, bounded readers, verb-cluster conformance and
    probe known answers; parts recorded from the receipts of `UWM-01`, `UWM-02`, `VERBS-wm` and `NWM-REF`.
  - `GATE-WM-02` (`design-comparison`): trust and control of the world-model controller; parts at M0 (`UWM-02`'s
    controlled probe report), M1 (`UWM-03`'s open-loop dream-vs-referee and causal-policy receipt), M2 (`UWM-04`), and
    M6 (`UWM-10`'s closed-loop rollout, read by `BET-WM-01`).
  - `GATE-WM-03` (`known-answer` for parity, `design-comparison` for transfer): native-port parity and reality
    transfer; parts at M2 (`UWM-05`'s layer parity), M5 (`UWM-06`'s reality band) and M6 (`UWM-07`).
  - `GATE-WSP-01` (`known-answer`, M0): store, reader, stride, ULP and projector hand cases of `UWSP-01` and
    `UWSP-02`; recorded from `UWSP-01`'s receipt.
  - `GATE-WSP-02` (`known-answer`, M0): the Reynolds-projection identities of `UWSP-02` and the analytical compilers
    and surgery benchmark of `UWSP-03`; recorded from `UWSP-03`'s receipt.
  - `GATE-WSP-03` (`design-comparison`): an M1 part recorded from `UWSP-04`'s interim gauntlet receipt and an M3 part
    recorded from `BET-WSP-01`'s receipt.
- Two kill rows, each entered by `N40-03`'s `[[amendment]]` with `field = "introduce"`, `old = ""`, `new` = one inline
  table `{ trigger, fallback, decided, mode, reads }` in that key order, and a `reason` naming its work package:
  - `KILL-WM-NATIVE`: trigger "native Track B p95 latency per input window > 2× the Track A reference (100.0 ms
    ceiling as registered) or a G2 layer-parity failure, after one optimization pass"; fallback "keep the Track A
    worker for the backbone; heads, X-ray and weight-space math stay native"; `decided = "M6"`; `mode = "exit"`;
    `reads = ["GATE-WM-03"]`; reason `WP-83`.
  - `KILL-WSP-BRICK`: trigger "> 2% blinded regression across >= 3 consecutive repair cycles"; fallback as written in
    `BET-WSP-01`; `decided = "M3"`; `mode = "exit"`; `reads = ["GATE-WSP-03"]`; reason `WP-82`.
- The amendment date precedes every receipt any of these rows governs; this bead closes before any carrier records a
  receipt.

Out: measuring or deciding any of them (the carriers and the two decision beads); the pilot pre-registration rows
(frozen by each decision bead before its own arms run, `N38a-09`); the decision ADRs; any change to the thirty-seven
existing bets or to other gates.

## Technical approach

1. Read `N00-28`'s bet-row schema, `N40-01`'s gate record and seven statuses, `N40-03`'s amendment record and
   `N40-10`'s folding rule (how rows from later subsections join the compiled tables), so the new rows use the exact
   field names and orderings those validators expect. Never invent a field.
2. Write the two bet rows, six gate rows and two `introduce` amendments in one commit, dated by the commit. Statements,
   thresholds and fallbacks are copied verbatim from `BET-WM-01`, `BET-WSP-01`, `UWM-05` and `BET-WSP-01`'s kill text
   at that commit, and the commit message cites those beads' content digests. Any later change to a threshold,
   trigger or fallback is a new dated amendment, never an edit (`N40-03`).
3. Append a dated `[[revision]]` block to `crates/frob-conformance/registry/gate_counts.toml` (the file's own rule for
   any change to the `registries/gates.toml` row set; its `[plan_inventory]` is not edited) and update any count
   `N40-10` folds, so the register's own completeness checks pass with the new rows.
4. Run `N00-28`'s `preregistered` and `gates_and_kill_gates_exist` checks, `N40-01`'s validator and `N40-03`'s
   ordering check; all must pass with every new part `not-run`.

## Acceptance criteria

- [ ] `bets.toml` (created by `N00-28`; FACT: the file does not exist yet) loads with `BET-WM-01` and `BET-WSP-01` in
      addition to `N00-28`'s thirty-seven; `N00-28`'s checks pass.
- [ ] `gates.toml` loads with the six gate rows under `N40-01`'s validator; every part is `not-run`; each row names
      its measuring beads and controls.
- [ ] `KILL-WM-NATIVE` and `KILL-WSP-BRICK` exist only through `introduce` amendments with the key order above; the
      ordering check passes; an amendment dated after a governed receipt is refused `amended-after-measurement`.
- [ ] No existing bet, gate or kill row changed (byte-identical outside the new rows, the appended revision block and the count fields).
- [ ] The e2e script below passes and logs every step.

## Test plan

Unit tests in `crates/frob-conformance/tests/` (names fixed):
- `nexar_bet_rows_load_and_preregister`: both bet rows parse, carry every `N00-28` field and pass `preregistered`.
- `nexar_gate_rows_validate_not_run`: the six gate rows pass `N40-01`'s validator; all parts `not-run`.
- `nexar_kill_rows_only_by_introduce`: each kill row resolves to exactly one `introduce` amendment with the key order
  `trigger, fallback, decided, mode, reads`.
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

- This bead is M0 because its rows must exist before M0 carriers record receipts; it has no M1+ dependency.
- The decision beads change after this bead runs only by dated amendment. If `BET-WM-01` moves earlier (with the
  owner's RGB decision `N19bp2-01`) or `BET-WSP-01` gains a second reading, the milestone fields change by amendment.
- `KILL-WM-NATIVE` is registered as decided at M6 to match `BET-WM-01`. Its reads come from `UWM-05` (M2), so the
  owner may move the decision to M2 by a dated amendment if an earlier answer on the native port is wanted.
- The register's counts (37 bets, 76 gates and 25 kill gates folded by `N40-10`) are FACT for the plan; FACT:
  `registries/gates.toml` holds 6 rows today and `bets.toml` does not exist, because rows arrive with their beads.
  This bead adds to whatever the register holds when it runs and updates every place the counts are asserted.

## References

`N00-28`, `N40-01`, `N40-03`, `N40-10`, `N38a-09`; `WP-83`, `WP-82`; `BET-WM-01`, `BET-WSP-01`; carriers `UWM-01`..`UWM-07`,
`UWM-10`, `UWSP-01`..`UWSP-04`, `VERBS-wm`, `VERBS-weights`, `NWM-REF`, `NWSP-REF`; `registries/gates.toml`,
`crates/frob-conformance/registry/bets.toml`, `crates/frob-conformance/registry/gate_counts.toml`.
