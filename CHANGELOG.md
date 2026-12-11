# Changelog

**Historical snapshot of the planning phase.** For current implementation status, see the
[README](README.md#honest-status). At the end of the window below, no code had been committed. This history covers
three plan editions, the multi-model research rounds that produced or reviewed them, and the
plan v1.0 that replaced one of them, written between 18:01 EST on 2026-11-21 and the first hour of 2026-11-22.

Scope window: project inception (the owner prompt recorded at 2026-11-21 18:01 EST) through the README revision
committed at 00:35 EST on 2026-11-22 ([`c44bc7f`](https://github.com/Dicklesworthstone/franken_robotics/commit/c44bc7fd48377ec5167d73df696389f10af1a338)),
plus the changelog update that followed it.

**Evidence and method.** There are no git tags and no GitHub Releases. An issue tracker was opened at 22:13
and emptied at 22:48 (section 9); none of the beads that the plans seed has been created in it. Git history begins at the import commit, so the
timeline below was reconstructed from:

1. filesystem modification times of every plan and planning artifact (EST, read with `stat`);
2. explicit citations and header fields inside the files (which plan a round targets, which reports a plan cites);
3. the files' own tallies, recounted where they are machine-readable (`MOR_CLAIMS.jsonl`).

A modification time is the *last* write, not the creation time: several files were rewritten in place, which
also resets their birth time. Where a statement rests on inference rather than a timestamp or a citation, it
says so. Links in a section point at the commit that captured its subject, so they keep showing the files as they
were. The record is still being written: several agents work in one checkout, revise files in place and commit under
the same git identity, so anything written after 00:35 on 2026-11-22 is outside this history.

## Unreleased

**Current scope.** The owner confirmed that FrankenRobotics is in planning only. The experimental implementation and its task records have been archived locally. Section 9 describes the earlier snapshot.

State at the snapshot, and work visibly in flight:

- **Plan v1.0 is assembled** ([section 6](#6-plan-v10-from-integration-charter-to-assembly)) and sits at the base path
  since 00:24 EST on 2026-11-22. It is 36,990 lines and 47 chapters with Appendices A to O, built from committed parts by
  a script. A third completeness audit ran before it. The 66 subsections that the audits inserted have had no independent
  review, which Appendix K.5 says. v0.2 is kept as `planning/fable/blend/PLAN_v0.2_BACKUP.md`.
- **Revision 2 is decided and not yet applied.** An owner ruling recorded at 00:32 EST ([`9608075`](https://github.com/Dicklesworthstone/franken_robotics/commit/9608075fb1de073493c69232c7cd9e2a2deec6ad)) says siblings are changed in their own
  repositories, one Rust toolchain covers the build, and the MCP server is built in the core graph. The plan text has not
  been changed for it.
- **The first working slice is withdrawn** ([section 9](#9-first-working-slice-opened-and-withdrawn)). None of its code was
  published.
- **The Astra and Neon tracks have been quiet since 22:07 and 21:51.** Astra was rewritten at 21:26, 21:43 and 22:07
  ([section 4](#4-astra-edition-inverse-mission-design-and-a-sealed-tenfold-test)) and Neon at 21:51
  ([section 3](#3-neon-v20-campaign-time-quotienting-and-a-51-crate-foundry)). Appendix K integrates both as of those revisions.
- **The contested round-2 verdicts are adjudicated.** All 16 contested rows of the 24 change and four change state
  ([section 5](#5-round-2-fable-an-isolated-review-of-base-v02)). The register now prints 32 rows, and §0.8 of plan v1.0 prints the same ones.
- **A website is being written** by another agent in an untracked `web/` directory. It is not part of this history.
- **Next steps**: apply Revision 2 to the plan, get the inserted subsections reviewed, fold the gates of §40.8 and §40.9
  into the register, place the 66 subsections in the bead graph, then external review rounds and conversion to beads
  (§0.7, §45). Building needs an explicit change of scope from the owner (`AGENTS.md`).

---

## Version Timeline

There are no tagged versions. The spine is the sequence of plan editions and research rounds, with the commits
that captured them. Times are EST on 2026-11-21 unless marked 11-22, after midnight.

| Version | Kind | Date | Summary |
|---------|------|------|---------|
| Neon v1.0 | Plan edition (not preserved) | before 17:46 | 1,726 lines (cited by round 1). Target of the round-1 audit, duel and Brenner session |
| Astra study | Research bundle | from about 18:00 | Astra's own reasoning audit, 3 × 3 idea duel and native GPU pilots. The run ID in its archive converts to 18:00:34 EST (inference) |
| Round 1 | Research round | 18:01 – 19:08 | Modes of reasoning, three-model dueling idea wizards and a Brenner session on Neon v1, run as one NTM swarm |
| [Base plan v0.2](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md) | Plan edition | last written 18:36 | "First complete draft plus one internal three-reviewer round". 3,666 lines |
| Round 2 ("fable") | Research round | 18:44 – 20:52 | Reasoning audit, Brenner slate with evidence packs and cross-family challenges, idea duel, graveyard and artifact passes, all on base v0.2 |
| [Astra edition](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__ASTRA.md) | Plan edition | 19:24, rewritten 19:37, 21:26, 21:43 and 22:07 | Inverse mission design and a sealed 10× acceptance test. The link shows the 3,222-line text; the 3,531-line text is at [`47e8e89`](https://github.com/Dicklesworthstone/franken_robotics/blob/47e8e89188ee87a13e0e58cfbfe378ec6da66d9c/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__ASTRA.md) |
| [Neon v2.0](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md) | Plan edition | 19:24, rewritten 19:50, 20:08 and 21:51 | "10× Breakthrough Synthesis & Multi-Pass Adversarial Audit Fold-In", superseding Neon v1.0. The link shows the 1,452-line text; later texts are at [`d18b5a1`](https://github.com/Dicklesworthstone/franken_robotics/blob/d18b5a1f083fa76a4c035a26840ad2b0177a44f7/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md) (1,654 lines) and [`1f5703d`](https://github.com/Dicklesworthstone/franken_robotics/blob/1f5703d861eb042580e22cb45b9ee60558711597/COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS__NEON.md) (1,694 lines) |
| [Import snapshot](https://github.com/Dicklesworthstone/franken_robotics/tree/7041f51df6303c26be72ff0b67f83027ee6ab520) | Git commit (no tag, no release) | about 19:55 | First commit: all three editions, `planning/`, the reproduction bundle, LICENSE and `.gitignore` |
| [README](https://github.com/Dicklesworthstone/franken_robotics/tree/cb8d3e27badc32a30cec80c0a616fd7c0d110cd7) | Git commit (no tag, no release) | about 19:55 | Honest status, the three editions compared, the planned design |
| [Changelog](https://github.com/Dicklesworthstone/franken_robotics/tree/acb809ce4ab3c437c0d0b2b9f99caea64071ed8b) | Git commit (no tag, no release) | 19:57 | First version of this file |
| [Neon v2.0, 20:08 text](https://github.com/Dicklesworthstone/franken_robotics/tree/d18b5a1f083fa76a4c035a26840ad2b0177a44f7) | Git commit (no tag, no release) | about 21:20 | Neon's 20:08 rewrite, the round-1 record synced to it, and its consistency verifier |
| [Round 2 complete](https://github.com/Dicklesworthstone/franken_robotics/tree/e88398a5caef7b539712d41b97e792809decdb09) | Git commit (no tag, no release) | about 21:20 | Audited claims, 24 verdicts, two challenges, handback, duel report and reactions |
| [v1.0 drafts](https://github.com/Dicklesworthstone/franken_robotics/tree/3996e58d7d7f6238661caf05043f939080decc4e) | Git commit (no tag, no release) | 21:20 | Charter, digests, idea catalog and Phase 1 parts P00 to P12, as written before reconciliation |
| [v1.0 parts reconciled](https://github.com/Dicklesworthstone/franken_robotics/tree/db95b163d47cc23d98dfd1017ea2d4c26e04e796) | Git commit (no tag, no release) | 21:25 | Eight parts edited, Phase 2 brief, inventories, refusal registry |
| [Astra bundle](https://github.com/Dicklesworthstone/franken_robotics/tree/a635b911505c555b02494b232a9d76985db152f7) and [Astra rewrite](https://github.com/Dicklesworthstone/franken_robotics/tree/5afef55e5a9404d945441142c27df71c1f55cae0) | Git commits (no tag, no release) | 21:26 – 21:27 | 161-file bundle; 3,317-line edition, with matching README corrections |
| [README revision](https://github.com/Dicklesworthstone/franken_robotics/tree/5c86ec1b4f9b74f4279682568155f39b4cd127ae) | Git commit (no tag, no release) | 21:28 | Audited claims corrected; see [section 8](#8-documentation-corrections) |
| [Astra rewrite](https://github.com/Dicklesworthstone/franken_robotics/tree/4d99e2a23f6bdd1d92f4f1497000e9245178343f) | Git commit (no tag, no release) | 21:44 | 3,424-line edition, 170-file bundle, README corrections |
| [Neon rewrite](https://github.com/Dicklesworthstone/franken_robotics/tree/1f5703d861eb042580e22cb45b9ee60558711597) | Git commit (no tag, no release) | 21:55 | 1,694-line edition, rewritten verifier, round-1 record synced |
| [v1.0 reviews and Phase 2 start](https://github.com/Dicklesworthstone/franken_robotics/tree/ff5e524900b2ca6f1a9853336d1650c73f17cc5b) | Git commits (no tag, no release) | 21:56 – 21:57 | Math review (26 findings), coherence review (44), partial Appendices F to J |
| [README update](https://github.com/Dicklesworthstone/franken_robotics/tree/361ad6c022a85a46b0be6238b1915222130e09be) | Git commits (no tag, no release) | 21:57 – 21:58 | New counts, both reviews, conflicting thresholds |
| [v1.0 Phase 2 drafts](https://github.com/Dicklesworthstone/franken_robotics/tree/ec917bbc4799b1ca5630837431ed127a25666644) | Git commits (no tag, no release) | 22:02 – 22:05 | §39 to §47, Appendices F to J and L, completeness audit |
| [README corrections](https://github.com/Dicklesworthstone/franken_robotics/tree/6c8e158b4cadf6a47e2de9c98b250d0d531ba40a) | Git commits (no tag, no release) | 22:03 – 22:05 | Review wording corrected, gate register and Phase 2 parts added |
| [Changelog](https://github.com/Dicklesworthstone/franken_robotics/tree/3233f547c8029c16824b5fec43693ffb1440f3fb) | Git commit (no tag, no release) | 22:06 | Extended to 22:05 |
| [Astra rewrite](https://github.com/Dicklesworthstone/franken_robotics/tree/47e8e89188ee87a13e0e58cfbfe378ec6da66d9c) | Git commit (no tag, no release) | 22:07 | 3,531-line edition, 179-file bundle, README corrections |
| [Round-1 sync and the rest of Phase 2](https://github.com/Dicklesworthstone/franken_robotics/tree/c25cb6279ed4a9d0c524ce4453733705e0aa877d) | Git commits (no tag, no release) | 22:17 | Round-1 records synced to Neon; §38, Appendices A to E, M and N |
| [README update and tracker](https://github.com/Dicklesworthstone/franken_robotics/tree/8a271010ee383f94f5c86f2a6a60d79fecaf8fe9) | Git commits (no tag, no release) | 22:19 | Phase 2 counts, verifier results; `.beads/` with three issues |
| [Challenge adjudication](https://github.com/Dicklesworthstone/franken_robotics/tree/b12bab9179b25d0dfe40790258db16b2c5802411) and [README](https://github.com/Dicklesworthstone/franken_robotics/tree/303ba6f0d886fd784b2efcc91b36c1d9c7bdf462) | Git commits (no tag, no release) | 22:20 – 22:21 | 27 rulings on the round-2 verdicts and the question of record |
| [Changelog](https://github.com/Dicklesworthstone/franken_robotics/tree/57f26e68720a2cd324758e98bbfae531495def57) | Git commit (no tag, no release) | 22:21 | Extended to 22:21 |
| [Planning-only scope](https://github.com/Dicklesworthstone/franken_robotics/tree/1be3755552a560971055d3ac277ec05781000efe) | Git commit (no tag, no release) | 22:48 | `AGENTS.md`; the prototype is archived locally and the tracker emptied |
| [Register revision](https://github.com/Dicklesworthstone/franken_robotics/tree/e0e85b88a5c28b1f6ce1aa08ef96cf4425c16e8c) | Git commit (no tag, no release) | 23:28 | The verdict register and handback as revised by the adjudication (written 23:19 – 23:20) |
| [v1.0 second audit](https://github.com/Dicklesworthstone/franken_robotics/tree/3de9c61ebee52801612905a433e69e119e72acc6) and [second reconciliation](https://github.com/Dicklesworthstone/franken_robotics/tree/632b7596df4046792fed1d65b99f6867555ec91c) | Git commits (no tag, no release) | 23:28 | 48 inserted subsections; both reviews, both audits and the adjudication applied to 19 part files |
| [README](https://github.com/Dicklesworthstone/franken_robotics/tree/380ee37d27073e4f2cd928412f340684e3934909) | Git commit (no tag, no release) | 23:30 | Draft counts, the 32-row register, what is still open |
| [Changelog](https://github.com/Dicklesworthstone/franken_robotics/tree/e792e29d4be9208ca1797eb87ac32822c517ddaf) | Git commit (no tag, no release) | 23:32 | Extended to 23:30 |
| [Third completeness audit](https://github.com/Dicklesworthstone/franken_robotics/tree/05779072988600276c6e8a782e55d77ab100b82c) and [its corrections and insertions](https://github.com/Dicklesworthstone/franken_robotics/tree/2f3ff733368199e69a1cd1b388c02754e4cd6b86) | Git commits (no tag, no release) | 11-22 00:24 | GAPFILL_3, Appendix K, the lead's provenance record, 34 corrections and 18 inserted subsections (written 00:11 to 00:15) |
| [**Plan v1.0**](https://github.com/Dicklesworthstone/franken_robotics/tree/3bdff66a54111836120fa6eae9efcf7ad7953fa1) | Git commit (no tag, no release) | 11-22 00:24 | Assembled at 00:17: 36,990 lines at the base path, v0.2 kept as a backup, assembly and checking scripts |
| [Revision 2](https://github.com/Dicklesworthstone/franken_robotics/tree/9608075fb1de073493c69232c7cd9e2a2deec6ad) and [README](https://github.com/Dicklesworthstone/franken_robotics/tree/c44bc7fd48377ec5167d73df696389f10af1a338) | Git commits (no tag, no release) | 11-22 00:35 | The owner's ruling on siblings, toolchain and MCP, recorded; the README rewritten for v1.0 |

**Three parallel tracks, not a version chain.** No plan cites another plan. Neon's "supersedes v1.0" refers
to Neon's own earlier draft, not to base v0.2. The only cross-track awareness in the record is round 2's case
file (evidence row E017), which notes that the Neon and Astra editions exist and declines to treat them as
evidence. The v1.0 charter ends that separation: it absorbs all three. Do not infer who wrote an edition from its
name: "Neon" is also the name of one of the duel's models (Gemini 4 Neon), and nothing in the files states authorship.

---

## 1) Base plan v0.2: one mathematical instrument

The base plan defines FrankenRobotics as "a robot proving ground and a robot design studio built as one
mathematical instrument". It is the most complete edition at the level of crates, verbs, gates and the first
working session, and it is the only one round 2 reviews.

### Delivered capability

- Evidence labels (FACT, DESIGN, HYPOTHESIS, TARGET, OPEN), ambition tags ([S], [F], [M]) and an eight-part
  definition of "implemented" (§0.1–§0.2).
- Six claims that are never averaged together: Proof, Known answer, Parity, Fidelity, Reality, Performance (§6).
- Fifteen mathematical constructions, C-01 to C-15, each with a type, a verb, a test and a payoff (§8), and
  a proof-class system (`Proved`, `Certified`, `Tested`, `Estimated`) with theorem cards T-01 to T-14 (§10).
- Seventeen named subsystems (Marrow through Tether, plus Lemma, Gauntlet and Airlock) mapped to 28 `frob-*`
  crates plus `xtask`, with layering rules and a 361 kLoC cap (§11–§26).
- Three tiers (`referee`, `batch-cpu`, `gpu-cuda`/`gpu-metal`), a trust ladder from `provisional` to
  `established`, and replay of a GPU world on the CPU from its address (§14, §23).
- A verb registry generating the `frob` CLI and the MCP tools, with a fixed JSON envelope and exit codes
  (§24, Appendix J).
- Throughput targets with a mandatory disclosure block (§28), 12 bets, 10 admission gates, about 50
  convergence gates and 9 kill gates with written fallbacks (§2, §31).
- Milestones M0–M6, 33 work packages, 125 seed beads and a first implementation session (§34–§37).

### Closed workstreams

- Study of six sibling projects' plans (FrankenSim and its companions, FrankenTextiles, FrankenMining,
  FrankenThreeD, FrankenLean, FrankenSymPy), seven code audits of siblings, and a public research pass (§0.6,
  Appendix H).
- Idea-wizard pass: 30 ideas → best 5 → next 10 (Appendix B).
- One internal round by three fresh-context reviewers (robotics-physics and GPU, mathematics, plan audit). Its
  findings are said to be in Appendix K, which is **absent** from the file.

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) imports the plan as last written at 18:36:46.

---

## 2) Round 1: reasoning audit, three-model duel and Brenner session on Neon v1

From 18:01 to 19:08 one NTM swarm reviewed Neon v1 with three model lanes: CC (Claude Opus 5.5), COD (OpenAI
GPT-6.2-Sol, run as Codex) and AGY (Gemini 4 Neon). Its findings fed Neon v2.0 and nothing else.

### Delivered capability

- **Modes-of-reasoning audit.** A neutral case file with evidence rows and six pivotal questions; two raw
  passes (mathematics and synthesis; worlds, silicon and studio); an independent audit by the COD lane.
  Result: 16 claims, **9 partially supported, 6 hypothesis, 1 rejected, 0 verified**. Rejected: C007, which
  treated a log-posynomial (log-sum-exp) as a linear integer problem. Refuted: AGY's claimed contact-matrix
  conditioning bound (κ ≤ 100), with a counterexample at κ = 4,801.
- **Dueling idea wizards.** "90+ raw ideas → 39 formal proposals … 78 independent adversarial scores", two
  steelmen and six cross-slate blind spots (BS-1 to BS-3 from COD, B1 to B3 from CC). Top mean: CC-01
  MorphoJIT, 904.5. Top safety idea: COD's `.fenergy` boundary energy budget, mean 825.0. Mutually killed:
  AGY's FP16 Delassus factorization, mean 332.0. Reviewer means were COD 690, CC 549 and AGY 861; the report
  treats AGY as over-generous and ranks on COD and CC. CC's reactions conceded 22 of about 25 COD catches.
- **Brenner session.** A question of record with three paradoxes (algebra vs speed, the heterogeneous-morphology
  GPU wall, verification vs contact), eight killed hypotheses († K-01 to † K-08, among them full-room 3D
  lattice-Boltzmann at 63.7 TB of VRAM and clairvoyant ∀w ∃u safety filters), crux-first exclusion tests
  XT-P1 to XT-P3 plus GATE-RIVAL-AUDIT, and a disagreement register (resolved DR-01 to DR-11, open OC-01 to
  OC-05).

### Closed workstreams

- [Reasoning case file](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/mor/MOR_CASE.md), [claims](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/mor/MOR_CLAIMS.jsonl) and [report](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/mor/MODES_OF_REASONING_REPORT_AND_ANALYSIS_OF_PROJECT.md) (18:03–18:36).
- [Dueling wizards report](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/duel/DUELING_WIZARDS_REPORT.md) (19:08) with its idea slates, six score files and [CC's reactions](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/duel/WIZARD_REACTIONS_CC.md). Only CC wrote a reactions file.
- [Brenner question of record](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/brenner/intake/question_of_record.md), [synthesis artifact](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/brenner/deliverables/ARTIFACT.md) (18:58) and [disagreement register](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/brenner/distillations/disagreement_register.md) (19:08).

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) imports every round-1 artifact, including the raw and audit passes under `planning/mor/.mor/`.

---

## 3) Neon v2.0: campaign-time quotienting and a 51-crate foundry

Neon v2.0 folds round 1 into its v1 draft. It reframes the project as changing "the unit of computation,
proof, world interaction, and verification", from one frozen robot per training run to a whole design
campaign.

### Delivered capability

- Five claim axes and a non-promotable `ClaimProduct<VerifiedFormal, EvaluatedDesign>`; exports hard-wire
  `execution_authorized`, `hardware_safety_signoff` and `sim_to_real_certified` to `false` (§0.4).
- Twelve bounded contexts, 51 crates (50 of them `forbid(unsafe_code)`) and five binaries: `frob`, `frobd`,
  `frob-mcp`, `frob-tui`, `frob-verify` (§0.5, §22).
- New file formats from the duel: `.fmodule`, `.fquot`, `.fclear`, `.fenergy`, `.ftube`, `.fskill`, `.fmcw`,
  `.fbuild`, `.frobcert`, alongside `.fbot` and `.ftask` (§22.4).
- Sixteen bets, sixteen North-Star scenarios, oracles KA-01 to KA-14, 37 gates, 21 kill gates and a 100-bead
  dependency graph to M6 (§3, §5, §25–§29; 97 beads in the text captured by the import commit).
- A last rewrite at 20:08 (1,452 → 1,654 lines): killed hypotheses renumbered to K-01 to K-13 (adding K-09 to K-13,
  among them "`fln-anvil` egraph, norm_num and simp exist", "GPU RL on `DenseTensor`" and "Metal 64-bit atomics"), a
  sixth pass in Appendix E.2 (a three-auditor sweep of math, live code and grammars), and three early evidence rows
  in the round-1 case file marked superseded.
- A further rewrite at 21:51 (1,654 → 1,694 lines), folding in a second three-auditor sweep: Appendix E.2 now lists
  seven passes, and `frob-mcp` plans 46 tools (was 42). It lists fixes to the test that an α-theory root is real,
  the `.ftube` erosion, the return-map adjoint (now nonsingular), the motor convention (power-invariant, absolute
  kelvin), the SE(3) Cayley map (explicit matrix form) and an episode-level probability bound. The round-1 case,
  report, duel report and disagreement register were synced to it.
- [`planning/verify_plan_math.py`](https://github.com/Dicklesworthstone/franken_robotics/blob/1f5703d861eb042580e22cb45b9ee60558711597/planning/verify_plan_math.py): a standard-library checker, largely rewritten at 21:50, of Neon's 16 numerical cards, crate table and layering, bead graph,
  cross-references, 46 MCP tools and worked examples (with a recursive-descent parser). Run for this update, it reports
  zero errors on 1,694 lines; it did so on the 1,654-line text as well, and again after the 22:13 sync of the round-1 records ([`9b00e13`](https://github.com/Dicklesworthstone/franken_robotics/commit/9b00e133143e6115e13d640e1b6843149ee9a384)), which changes no line of Neon itself.

### Closed workstreams

- Round 1 (section 2 above), cited from Neon's header and Appendices A, B and E.

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) imports Neon as rewritten at 19:50:43.
- [`d18b5a1`](https://github.com/Dicklesworthstone/franken_robotics/commit/d18b5a1f083fa76a4c035a26840ad2b0177a44f7) the 20:08 text; [`1f5703d`](https://github.com/Dicklesworthstone/franken_robotics/commit/1f5703d861eb042580e22cb45b9ee60558711597) the 21:51 text and verifier.

**Caveats for readers of Neon.** The audit passes listed in its Appendix E.2 have no artifacts in `planning/`. Its
headline "delete 90%–99% of futile simulations" is stronger than its own pass bars (XT-P1 passes at 5× and 10×,
that is 80% and 90%). The quotient count it cites (735,471 → 24,546) reproduces, but on a constructed fixture rather
than a design campaign. The 512-topology figure is unmeasured. `verify_plan_math.py` hard-codes an absolute `ROOT`
path, so it runs unmodified only on the author's machine.

Two earlier caveats in this file are withdrawn because the text changed. At the import commit, the thermal card
(33.5 s from C_th = 79 J/K, G_th = 0.85 W/K) did not follow from its inputs; the current card (C_th = 140 J/K, G_th =
0.4545 W/K) does, and recomputing it gives 33.49 s. And the `.fenergy` figures are now printed as 50.5 ms nominal and
45.5 ms with an additional 0.10 J reserve, both of which `verify_plan_math.py` recomputes.

---

## 4) Astra edition: inverse mission design and a sealed tenfold test

Astra asks for the set of designs that can do a job, with checkable exclusions and the cheapest deciding
experiment. It defines success as 10× less elapsed time to an independently accepted engineering answer,
measured against the strongest composed rivals on sealed missions.

### Delivered capability

- Users, product boundaries and a release vocabulary of design, world, task and study (§1). Proposed
  `fr-robot-*` packages and a `frobot` CLI and MCP service with six inverse queries (`mission.synthesize`,
  `mission.refute`, `mission.distinguish`, `world.separate`, `skill.transport`, `result.revalidate`) (§3,
  §10, §18).
- Analytic results: the three-tick docking boundary (sensor-error tolerance 1/8 → 5/16; 561 of 561 cells match
  an independent LP comparator; a third gain of 33/32 reverses all 34,590 feasible labels per grid), the
  narrowest stance (3/14 m half-width), and a promotion rule that cannot declare a tie below 86 pairs
  (§13.2, §18.7, §18.10).
- Measured results: a docking-facet screen on the M5 Ultra and both RTX 4090s in which exact host integer
  arithmetic was fastest end to end on both machines (§11.6), and a pusher pilot whose speed gate failed at
  1.345× warm and 1.088× cold (§19.4).
- Probes of sibling code: three errors in FrankenSim's PPO update (clipping for negative advantages, stale critic
  values, attention carried across episode resets) and a planar-drive case that loses translation (§5.1, §9.3). The
  21:26 rewrite adds a joint-sampling defect: signs of two nominally independent Gaussian actions agreed in about
  66.55% of draws, where independence predicts 50%.
- The same rewrite qualifies several claims with small counterexamples: a friction sweep that is not monotone (success
  at 0.500, timeout at 0.525, success at 0.550, with other outcomes under finer steps), a score crossing that is not
  population attainment (0.78548 chance over 50 looks at a true 0.89), a bootstrap lower bound that can be false, and
  accepted-decision rate as a separate measure from restricted time. It also corrects the pusher accounting: the 575.7 µs
  is a residual after subtracting a solve-only median, so the 1.46× ceiling is conditional on it.
- A third rewrite at 21:43 binds design guarantees to assumptions: the stance result needs a freely adjustable force
  allocation (a globally affine controller needs half-width 1/2 m, 7/3 times as much), a G1 model that drops four
  welded links loses 1.377 kg, encoder samples can alias, pairwise sensor independence does not support a seven-read
  guarantee (55/64 = 85.94%, against 3807/4096 under joint independence), and two univariate polynomial cases that the
  pinned owner cannot certify soundly. A native check of binary32 variance merging ran on the M5 Ultra and both RTX
  4090s: subtracting raw second moments returned zero, the centred merge returned the exact value.
- A fourth rewrite at 22:07 adds a sampled servo on three GPUs: with the controller, period and plant fixed, exact
  held-input dynamics meet a terminal tolerance from 64 of 64 starting states, one kick–drift step per tick from 1, and
  two half steps from 15 (§9.1). It sharpens the docking result to continuous gains (about 2.41624 cm is the smallest
  guaranteed tolerance at exact rest), prices a message in bits (2, 3 or 5 for three labels when clean, with one known
  erasure, or with one unknown flip), and adds cases for coupled transmissions, swept collision bounds, instanced ray
  distances, impact-window accelerometers, load-cell cuts, trigger delay against mount offset, energy tanks and Pareto
  coverage. The servo counts, the two spectral radii, the tolerance and the code lengths were recomputed for this
  update and agree.
- Work packages W01–W43, milestones M0–M8, risks, and a sealed acceptance design with four strata and
  one-sided 95% lower bounds (§15–§19).

### Closed workstreams

- Astra's own reasoning audit (seven independently audited claims, five verified in scope), a 3 × 3 duel with
  18 external scores (top mean: compositional subsystem contracts, 665 of 1000; "No candidate reached 700 from
  both outside reviewers"), and follow-up checks (§20.4–§20.5).
- [`planning/astra-10x-reproduction.zip`](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/astra-10x-reproduction.zip): 155 entries at 19:36:48, with a new `followups/` folder. It was rebuilt at 21:25:48 with 161 entries ([`a635b91`](https://github.com/Dicklesworthstone/franken_robotics/commit/a635b911505c555b02494b232a9d76985db152f7)): contact work, policy sampling, studio contracts, benchmark and friction-refinement checks, and the 150-condition friction table. All 160 checksums in its manifest match. At 21:40 it became 170 files (nine added, none removed), and all 169 manifest checksums match at [`4d99e2a`](https://github.com/Dicklesworthstone/franken_robotics/commit/4d99e2a23f6bdd1d92f4f1497000e9245178343f). At 22:07 it became 179 files (nine added, none removed, 178 checksums). On that version both verifiers were run for this update, in the recorded environment (CPython 3.15.0, NumPy 2.5.4, SciPy 1.18.1, Z3 4.15.4): `python3 -B verify.py --all` exits 0, and `python3 -B verify_negative.py` rejects all 31 planted faults. They replay on the CPU and compare the GPU results with their bundled receipts; nothing was re-run on a GPU.

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) imports the edition as rewritten at 19:37:52 and the matching bundle.
- [`a635b91`](https://github.com/Dicklesworthstone/franken_robotics/commit/a635b911505c555b02494b232a9d76985db152f7) rebuilds the bundle; [`5afef55`](https://github.com/Dicklesworthstone/franken_robotics/commit/5afef55e5a9404d945441142c27df71c1f55cae0) rewrites the edition to cite it.
- [`4d99e2a`](https://github.com/Dicklesworthstone/franken_robotics/commit/4d99e2a23f6bdd1d92f4f1497000e9245178343f) the 21:43 edition, its bundle and README corrections; [`47e8e89`](https://github.com/Dicklesworthstone/franken_robotics/commit/47e8e89188ee87a13e0e58cfbfe378ec6da66d9c) the 22:07 edition, its bundle and README corrections.

---

## 5) Round 2 ("fable"): an isolated review of base v0.2

Round 2 reviews the base plan and is deliberately isolated from the other tracks: its study prompt says "Do
NOT read anything under planning/duel/, planning/mor/, planning/brenner/, or the files ending in __NEON.md or
__ASTRA.md". Its research finished at 20:52, its challenges were adjudicated at 22:19 and its register was revised at 23:19. The findings are folded into the v1.0 Phase 1 drafts (section 6), and base v0.2
itself was not edited.

### Delivered capability

- **Reasoning audit passes** (18:53–19:01). P01: policy training is about 93% of wall-clock, so a faster
  simulator alone "is capped below 8× on training and at 2–5× on a whole iteration". P02: "of the sixteen
  capabilities, none is cleanly out of reach for the incumbent set as a whole". P03: three transferable
  structures from other domains. P04: one scene per world is impossible (8,192 × 75 MB = 614 GB); reject
  half-precision factorization. P05: a backcast pre-mortem proposing a rank-fidelity gate.
- **Claim audit** (20:46–20:49). 94 claims, 76 audited by two auditors who wrote none of them: 31 verified, 39
  partially supported, 2 hypothesis, 2 rejected, 2 non-material. 18 were not audited (17 pending and one earlier
  non-material). Rejected: "no incumbent combines mixed topologies, determinism and articulated contact" (C021;
  Newton's SolverSteel documents all three) and "de-scope the Lean capsules" (C084). Recommended posture:
  EXPERIMENT_FIRST.
- **Brenner slate, evidence and verdicts.** Hypotheses H-01 to H-24, 23 evidence packs (19:15–19:23; H-18 has none)
  and a [verdict register](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/brenner/deliverables/VERDICT_REGISTER.md) (20:31): 18 narrowed, 4 refuted (H-04 supercompiled kernels, H-09 incremental evaluation, H-15 half precision, H-16 living multiphysics), 1 deferred (H-12) and 1 active (H-19, "a thin layer over an incumbent").
- **Cross-family challenges** (20:39:55 and 20:39:57). Codex contests 13 verdicts and Gemini 12; 16 of 24 are contested
  by at least one and 9 by both. Both contest the question of record. They propose new hypotheses and reuse the IDs
  H-25 and H-26 between them.
- **Adjudication** (22:19): a [ruling](https://github.com/Dicklesworthstone/franken_robotics/blob/b12bab9179b25d0dfe40790258db16b2c5802411/planning/fable/brenner/deliverables/CHALLENGE_ADJUDICATION.md) on 25 contests and on both contests of Q-001, by a reviewer who took no part in
  the packs or the challenges but is of the same model family as the packs. 11 upheld, 16 partly upheld, none rejected
  whole; ten specific claims are rejected. H-04 splits (recursion-only specialization stays refuted; a
  structure-exploiting solve, H-04b, becomes active), H-09 and H-22 become split, and H-18 becomes active. Five
  challenger hypotheses are admitted untested as H-25 to H-29.
- **Register and handback revised** (23:19–23:20): the [register](https://github.com/Dicklesworthstone/franken_robotics/blob/e0e85b88a5c28b1f6ce1aa08ef96cf4425c16e8c/planning/fable/brenner/deliverables/VERDICT_REGISTER.md) prints 32 rows, the 24 hypotheses with H-04, H-12 and
  H-22 as two rows each, and H-25 to H-29. Recounted here: 16 narrowed, 4 refuted (H-04 for recursion-only
  specialization, H-09 for exact reuse, H-15, H-16), 1 deferred (H-12) and 11 active. H-09 is printed as refuted for exact
  reuse where the adjudication called it split; the warm-start half is H-21's. H-05, which nobody contested, has one
  figure recomputed (1% to 63% of a 410 s training run).
- **Q-001 is now "open and unmeasured".** The register's 3 to 10× is withdrawn as an answer. Against per-design training,
  paper arithmetic gives about 3 to 3.5× on quadrupeds and about 15× on humanoids under an unmeasured condition; against
  a composed incumbent the expected ratio on fixed-topology CUDA missions is near one.
- **Idea duel.** Three slates of 30 ideas winnowed to 5 (19:09–19:20), three cross-scoring files (19:47–19:50),
  reactions (20:31–20:38) and a [report](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/duel/DUELING_WIZARDS_REPORT.md) (20:52). Seven consensus winners, all from the Claude slate, led by the design-decision benchmark (858), paired multilevel estimation (853) and ragged cohorts (831). 13 killed on score, 26 contested. The compiler is the same model family as one duellist, which the report says.
- **Graveyard harvest** (19:25): thirteen hotspots and three top cards (memoize everything downstream of
  `ModelId`; slot-level episode dispatch in `frobd`; paired multi-fidelity estimates with exact importance
  weights). "No gain here is measured."
- **Artifact compilation** (19:29): eleven decision cores, eight method families, and two recommendation
  contracts for the trust ladder. The top expected value (25.0) goes to a promote/reject e-process pair.

### Closed workstreams

- [Round-2 case file](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/fable/mor/MOR_CASE.md), [hypothesis slate](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/fable/brenner/hypothesis_slate.md), [graveyard harvest](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/fable/graveyard/GRAVEYARD_HARVEST.md) and [artifact compilation](https://github.com/Dicklesworthstone/franken_robotics/blob/7041f51df6303c26be72ff0b67f83027ee6ab520/planning/fable/artifact/ARTIFACT_COMPILATION.md).
- [Reasoning report](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/mor/MODES_OF_REASONING_REPORT_AND_ANALYSIS_OF_PROJECT.md), [handback](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/brenner/deliverables/HANDBACK.md) and challenges from [Codex](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/brenner/debates/CHALLENGE_COD.md) and [Gemini](https://github.com/Dicklesworthstone/franken_robotics/blob/e88398a5caef7b539712d41b97e792809decdb09/planning/fable/brenner/debates/CHALLENGE_AGY.md).
- The cross-family contests, by the adjudication (22:19). 19 questions remain open, each with the test that settles it.

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) captures round 2 mid-flight, at about 19:55.
- [`e88398a`](https://github.com/Dicklesworthstone/franken_robotics/commit/e88398a5caef7b539712d41b97e792809decdb09) captures it complete, before the adjudication.
- [`b12bab9`](https://github.com/Dicklesworthstone/franken_robotics/commit/b12bab9179b25d0dfe40790258db16b2c5802411) The adjudication; [`e0e85b8`](https://github.com/Dicklesworthstone/franken_robotics/commit/e0e85b88a5c28b1f6ce1aa08ef96cf4425c16e8c) the revised register and handback.

---

## 6) Plan v1.0: from integration charter to assembly

Plan v1.0 replaces base v0.2 at its path. It was written under `planning/fable/blend/`, assembled at 00:17 EST on
2026-11-22 and committed at 00:24. Its charter sets the outline, the names and 16 binding decisions (G1 to G16), and states a "maximalist" brief: absorb
every mechanism from the three editions and both rounds, with a falsifier and a kill gate, and write narrowed or
refuted ones as the evidence leaves them.

### Delivered capability

- **Inputs compiled** (19:59–20:33): digests of [Astra](https://github.com/Dicklesworthstone/franken_robotics/blob/3996e58d7d7f6238661caf05043f939080decc4e/planning/fable/blend/ASTRA_DIGEST.md) and [Neon](https://github.com/Dicklesworthstone/franken_robotics/blob/3996e58d7d7f6238661caf05043f939080decc4e/planning/fable/blend/NEON_DIGEST.md), a [catalog](https://github.com/Dicklesworthstone/franken_robotics/blob/3996e58d7d7f6238661caf05043f939080decc4e/planning/fable/blend/IDEA_CATALOG.md) of 112 distinct ideas merged from about 225, and the [charter](https://github.com/Dicklesworthstone/franken_robotics/blob/3996e58d7d7f6238661caf05043f939080decc4e/planning/fable/blend/INTEGRATION_CHARTER.md).
- **Phase 1 drafts** (finished 21:14): 13 part files P00 to P12, about 331,600 words, §0 to §37 of 47. They set 43
  crates with a 561 kLoC cap, 37 bets, 43 goals, 24 North-Star scenarios and 40 constructions, and restate the
  performance targets as ratios to an incumbent measured on the project's own machines.
- **Reconciliation** (21:20–21:24): an identifier-collision report, renumbered refusal codes, ten binding decisions
  (R1 to R10) and inventories of 421 gate, kill-gate and admission-gate identifiers, 141 open questions, 169 verbs and
  296 refusal codes. One gate tightened: training time to a threshold is at most 1.25× a re-measured incumbent (was
  1.5×).
- **Mathematical review** (21:55): an independent, read-only [review](https://github.com/Dicklesworthstone/franken_robotics/blob/54c86463965334246251b09626e67d01bc57fa2c/planning/fable/blend/REVIEW_MATH.md) of §9–§13, §15, §16, §18 and §35. 26 findings: 2
  critical (the §16.7 variational step uses the wrong differential for its sign; §16.6 pads sums with the wrong zero),
  7 major and 17 minor, with replacement text.
- **Coherence review** (21:57): a [review](https://github.com/Dicklesworthstone/franken_robotics/blob/361ad6c022a85a46b0be6238b1915222130e09be/planning/fable/blend/REVIEW_COHERENCE.md) of the parts against the charter, the brief and each other. 44 findings: 9 where two
  binding texts cannot both be implemented (among them rank-agreement thresholds, proof-kind registries, verb names,
  reference capacities, mixed-batch thresholds and the same §16.7 differential), 23 single disagreements and 12 minor.
  Its checks also found the incumbent figures, crate counts and withdrawn claims consistent across parts.
- **Phase 2** (verification, the ten-fold test, the gate register, risks, milestones, beads, the first session,
  appendices) is set out in a [brief](https://github.com/Dicklesworthstone/franken_robotics/blob/db95b163d47cc23d98dfd1017ea2d4c26e04e796/planning/fable/blend/PHASE2_BRIEF.md). Drafted between 21:53 and 22:16:
  [§38 and Appendices M and N](https://github.com/Dicklesworthstone/franken_robotics/blob/c25cb6279ed4a9d0c524ce4453733705e0aa877d/planning/fable/blend/parts2/P13a.md) (verification, 835 known answers, 384 counterexamples),
  [§39 and §40](https://github.com/Dicklesworthstone/franken_robotics/blob/c25cb6279ed4a9d0c524ce4453733705e0aa877d/planning/fable/blend/parts2/P13b.md) (the ten-fold test and the gate register),
  [§41 to §44, §46 and §47](https://github.com/Dicklesworthstone/franken_robotics/blob/ec917bbc4799b1ca5630837431ed127a25666644/planning/fable/blend/parts2/P14.md) (risks, open questions, milestones, 80 work packages, first
  session, release rubric), [§45](https://github.com/Dicklesworthstone/franken_robotics/blob/ec917bbc4799b1ca5630837431ed127a25666644/planning/fable/blend/parts2/P15.md) (442 beads) and
  [Appendices F to J and L](https://github.com/Dicklesworthstone/franken_robotics/blob/ec917bbc4799b1ca5630837431ed127a25666644/planning/fable/blend/parts2/P16b.md), and [Appendices A to E](https://github.com/Dicklesworthstone/franken_robotics/blob/c25cb6279ed4a9d0c524ce4453733705e0aa877d/planning/fable/blend/parts2/P16a.md)
  (glossary, idea passes, EV matrix with 63 killed ideas, mathematics, 41 worked cards). Appendix K, the lead's review
  log, is not written. The
  brief calls the refusal registry final text for Appendix O; the coherence review asks for changes to it (F28).
- **Checked at 22:19**: the bead tables hold 442 beads, 1,091 dependencies, none pointing to an equal or higher
  number, one root and one sink. The gate register lists 37 admission gates (32 plus 5 sibling), 279 convergence gates
  (278 plus GATE-GAUNT-01) and 111 kill gates, which matches the 421 identifiers of the inventory plus those six. The
  register says it governs where a chapter differs. At that time it read the mixed-batch gate numbers as different workloads, set
  rank agreement at 0.7 and 0.5, did not reconcile the two capacity tables, and did not list the nine gates
  (GATE-GAUNT-02 to -10) and one kill gate (KILL-DEVORACLE) that §38 defines. Both numbered appendices are contiguous.
  133 known-answer rows lack a full tolerance and 325 a negative control, as the draft says of itself.
- **Values that do not follow from their formulas.** Appendix C.3 lists eight items, E.7 seven rows and three
  inconsistencies between chapters, and M.38 eleven. Each list says that none changes a conclusion or a verdict. As of 23:23 the drafts mark five of the eight, all seven
  with all three inconsistencies, and seven of the eleven as corrected or settled.
- **Completeness audit** (22:04): [GAPFILL_1](https://github.com/Dicklesworthstone/franken_robotics/blob/ec917bbc4799b1ca5630837431ed127a25666644/planning/fable/blend/GAPFILL_1.md) checks the parts against Astra and Neon and offers 18 insertion
  blocks, since inserted. Of 63 items from the two digests it marks 57 covered, 3 weaker and 3 deferred. Of 19 items added
  to those plans after the digests, 11 are missing and 7 weaker.
- **Second completeness audit** (22:28): [GAPFILL_2](https://github.com/Dicklesworthstone/franken_robotics/blob/3de9c61ebee52801612905a433e69e119e72acc6/planning/fable/blend/GAPFILL_2.md) checks the parts against the idea catalog, the duel, the graveyard and
  artifact passes and the adjudication. 233 rows: 202 covered, 23 weaker, 8 missing. It supplies 30 insertion blocks, the
  wording changes the adjudication requires, and a list of 36 contradictions between parts.
- **Second reconciliation** (22:30–23:25): 48 subsections inserted ([list](https://github.com/Dicklesworthstone/franken_robotics/blob/3de9c61ebee52801612905a433e69e119e72acc6/planning/fable/blend/LATE_INSERTIONS.md), 2,470 lines) and the list-form findings of
  both reviews, both audits, the adjudication and the authors' own ledgers applied under 25 [decisions](https://github.com/Dicklesworthstone/franken_robotics/blob/3de9c61ebee52801612905a433e69e119e72acc6/planning/fable/blend/FIX_DECISIONS.md). Two
  logs give a line per finding: [P00 to P06](https://github.com/Dicklesworthstone/franken_robotics/blob/632b7596df4046792fed1d65b99f6867555ec91c/planning/fable/blend/FIXLOG_A.md) and [P07 to P12 and Phase 2](https://github.com/Dicklesworthstone/franken_robotics/blob/632b7596df4046792fed1d65b99f6867555ec91c/planning/fable/blend/FIXLOG_B.md). The parts grew from
  331,800 to 372,419 words and Phase 2 from 251,928 to 261,171. Among the settled items: one closed registry of proof
  kinds, one verb name per action (Appendix J now registers 243), rank agreement at 0.7 and 0.5 everywhere, one
  mixed-batch tolerance (0.70 of the harmonic mean), one screening audit, five fork classes, and the two critical math
  findings (§16.6 and §16.7). Killed ideas rise from 63 to 67, and the open-question register to 161.
- **Third completeness audit** (00:11): [GAPFILL_3](https://github.com/Dicklesworthstone/franken_robotics/blob/05779072988600276c6e8a782e55d77ab100b82c/planning/fable/blend/GAPFILL_3.md) checks the plan against the two editions' latest revisions. Of 54 changes, 8 were covered, 21
  weaker, 13 missing and 12 not to take. It gives 34 corrections, all of which stand word for word, and 18 insertion
  blocks, all present. Three statements in the drafts were refuted by counterexamples: an affine stance certificate (no
  affine controller reaches its width; one needs 7/3 times the half-width), a damping-injection backup said never to
  increase stored energy (a sampled and held command can add 1.5 J in a hand case), and an error bound that was not a
  bound with a residual formed in working precision.
- **Assembly** (00:15–00:17): the parts hold 385,065 and 262,155 words (Phase 1 and 2). `tools/assemble.py` concatenates
  them with §40.9 (33 gates from late subsections) and §45.12 (66 subsections to place in the bead graph). It
  rebuilds the committed file byte for byte. Appendix K (review log) and `LEAD_PROVENANCE.md` (how §0.6 was produced)
  are written; `PLAN_v0.2_BACKUP.md` is the file v1.0 replaced; `tools/` holds seven scripts.
- **Assembled v1.0, counted here**: 47 chapters and Appendices A to O; 37 bets, 43 goals, 24 scenarios, 40 constructions,
  35 theorem cards, 54 risks, 80 work packages, 442 beads with 1,091 dependencies; 835 known answers and 384
  counterexamples; 243 verbs; 294 refusal codes. `final_check.py` reports no leftover markers, 656 subsections without
  duplicate numbers, and 15 identifiers referenced without a definition row, which are
  defined in bold text or reserved.
- **Checked for this update**: all 66 inserted headings exist (18 + 30 + 18). Parsed completely, the two reviews hold 133
  exact replacements. 131 applied; the other two met text an earlier one had changed. 119 stand word for word and 14 were
  changed again by later decisions. An earlier edition of this file said 61 of 70, because its parser skipped every
  replacement with a part prefix. §0.8 and the register agree on the state of every row. The bead graph is unchanged (442 beads, 1,091 dependencies, none pointing up, one root, one sink). The register
  holds 37 admission gates, 279 convergence gates and 112 kill gates (KILL-ADVECT is new), 13 gates and 7 kill gates of
  the ten-fold test in §40.5, and an index in §40.8 of 49 gates and 22 kill gates defined by inserted subsections.
- **Closed since**: GATE-GAUNT-02 to -10 and KILL-DEVORACLE are in §40.9, Appendix O no longer lists FROB-REF-730 and -882,
  and the nine template families are defined in §17.14.
- **Still open in v1.0**: no independent review of the 66 insertions, and none from outside; the gates of §40.8 and §40.9
  are not merged into the register, and §40.9 repeats three identifiers already in it by shorthand; two rows of §40.7 sit
  below §40.8; the beads predate the insertions (§45.10 counts 421 gate identifiers, the inventory now has 501); §36.14
  gives 5 to 7.5 device-hours for the rank-agreement experiment where §2.7, §28.10 and §42.2 give about 5; KILL-INHERIT
  keeps an uncorrected denominator; CX-019 and Appendix D still credit the lattice with Bennett's linkage, which C-01 now
  leaves undecided; Appendix H cites an earlier reproduction bundle than the committed one; and Revision 2 is not applied.

### Closed workstreams

- Phase 1 and Phase 2 drafts; reconciliation of identifiers; two read-only reviews; three completeness audits; applying
  the reviews, audits and adjudicated verdicts; folding in the latest Astra and Neon revisions; assembly.
- Not closed: the open items above, Revision 2, external review rounds, bead conversion.

### Representative commits

- [`3996e58`](https://github.com/Dicklesworthstone/franken_robotics/commit/3996e58d7d7f6238661caf05043f939080decc4e) The charter, inputs and Phase 1 text before reconciliation (byte-identical to the swarm's own backup).
- [`db95b16`](https://github.com/Dicklesworthstone/franken_robotics/commit/db95b163d47cc23d98dfd1017ea2d4c26e04e796) The reconciled parts, inventories and Phase 2 brief.
- [`54c8646`](https://github.com/Dicklesworthstone/franken_robotics/commit/54c86463965334246251b09626e67d01bc57fa2c) The math review and the first Phase 2 appendices; [`ff5e524`](https://github.com/Dicklesworthstone/franken_robotics/commit/ff5e524900b2ca6f1a9853336d1650c73f17cc5b) the coherence review.
- [`8221cff`](https://github.com/Dicklesworthstone/franken_robotics/commit/8221cff56de5d9320e2c39277ace4834df93d5ca) §41 to §47, Appendices F to J and L and the completeness audit; [`ec917bb`](https://github.com/Dicklesworthstone/franken_robotics/commit/ec917bbc4799b1ca5630837431ed127a25666644) §39 and §40; [`3de9c61`](https://github.com/Dicklesworthstone/franken_robotics/commit/3de9c61ebee52801612905a433e69e119e72acc6) the second audit, decisions and plan deltas; [`632b759`](https://github.com/Dicklesworthstone/franken_robotics/commit/632b7596df4046792fed1d65b99f6867555ec91c) the second reconciliation; [`c25cb62`](https://github.com/Dicklesworthstone/franken_robotics/commit/c25cb6279ed4a9d0c524ce4453733705e0aa877d) §38, Appendices A to E, M and N, and a revised §39 and §40.
- [`0577907`](https://github.com/Dicklesworthstone/franken_robotics/commit/05779072988600276c6e8a782e55d77ab100b82c) the third audit, Appendix K and the provenance record; [`2f3ff73`](https://github.com/Dicklesworthstone/franken_robotics/commit/2f3ff733368199e69a1cd1b388c02754e4cd6b86) its corrections and insertions; [`3bdff66`](https://github.com/Dicklesworthstone/franken_robotics/commit/3bdff66a54111836120fa6eae9efcf7ad7953fa1) the assembled plan and tools; [`9608075`](https://github.com/Dicklesworthstone/franken_robotics/commit/9608075fb1de073493c69232c7cd9e2a2deec6ad) the Revision 2 ruling.

---

## 7) Repository bootstrap

The project became a public git repository. The base plan's OPEN-PROG-1 ("public or private repo and license
file", default private) blocked the first push. The owner chose public, under the suite's license.

### Delivered capability

- `LICENSE`: MIT with the OpenAI/Anthropic rider, identical to the sibling Franken repositories.
- `.gitignore` covering the planned layout (Rust workspaces and annexes, compiled GPU code and kernel caches,
  Lean build output, the viewer), run and telemetry output, private scans and walkthrough video (base §29.3),
  Python caches from the reproduction bundle, and agent session state (`.ntm/`, `.ee/` at any depth).
- `README.md` in the style of FrankenTextiles: an honest-status table, the three editions compared, and the
  planned design with every throughput figure labelled as a target.
- This changelog.

### Closed workstreams

- Base OPEN-PROG-1, resolved: public repository, suite license.

### Representative commits

- [`7041f51`](https://github.com/Dicklesworthstone/franken_robotics/commit/7041f51df6303c26be72ff0b67f83027ee6ab520) Import the planning record, LICENSE and `.gitignore`.
- [`cb8d3e2`](https://github.com/Dicklesworthstone/franken_robotics/commit/cb8d3e27badc32a30cec80c0a616fd7c0d110cd7) Add the README.

---

## 8) Documentation corrections

The round-2 audit overturned claims that the first README repeated from base v0.2. The second README revision withdraws
them in the text and replaces the base throughput table. This section records what changed and why.

### Delivered capability

- **Claims withdrawn**: the base plan's fossils about CPU replay of GPU worlds and fixed morphology, the statement that
  training a policy per design takes "hours" (published runs take about 7 minutes to an hour), and the base §28.1
  throughput table, whose units were inconsistent (400 k env-steps/s of training at decimation 10 implies twice its
  own 2.0 M physics target) and whose targets fell below published incumbent figures.
- **Replaced by** the v1.0 draft's targets: ratios to an incumbent measured on the project's own hardware, with a
  tolerance and an ambition for each workload, stated in units. They are targets, and Phase 2 may change them.
- **Added**: the v1.0 hybrid section, round 2's verdicts and their contest, Neon's verifier, the CPU MuJoCo timings behind
  round 2, the seventh claim (Design comparison), the charter's milestones and scope, exit code 8, and the target
  layout.
- **`.gitignore`**: run records (`*.frun`), Python build output for the planned bindings, and the planning agents'
  backup copies.
- **Second update** (21:57–21:58): Astra and Neon counts, the two reviews and the thresholds the coherence review found
  conflicting. The Astra-specific README lines in [`5afef55`](https://github.com/Dicklesworthstone/franken_robotics/commit/5afef55e5a9404d945441142c27df71c1f55cae0) and [`4d99e2a`](https://github.com/Dicklesworthstone/franken_robotics/commit/4d99e2a23f6bdd1d92f4f1497000e9245178343f) were written by the Astra track's own agent.
- **Corrections to that update** (22:03–22:05): it had called the v1.0 drafts unreviewed beside a row listing their
  reviews, described the draft's real-root test as too weak when the review says it is reversed, and called Appendix O
  final although the coherence review asks for changes. The README also now covers the Phase 2 parts.
- **Third update** (22:19): Phase 2 counts, the Astra verifier results and the tracker. It also says that the pusher's
  1.345× and its 1.46× ceiling come from different timing runs, which the earlier README text left unsaid.
- **Fourth update** (22:21): the adjudicated verdicts. It withdraws the 3 to 10× range and the referee coverage band, and
  says what the 0.86 mixed-batch figure was measured on.
- **Scope wording** (22:48, [`1be3755`](https://github.com/Dicklesworthstone/franken_robotics/commit/1be3755552a560971055d3ac277ec05781000efe)): the status badge, the studio row and the bead paragraph say planning only.
- **Fifth update** (23:30): the second reconciliation and the 32-row register. It replaces 7.8× with about 7.7×, 515 s with
  513 s, and "thirty trainings, 5 to 7.5 GPU-hours" with forty designs at about 45 GPU-hours or about 5 with reused
  specialists, restores the referee band with its assumption, and lists what is open in the drafts.
- **Sixth update** (00:35, [`c44bc7f`](https://github.com/Dicklesworthstone/franken_robotics/commit/c44bc7fd48377ec5167d73df696389f10af1a338)): the README rewritten for v1.0: status, a part-by-part reading index because GitHub does not
  display the 3.9 MB file, the open list, and the corrected replacement count above. The Planning experiments section is
  untouched except one sentence.
- **`.gitignore`**: the local prototype archive ([`1be3755`](https://github.com/Dicklesworthstone/franken_robotics/commit/1be3755552a560971055d3ac277ec05781000efe)) and backups of the Phase 2 parts ([`ba206f1`](https://github.com/Dicklesworthstone/franken_robotics/commit/ba206f1a22a6c36a37c706f33abfecbbea7166fe)), which
  are byte-identical to committed files.

### Closed workstreams

- The documentation debt left by the first README (section 7), found by reading the round-2 reasoning report and the
  draft's §1.6 permitted wordings.

### Representative commits

- [`5c86ec1`](https://github.com/Dicklesworthstone/franken_robotics/commit/5c86ec1b4f9b74f4279682568155f39b4cd127ae) README and `.gitignore`.
- [`964cf06`](https://github.com/Dicklesworthstone/franken_robotics/commit/964cf06180a17c06ead9c212acb2cbbdf0d12d7c) the third update; [`303ba6f`](https://github.com/Dicklesworthstone/franken_robotics/commit/303ba6f0d886fd784b2efcc91b36c1d9c7bdf462) the fourth; [`380ee37`](https://github.com/Dicklesworthstone/franken_robotics/commit/380ee37d27073e4f2cd928412f340684e3934909) the fifth; [`c44bc7f`](https://github.com/Dicklesworthstone/franken_robotics/commit/c44bc7fd48377ec5167d73df696389f10af1a338) the sixth.
- [`521bb7b`](https://github.com/Dicklesworthstone/franken_robotics/commit/521bb7bade8b7bbd95766dd63564a5556ba82f5c) and [`361ad6c`](https://github.com/Dicklesworthstone/franken_robotics/commit/361ad6c022a85a46b0be6238b1915222130e09be) README updates; [`da1b334`](https://github.com/Dicklesworthstone/franken_robotics/commit/da1b3341d924d2aa9158401b8211fb4a69eca5ba) and [`6c8e158`](https://github.com/Dicklesworthstone/franken_robotics/commit/6c8e158b4cadf6a47e2de9c98b250d0d531ba40a) corrections.

---

## 9) First working slice, opened and withdrawn

At 22:13 an agent opened a beads workspace with the prefix `frob` and began the project's first implementation. At 22:48
the owner's scope was recorded in `AGENTS.md`: planning only, with building or executing implementation beads needing an
explicit change of scope. The prototype and its task records were archived locally, in a directory that git ignores. No code
from it was published, and the tracker is now empty. The 442 beads of the v1.0 draft, and the base and Neon seeds, were never
in it.

### Delivered capability

- None in this repository.

### Withdrawn workstreams

As the tracker listed them at 22:19:

- [`frob-cys`](https://github.com/Dicklesworthstone/franken_robotics/blob/8a271010ee383f94f5c86f2a6a60d79fecaf8fe9/.beads/issues.jsonl) (in progress): run a real FrankenSim G1 episode from a clean checkout, with measured samples or an
  explicit earlier termination, and tested repeat and intervention.
- `frob-8hf` (open): expose the checked stance-design decision of Astra §18.7, with the 3/14 m and 1/2 m boundaries.
- `frob-suy` (open, blocked by the other two): the same operations through a command and an MCP server over stdio.

### Representative commits

- [`8a27101`](https://github.com/Dicklesworthstone/franken_robotics/commit/8a271010ee383f94f5c86f2a6a60d79fecaf8fe9) The workspace files and issue export; the database and locks are ignored.
- [`1be3755`](https://github.com/Dicklesworthstone/franken_robotics/commit/1be3755552a560971055d3ac277ec05781000efe) The planning-only scope, with the issue export emptied.

---

## Notes for Agents

- **Start with the README's status table**, then v1.0 by part (see its "Read it by part"). v1.0 is canonical, with
  `REVISION_2.md` overriding its text on siblings, toolchains and the MCP server. GitHub does not display the assembled
  file. Permalinks to the base path at commits before [`3bdff66`](https://github.com/Dicklesworthstone/franken_robotics/commit/3bdff66a54111836120fa6eae9efcf7ad7953fa1) show v0.2.
- **What has been folded where.** Round 1 is folded into Neon v2.0 only. The Astra study is folded into Astra
  only. All three editions and both rounds are folded into v1.0, with two read-only reviews (math and coherence) and three
  completeness audits applied. Base v0.2 itself was last edited at 18:36:46; v1.0 replaced it at its path at 00:24 on 11-22, and it is kept as
  `planning/fable/blend/PLAN_v0.2_BACKUP.md`.
- **Scope.** `AGENTS.md` limits work to the plans, their evidence and their review. Do not build the product or execute
  implementation beads without an explicit change of scope from the owner.
- **Before relying on a v1.0 part**, check `FIXLOG_A.md` or `FIXLOG_B.md` for the part, then the open items in section 6.
  Line numbers in the two reviews predate the inserted subsections. The parts and the plan are one text: edit the parts and
  rebuild with `tools/assemble.py`, then run `tools/final_check.py`.
- **Verdicts.** Use `VERDICT_REGISTER.md` at [`e0e85b8`](https://github.com/Dicklesworthstone/franken_robotics/commit/e0e85b88a5c28b1f6ce1aa08ef96cf4425c16e8c) or later, or §0.8 of the drafts. Earlier copies of the register
  predate the adjudication.
- **Inputs of v1.0 that predate the latest editions.** `NEON_DIGEST.md` (20:04) predates Neon's 20:08 and 21:51 rewrites;
  `NEON_DELTA_SINCE_DIGEST.diff` (21:19) covers only the first. `ASTRA_DIGEST.md` (19:59) predates Astra's 21:26 and
  21:43 and 22:07 rewrites; `GAPFILL_1.md` covers the first and Neon edits up to 21:38. Two
  diffs extracted at 23:26 hold the later ones ([Astra](https://github.com/Dicklesworthstone/franken_robotics/blob/3de9c61ebee52801612905a433e69e119e72acc6/planning/fable/blend/ASTRA_DELTA_AFTER_5afef55.diff),
  [Neon](https://github.com/Dicklesworthstone/franken_robotics/blob/3de9c61ebee52801612905a433e69e119e72acc6/planning/fable/blend/NEON_DELTA_AFTER_d18b5a1.diff)), and Appendix K.2 records folding them in, confirmed against the third audit. `IDEA_CATALOG.md` (20:27) marks the round-2 ideas "unscored"
  although the duel's score files date from 19:47 to 19:50. The 0.86 mixed-batch figure in the H-03 verdict row comes
  from MOR claim C022; the H-03 evidence pack does not contain it, because it read the first version of the paper. The
  adjudication found the table in the second version.
- **Numbers that disagree.** The reasoning report says nothing was measured on an incumbent, while Brenner evidence
  packs H-01, H-11, H-15 and H-19 timed CPU MuJoCo on the M5 Ultra under load. The performance table now in the README
  follows the v1.0 draft §36.3 as reconciled. Appendices C.3, E.7 and M.38 found that 1.345 and 94% do not give the 1.46×
  ceiling. Astra §19.4 explains it: 1.46× is 842.8 µs over 575.7 µs from a timing follow-up, and 1.345× is the registered
  run. The drafts now withdraw the 94% and print 842.8 ÷ 575.7.
- **Missing artifacts that the plans cite:** base v0.2's Appendix K (review log; v1.0 has its own) and the first three audit
  records listed in Neon's Appendix E.2. `scratch/verify_*.py`, cited by earlier Neon text, is replaced by
  `planning/verify_plan_math.py`, whose `ROOT` path is hard-coded.
- **Internal inconsistencies already found**, so you do not rediscover them: base has several cross-references
  one section off around §22 and an Appendix K that is cited but absent; Neon's preflight latency is "<200 ms"
  in one place and up to 2 s in another, and its counterfactual replay is "<1 s" against "<1.5 s"; Astra's
  §13.2 mentions "150 paired cases" next to 156 rows. Astra's workload IDs P1–P6 collide with its planning
  experiments P01–P05.
- **Absolute local paths.** Several plans and planning files link to `file:///Users/...` paths, which do not
  resolve on GitHub. Use the relative paths in this repository instead.
- **Times** in this file are EST modification times. Treat them as "last written at", never "first created at".
- **Maintaining this file.** Add a timeline row for each new plan edition, reconciliation or research round, with
  the commit that lands it. Once the first git tag exists, link it from the timeline and keep the planning rows
  as prehistory.
