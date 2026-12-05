# `frob-mission` Contract

`frob-mission` is layer 5 (rank 8, tier Frontier `[F]` with Solid `[S]` core fragments, cap 8,000 lines per `CRATE_MAP`) of the FrankenRobotics core workspace.

## Purpose

Answer quantified mission queries over *families* of robot designs, world uncertainties, observation interfaces, and controller policies rather than scoring one design at a time.

Worked illustration: ask for the least expensive modular carrier that moves a fragile box from a rack, across a wet strip, onto a counter. Four quantifier and observation choices alter the answer: (1) whether the controller observes a surface label; (2) whether its policy may remember earlier slip; (3) whether payload mass is weighed before transit; and (4) whether a per-body policy may be trained or tuned. `frob-mission` partitions the admissible design family into an inner certified set $I$, an outer set $O$ outside which no design works ($I \subseteq F \subseteq O$), and unresolved cells $O \setminus I$ with competing explanations and the cheapest next measurement or edit.

Per `ADR-AUGUR-05` (`OPEN-AUGUR-6`) and `ADR-AUGUR-04` (propose anywhere, check on CPU in exact or outward-rounded arithmetic), `frob-mission` proposes plain `frob_core::proof` objects only and never links `frob-cert`, `frob-lemma`, `frob-verbs`, `frob-conformance`, or `fsci-*`.

## Inputs

- Typed `.fmission` queries admitted through `frob-spec` (grammar, quantifier prefix, comparator, world support, observation contract, policy class, horizon, success and hard-loss predicates).
- Plain synthesis `Candidate` carriers from `frob-core` (`design`, `lane`, `label`, `nominal`, `sensitivities`) with no embedded `Verdict` or `ProofRef`.
- Execution, wall, CPU, GPU, referee, and checker budgets.

## Outputs

- Mission `Answer` partitions $(I, O, O \setminus I)$ together with plain `frob-core::proof` witness/refutation objects.
- Per-cell evidence class: `Certified` when backed by a checked certificate, `Tested` for replayed trajectories, `Estimated` for empirical coverage; `ClaimProduct` guarantees answer class equals the weakest cell class.
- Every exported answer, witness, and bundle carries the canonical `authorization` object with `execution_authorized`, `hardware_safety_signoff`, and `sim_to_real_certified` all set to `false`.

## Invariants

- `INV-AUGUR-01`: $I \subseteq F \subseteq O$ holds under the declared model; every inner cell carries an inclusion proof for the query's exact quantifier prefix, and every cell outside $O$ carries an exclusion proof.
- `INV-AUGUR-02`: inner, excluded, and unresolved cells partition the admissible domain with disjoint interiors and explicit boundary ownership.
- `INV-AUGUR-03`: `MissionId` changes whenever a quantifier, comparator, world support, persistence declaration, observation timing, policy class, or horizon changes.
- `INV-AUGUR-04`: answers are monotone in computational work; a cell leaves $I$ or re-enters $O$ only through a logged withdrawal naming its counterexample.
- `INV-AUGUR-05`: the evidence class of an answer is the weakest class among its cells, and no operation raises an evidence class.
- `INV-AUGUR-06`: no solver failure, numerical failure, timeout, or exhausted search is recorded as an exclusion.
- `INV-AUGUR-07`: a policy is never indexed by a quantity absent from the observation contract at the decision instant.
- `INV-AUGUR-08`: a `.frobcert` family payload is self-contained and shares zero checker source or dependencies with `frob-mission`.
- `INV-AUGUR-09`: every exported answer, witness, and bundle carries the canonical `authorization` object with all three authorization flags fixed to `false`.
- `INV-AUGUR-10`: search and scheduling heuristics alter execution order and cost only, never any cell verdict.
- `INV-AUGUR-11`: `Candidate` carries no verdict and no proof reference; only `frob_mission::rules` assigns a `Verdict` and requires `ProofRef`s.

## Refusals

- `FROB-REF-802` (exit 3, `after-change`): invalid mission query argument, malformed quantifier prefix, or violated frontier feature gate boundary; mission family `8xx` codes attach at verb admission boundaries.

## Determinism class

- `D0` (Exact) for the Solid static, rational-certificate, finite-game, schema-admission, and exact witness reconstruction paths; bundle bytes are a deterministic function of canonical answer objects.

## Evidence class of outputs

- `Estimated` at the crate default skeleton boundary; lifted strictly through checked `frob-cert` certificates (`Certified`) or replayed witness trajectories (`Tested`), with answer evidence class equal to the weakest cell class (`INV-AUGUR-05`).

## Validity domain

- Static linear and conic families, quasi-static families, finite observation games, and low-dimensional smooth cells within declared tolerances. Contact-rich full-order cells remain unresolved ($O \setminus I$) with `Tested` replay trajectories attached rather than false exclusions (`INV-AUGUR-06`).

## Oracles

- Out-of-process robust linear programming, finite scenario trees, and quantifier elimination oracles validated independently through `frob-cert` against std-only rational/interval arithmetic.

## Known gaps

- `crates/frob-mission` is the N25a-01 module skeleton establishing layer-5 dependency boundaries and feature gates (`L-12`). Individual mechanisms arrive in `BD-126` (`admit`), `BD-128` (`kernel`/`rules`), `N25a-02..13` (`lower`/`answer`/`refute`/`cost`/`chance`/`revalidate`/`exact`), `N25a-31`, `N25c-41`, and `N25c-44`.
- Per `COMPREHENSIVE_PLAN` §34.3 rule `L-12` and closed `N34-08`, non-default `[F]`/`[M]` features carry `frontier-`/`moonshot-` prefixes (`frontier-transport-relation`, `moonshot-shape-atlas`) corresponding to `VERBS-mission` options `--relation compute` (`transport-relation`) and `--atlas` (`shape-atlas`).
- Integrated agent optimization loop over mission probes remains `HYPOTHESIS` until its qualification gate.
