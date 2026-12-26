# Shared nuisance parameters and the four-law probe

`PILOT-NUISANCE-01` is the Frontier pilot for §25.38, WP-66, N25e-40.
The registration date is 2026-12-26 UTC and the ledger sequence is `0001`.
The result informs N25e-38, N25e-39 and N25e-41 at GATE-AUGUR-34.

## Ceiling and falsifier

The largest modeled exposure-time benefit on this fixture is **5/3** against
direct measurement at mission dwell (1.25 s versus 0.75 s) and **1** against
a programmed expert given the same four laws. Neither ratio measures software
speed or predicts performance on real materials.

The pilot fails if any margin differs from its target by more than 0.001 N,
any reading or gap differs by more than 0.0001, any enclosure contradicts the
grid, a probe separates the two decisions at a dwell of 0.25 s or less, or
any of the three least-cost probes scores below 900/900. Preserve the first
difference. Record a numerical discrepancy as `differs` and a structural
failure as `falsifier-holds`. Only a complete match, including the earlier
D bound and baseline counts, earns `reproduced`. An incomplete computation
or an undetected negative control cannot supply a result. The
KILL-AUGUR-PROBE fallback keeps `experiment.suggest` with the expert grid
and direct measurement and parks the experiment grammar.

## Model and numerical targets

The compact pad has radius ratio 1 and initial load 120 N. The broad pad has
ratio 2 and initial load 100 N. At friction coefficient 0.5 and handover
time T = 1 s the margin is `60 R(1,T) - 50 R(2,T)` N. A positive sign
selects the compact pad. At each trial both pads have the same q in
[0.18, 0.22] and τ in [0.9, 1.1] s. Write `s = t/τ` and
`R(r,t) = q + (1-q) exp(-E)`.

| Law | E |
| --- | --- |
| V | s |
| P | s/r² |
| C | s/min(r,1)² |
| D | For r below 1 use P. Otherwise use k min(s,1/4) + (1 + (1-k)/3) max(s-1/4,0), where k = 1/r². |

Evaluate each law on the inclusive, uniform 201 × 201 grid in binary64.
Save both shared extrema and their locations. For the independent column
subtract the maximum broad load from the minimum compact load. The targets
come from N25e-40 steps 1–2. Apply the 0.001 N tolerance to these targets
for both grid and enclosure. KA-978 (`augur-late-15`) and §25.38 round
more coarsely for display, as documented in LR-M-010.

| Law | Shared minimum (N) | q | τ (s) | Independent minimum (N) |
| --- | ---: | ---: | ---: | ---: |
| V and C | 4.4994 | 0.18 | 0.9 | 0.2836 |
| D | 4.7240 | 0.18 | 1.1 | −0.0776 |
| P | −13.0598 | 0.18 | 0.9 | −15.0751 |

The shared P maximum is −10.0162 N. The new D lower bound must also
confirm the weaker Appendix K bound of at least 4.07 N.

Independently enclose the expressions with outward-rounded binary64 interval
arithmetic. Halve each nonnegative exponent until u ≤ 0.5, bracket exp(−u)
by the alternating Taylor sums of degrees 19 and 20, then square the
interval once per halving. At fixed τ the shared margin is affine in q, so
evaluate both q endpoints and bisect τ on the most extreme remaining box.
For each extremum stop at a gap of at most 0.0005 N between a feasible
sample and the outer bound. Report the law and side on exhaustion of 30,000
splits. Independent loads increase with q and τ, so their separate endpoint
bounds suffice. Check containment and the 0.001 N gap to the grid on both
sides. Round reported lower bounds down and upper bounds up.

## Probe selection and cases

Evaluate all 36 pairs of radii {1/4, 1/2, 1, 3/2, 2, 3} and dwells
{1/16, 1/8, 1/4, 1/2, 1, 2} s. Cost is 0.25 s plus dwell. Compare P with
the union of V, C and D in both directions. The gap for P above the other
laws is `(min P − 0.02) − (max VCD + 0.02)`. The two half-widths describe
opposing envelopes for **one** noisy observation (LR-M-011). Require a
strictly positive lower bound on the gap. Check P against D directly at
each short dwell. At τ = 1 s they agree up to and including 1/4 s for
every listed radius. Choose the largest gap among least-cost probes.

| Radius at 1/2 s | Least P | Greatest V, C, D | Gap | Cost (s) |
| --- | ---: | ---: | ---: | ---: |
| 3/2 | 0.8206 | 0.7677 | 0.0129 | 0.75 |
| 2 | 0.8937 | 0.7874 | 0.0662 | 0.75 |
| 3 | 0.9509 | 0.8019 | 0.1090 | 0.75 |

KA-979 (`augur-late-16`) selects radius 3. Enumerate all four laws, q in
{0.18, 0.19, 0.20, 0.21, 0.22}, τ in {0.90, 0.95, 1, 1.05, 1.10} s,
and independent archived and probe errors in {−0.02, 0, 0.02}. Score
against the sign of the exact model margin at that trial. A probe decides
only when the laws consistent with its observation give one definite
decision from the shared enclosures. The archived compact observation
does not distinguish the laws. Direct measurement uses both noisy readings
at T with margin uncertainty (60 + 50) × 0.02 N.

Require 225/225 per law for each of the three probes and for direct
measurement. Compare the three-law probe (radius 2, 0.125 s) against
BD-043's reproduced PILOT-PT-03 (KA-639, CX-279). It must score 675/675
for V, P and C and make the wrong choice on all 225 withheld D cases.

## Controls, repeatability and provenance

- Substituting P for D throughout must eliminate the separating probes at 1/2 s.
- Sharing only τ while varying q independently must put each minimum strictly
  between the two columns and outside both tolerances.
- Multiplying both initial loads by 2.5 must scale margins by 2.5 and leave
  the probe table unchanged. Widening τ to [0.8, 1.2] s cannot raise a minimum.
- Compare two executions of the compiled Rust example `pilot_shared_nuisance`
  byte for byte. On a second host require identical enclosures and decisions
  and the stated tolerances for grid and probe values.

The targets were specified in N25e-40 before this registration. An earlier
Python port evaluated the fixture. Tests of an unregistered Rust draft
also ran before this freeze and failed the widened-τ check. Those exploratory
runs supply no recorded result. The register starts with zero results.
Only post-registration Rust runs may supply `fixtures/augur/pad-relaxation/truth.json`,
its SHA-256 pin, `docs/pilots/shared_nuisance.md`, the receipt and the
single appended result under this protocol's BLAKE3 digest. Record the
actual hosts, toolchains and commands. A pass concerns this stipulated
four-law fixture only. A fifth law can still reverse the choice.
