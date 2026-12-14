# Milestone Exit Record Template (`docs/delivery/exits/M<n>/EXIT.md`)

Shared fresh-context exit-review record skeleton (`N40-05` §4, `N10a-01` §8 D-2 vocabulary review and obligation summary).

## 1. Session and commit provenance

- Milestone: `M<n>`
- Candidate commit: `<git sha>`
- Fresh-context reviewer session: `<session id>` (must not appear as `implemented_by` on any due row or author of any milestone bead)
- Gate report digest: `blake3:<64-hex>`
- Reality line (`GATE-GROUND-01`): `reality: no-claim` (or dataset record from M1 onward)

## 2. Exit observable and receipts

- Milestone exit observable (`registries/milestones.toml`): `<exit_observable>`
- Demonstration receipts: `<manifest -> receipt path and blake3>`

## 3. Gate dispositions

Allowed dispositions per due part: `accepted-pass`, `accepted-kill: <fallback>`, `recorded-fail: blocks`, `no-claim`, `not-run: <variant and reason>`, or `rejected: <reason>`.

| Gate | Part milestone | Receipt / receipt set | Disposition | Notes |
|---|---|---|---|---|
| `GATE-...` | `M<n>` | `receipts/gates/<blake3>.json` | `<disposition>` | — |

## 4. Kill decisions and variants in force

- Kill decisions decided at this exit: `<KILL-... -> ADR-..., fallback, renamed capability, re-read dependents>`
- Variants currently in force: `<none or active fallback variants>`

## 5. Foundations (`firewall` attached check)

Copy the `Foundations` section from `firewall(M<n>)` (`N40-07`) and list every blocking finding.

## 6. Risk review (`risk-review` attached check)

Copy the `risk-review` section (`N41-01`, `docs/delivery/exits/M<n>/risk-review.json`); every fired signal must record a kill decision, scope/mechanism ADR, or written non-applicability rationale.

## 7. Open questions and defaults (`owner-calendar` attached check)

Copy the `owner-calendar` section (`N40-35`, `N41-03`); list every due question, answer or fail-closed default ADR, and any capability removed.

## 8. Active Moonshot `[M]` items (`moonshot-cap` attached check)

Copy the `moonshot-cap` section (`N10a-02`, `NAB-21`, `N41-09`); active count MUST be `<= 4`.

## 9. D-2 Obligation Summary and Vocabulary Review (`N10a-01`)

### D-2 Obligation Summary

Recorded from `cargo test -p frob-conformance --test g0_doctrine -- d2 --nocapture` on the candidate commit:

- Construction register path: `crates/frob-conformance/registry/constructions.toml`
- Construction register content hash: `blake3:<64-hex>`
- Constructions total: `40` (`C-01`..`C-40`)
- Active (all 4 obligations discharged): `<count>`
- Pending (before first gate milestone under grace rule): `<count>`
- Parked / rejected / retired (with ADR): `<count>`
- Failing (missing obligation or unmeasured payoff past `payoff.by`): `<count>` (must be `0` to exit)

### D-2 Vocabulary Review

At every milestone exit, the fresh-context reviewer samples public identifiers and document headings of layer-1 crates and answers one question per sample:

> **Vocabulary review question:** "is a theorem of the named theory used here?"

Any identifier or heading that borrows a term from a richer mathematical theory without using a theorem of that theory MUST be renamed to state what the mechanism computes (e.g., a least-squares pose graph is called a least-squares pose graph).

| Sampled crate / doc | Public identifier or heading | Is a theorem of the named theory used here? | Action / rename bead |
|---|---|---|---|
| `<crate or doc path>` | `<identifier or heading>` | `yes (<theorem>)` / `no` | `keep` / `rename (<bead>)` |

## 10. Attached checks and warnings

- Attached checks run (`scripts/exit/checks.toml`): `<ordered check ids>`
- Warnings (non-blocking): `<list or none>`

## 11. Stop-or-re-plan rule reading

- Milestone `stop_rule` (`registries/milestones.toml`): `<verbatim stop_rule>`
- Reading: `no trigger met` or `triggered -> <ADR id>`

## 12. Beads opened during review and verdict

- Beads opened during review: `<none or bead ids>`
- Verdict: `exited` or `not exited: <blocking list>`
