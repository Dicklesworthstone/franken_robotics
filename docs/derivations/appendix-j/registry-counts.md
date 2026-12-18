+++
[[row]]
id = "KA-922"
carrier = "NJL-03"
pending = "NJL-03"
tests = ["g0_laws::appendix_jl::jl_registry_counts (NJLx-02; pending: NJL-03)", "g0_laws::appendix_jl::jl_total_is_baseline_plus_additions (NJLx-02; pending: NJL-03)"]

[[row]]
id = "KA-923"
carrier = "NJL-03"
pending = "NJL-03"
tests = ["g0_laws::appendix_jl::jl_registry_counts (NJLx-02; pending: NJL-03)"]

[[row]]
id = "KA-924"
carrier = "NJL-03"
pending = "NJL-03"
tests = ["g0_laws::appendix_jl::jl_registry_counts (NJLx-02; pending: NJL-03)"]

[[row]]
id = "KA-925"
carrier = "NJL-03"
pending = "NJL-03"
tests = ["g0_laws::appendix_jl::jl_registry_counts (NJLx-02; pending: NJL-03)"]

[[row]]
id = "KA-926"
carrier = "NJL-05"
pending = "NJL-05"
tests = ["g0_laws::appendix_jl::jl_cluster_counts (NJLx-02; pending: NJL-05)"]
+++

# Appendix J — Verb Registry Baseline, Reconciliation, and Task-Cluster Counts

- **Authority:** Appendix J (`COMPREHENSIVE_PLAN_FOR_FRANKEN_ROBOTICS.md`), `NJLx-02`, `NJL-03`, `NJL-05`, `GATE-GAUNT-02`.
- **Owners:** `NJL-03` (baseline verb list, kinds, milestones, inventory reconciliation) and `NJL-05` (task clusters and focus tool cap).
- **Tier / site:** `G0 · host` (exact integer arithmetic).

## Model

The baseline verb registry is the closed list of `243` verbs (`fixtures/golden/verbs/baseline-243.txt`) organized across `44` registry clusters, with `fidelity.rank` unregistered (fail-closed default of its owner decision). Additions enter via explicit `[[addition]]` records in `registries/verbs.toml`, and withdrawals move baseline names into `[[retired_name]]`.

## Step-by-Step Derivation

1. **Baseline cardinality and additions relation:**
   - Baseline verb count = `243` across `44` registry clusters.
   - Complete registry cardinality = `243 + |[[addition]]| - |withdrawn baseline names|`.
   - With `artifact.import` (`VERBS-artifact` at `M1`, recorded by `NJL-03`): `243 + 1 = 244`.
   - With the three late analysis verbs (`NJLx-51` at `M3`: `sweep-monotone`, `constraint-graph`, `regressor-identity`): `244 + 3 = 247`.
   - While clusters are still staged, the committed registry holds the baseline names of the registered clusters plus any registered additions.
2. **Default kind histogram (baseline):**
   - `136 read + 83 run + 15 mutate + 6 admin + 3 dual-kind = 243`.
   - The three baseline rows printed with two kinds are `nemesis.hardset`, `scene.bank`, and `spark.cache`.
3. **First-milestone histogram (baseline):**
   - `M0: 16`, `M1: 72`, `M2: 41`, `M3: 53`, `M4: 46`, `M5: 11`, `M6: 1`, `M7: 0`, `M8: 3`.
   - Sum: `16 + 72 + 41 + 53 + 46 + 11 + 1 + 0 + 3 = 243`.
4. **Mechanical-inventory reconciliation (baseline):**
   - `163` mechanical-inventory rows + `80` added rows = `243` (disjoint union; no duplicate names).
5. **Task-cluster partition (baseline):**
   - `17` principal clusters + `11` clusters named by Appendix J + `17` added clusters = `45` task clusters.
   - `240` seated baseline verbs + `3` base tools = `243` (`241 + 3 = 244` with `artifact.import`; `244 + 3 = 247` with `NJLx-51`).
   - Focus budget invariant: no task-cluster focus lists more than `7` tools (`max_tools <= 7`).

## Values and Error Budget

- All five rows are exact integer identities (`tolerance = exact`, zero rounding error).
