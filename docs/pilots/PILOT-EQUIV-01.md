# PILOT-EQUIV-01 · Does tying weights save physical experience?

This is the §23.13 pre-funding comparison for WP-29, N23b-22, frozen on
2026-12-19 UTC before running an arm or a control. The incumbent stack is
CPython 3.12, NumPy 2.2.6 and MuJoCo 3.2.7. It measures imitation learning
in simulation. A positive result can fund BD-325, N23a-31 and the ten-seed
native experiment BD-326. It cannot pass KILL-EQUIV, qualify hardware,
establish reinforcement learning gains or demonstrate transfer to another body.

## What the robot sees and does

The free 8 kg chassis carries four 0.22 kg Cartesian legs placed at (±0.26,
±0.19) m. Each has three driven, limited slides and a spherical foot. Only
contact and gravity move the base. Under two independent reflections the
bare plant has four symmetries. The forward beam at x = 0.326 m and a
forward velocity task leave only identity and the left-right reflection.
The terrain channels swap under that reflection. A particular surface
need not itself be symmetric. Γ_obs acts on the observation **and** terrain.

At entry the actual forward range sets speed linearly from 0.24 to 0.42 m/s
for distances of 2.4 to 4.5 m. Sample distance, signed lateral goal
(±0.10 m/s), signed yaw rate (±0.25 rad/s), initial diagonal and the two
friction coefficients independently and uniformly. Dry friction is in
[0.72, 1.12]. The shifted set draws both sides from [0.32, 0.56]. On the
one-sided patch the positive-y half has 0.09 and the other 0.96. Measure
actual contacts. A patch panel without left-side contact is invalid.

The observation has eleven coordinates. They encode the initial range, two
signed goals, two velocity readings and yaw rate averaged from the last
interval, two tilt components, the two known grip values and the diagonal
phase. Forward motion alone carries no side preference. The network chooses
eight planar foot velocities. A common diagonal gait maps them into slide
targets at 100 Hz, clips velocities at ±0.64 m/s and limits drive force to
145 N. One episode has 120 settling steps, followed by ten 0.2 s high-level
actions, each held for 20 groups of four 2.5 ms physics steps. Count 920
physics steps separately from ten collected examples. Never count a
reflected view or a gradient update as a physical sample.

Score base displacement in the horizontal frame at each interval's start
and wrapped heading change from the integrated free body. Discard the first
two intervals for scoring. Divide the three errors of the eight-interval
mean by (0.12 m/s, 0.10 m/s, 0.30 rad/s). A success has all absolute
normalized errors ≤ 1 and no fall. A fall includes chassis or gate contact,
base height below 0.17 m or upright cosine below 0.75. Return is zero after
a fall and otherwise exp(−0.5 × mean squared normalized error). Record
returns, errors, falls, slip samples, force saturations, inference costs and
a digest of all observed trajectories. No simulator position enters a policy.

## Training and blinding

Use seeds **40217, 57139, 68351, 78433, 91463** once each. NumPy's default
generator uses [seed, split, batch, episode, stream], with train, look,
final, patch, shift numbered 1 through 5, batch equal to the look's episode
count for validation and zero otherwise, and streams 0 for physics draws
and 1 for policy noise. Initialization uses [seed, 90]. All arms for a seed
see identical physical demonstrations from the same velocity-feedback
teacher. Check this by digest. Teacher targets are stance velocities, with
a yaw term from leg location and a correction for measured grip. All
comparison arms start from the same Gaussian draw before any constraint.

Each network has a 24-unit tanh hidden layer, affine input and output maps
and independent Gaussian exploration of standard deviation 0.035 before
scaling and symmetric clipping. Test equivariance of the law, including the
variance permutation. Do not force a sample at a fixed point to be symmetric.
Train for 24 full-batch Adam updates at each cumulative prefix with persistent
moments (0.9, 0.999), step 0.012 and epsilon 1e-8. Count all forward and
backward training views including duplicates. Rotate the following order
by one position per seed.

1. **Raw** minimizes ordinary mean squared action error.
2. **Augment** adds one left-right copy of each state and action and adds
   0.25 times the mean squared inconsistency between the two aligned outputs.
3. **Equivariant** uses only originals and projects the weights and biases
   at initialization, the gradients and every updated affine map by the
   average of ρ_out(g) W ρ_in(g)⁻¹ over Γ_obs. Hidden regular pairs are
   permuted, so tanh commutes with the action. Verify both layers and the
   distribution before training and at every checkpoint to 2 × 10⁻¹².
4. **Oversized** is a negative control. Tie regular quadruples under all
   four mechanical symmetries and incorrectly treat the single front
   beam as invariant under front-back exchange.

Use cumulative prefixes of 1, 2, 4, 8, 16, 32 and 64 episodes. At each look
test 64 fresh episodes. Require an exact one-sided binomial upper tail at
success probability 0.60 of at most 0.05 / (4 × 5 × 7), i.e. **52 of 64**.
First attainment fixes steps, CPU and elapsed time. Charge an unattained
curve the 640-action horizon and its full cost and mark it censored.
Never stop evaluation at a favorable look. Freeze all seven snapshots
before scoring them on the shared final panel, 64 new episodes per seed.
Score the last snapshot on the two disjoint 64-episode shift panels.
These panels cannot select a model.

## Decision and controls

Rank the three primary arms separately by mean charged physical actions,
mean elapsed time to threshold and mean of patch and shifted returns. For
each seed match elapsed time at the smallest of the three complete training
curve costs. Use the latest affordable snapshot of each arm, scoring zero
if none fits. Include setup, source collection, fitting, audits and all
validation in cumulative time. Report a separate process CPU comparison by
the same rule. Final evaluation is excluded from selection costs and
included in the meter. Preserve individual curves, balances, returns and
inference times. Report paired percentile intervals with 4,096 whole-seed
resamples, generator seed 618053. Five seeds offer limited precision.

* The sample statistic is the sum of equivariant steps divided by the sum
  of raw steps. The compute statistic is the mean paired difference in
  final-panel return at matched elapsed time, equivariant minus augment.
* With valid controls the falsifier **holds** if the uncensored step ratio
  exceeds 0.70 or the compute difference is negative. A ratio of exactly
  0.70 passes the sample clause. Rejection requires an uncensored ratio
  ≤ 0.70 and a strictly positive difference. Otherwise the comparison is
  inconclusive. Report separately whether a rejection also has a positive
  lower paired interval against augmentation. N23a-33 retains the native
  gate decision. GB-02 bounds distinct orbit copies by |Γ_obs|, two here
  and two to four across the intended robots. A jump between sparse
  attainment looks cannot establish a larger orbit.
* For potency on seed 40217 train two independent ordinary fits, one on
  320 original rows plus 320 generated reflections and one on the full
  deliberately duplicated 640-row set constructed by an independent leg
  map. Require a weight discrepancy below 10⁻¹² and the same final trace.
  This diagnoses counting a known twofold redundancy.
* Require mean patch return of the oversized control below that of the
  correct group. On seed 40217 all three primary zero and untrained policies
  must miss the threshold. At a fixed observation, the deterministic tied
  mean must fail to choose a latch. In 1,024 stochastic draws require at
  least 128 choices in each direction beyond one noise scale.
* A missing run, failed control, missing settlement, refusal, timeout or
  exhausted allowance cannot fund a mechanism. Record incomplete evidence
  as inconclusive. With no qualifying result retain augmentation and
  metamorphic testing under Γ_obs. Preserve failed measurements without a
  parameter search or a second campaign.

## Execution and custody

Owner decision R15, recorded in frob-n23b-22-2fmbp comment 5529, covers
only this pilot under E1, gate:KILL-EQUIV. Charge one existing CPU device
(0) against the ten device-hour ceiling across **all** arms and controls.
The register's GPU-hour field expresses the reserved ceiling. No GPU,
provisioning or wider E1 authority is required. Run sequentially with
three cores, 5 GiB and 1,200 s per dispatch, below the approved eight
cores, 16 GiB and 3,600 s. Cap the outer driver at 3,500 s. The 20 paired
runs and two additional control dispatches reserve at most 26,400 device
seconds in total.

Use the RCH-built launcher and the standard command logger at the committed
registration revision. Run `bash tools/pilots/cortex_equiv/run.sh --check`
first and then the same command without `--check`. Both `FROB_LAUNCH` and
`FROB_E2E_TOOL` name the respective executables. Only commands launched by
`frob-launch --scope gate:KILL-EQUIV --request R15` count. Stop on refusal.
Reconcile each token, command, seed, machine, duration, outcome and balance.
The raw command logs and transcript stay under
`target/e2e-logs/pilot_cortex_equiv`. Replay the accounting and rankings
without training via the pinned interpreter and `analysis.py replay DIR`
on the original campaign folder. Convention 15 uses the measured verdict
for the scientific decision. A failed control fails the harness.

### Frozen SHA-256 inputs under tools/pilots/cortex_equiv

```text
b374d1891049e7a9dd1e53406ae0ba9dc87fc9eefd0d717ca3c1396db114b683  pilot.py
890af163d55d44aaa64ab6a93f72255d803c5eb828dee8825cbc46c1843a6a13  policy.py
333f8ec531995e2a7f35f13687e504215aab5e2fd106dcb9e69d8c4331ce0992  robot.py
d6f1740f8d6b586d8904c809aa25df255b1f4e297b13402d03b6f87ba2d2afad  analysis.py
1dff4c77ff8713a192e7fd919283ec393a72d6a8224750f918e68c5ac9c88d13  run.sh
```
