+++
[[row]]
id = "KA-300"
carrier = "N15a-09, N15a-12"
tests = ["frob-actuate::rows_inactive_inside_gap (N15a-09)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]

[[row]]
id = "KA-301"
carrier = "N15a-12"
tests = ["frob-conformance::expected_values (N15a-12)", "scripts/e2e/sinew_joint_rows.sh (N15a-12)"]
+++

# Backlash Unilateral Rows Inside the Gap and Slow Sinusoid

## Model

Backlash of total width $\beta$ between rotor coordinate $\theta$ (ratio $N$) and link coordinate $q$
is represented by the relative angle $\delta = \theta/N - q$ and two unilateral rows with gaps
$g_+ = \beta/2 - \delta \ge 0$ and $g_- = \beta/2 + \delta \ge 0$ (`N15a-09`).

## Hand Derivations

1. **Sub-gap reversal (KA-300):** When a motor reversal keeps $|\delta| < \beta/2$, both unilateral
   gaps remain strictly open ($g_+ > 0$, $g_- > 0$), so both tooth multipliers vanish and output
   motion is identically zero on the referee (within stated regularization on batched tiers).
2. **Slow sinusoid through gap $\beta$ (KA-301):** Reversing direction traverses $\beta$ of rotor
   angle (reflected to output) before the opposite flank engages, tracing an input–output
   hysteresis loop of horizontal width $\beta$. Tolerance: within $1\%$ (`GATE-SINEW-04`).

## Negative Control

Modelling backlash as a dead zone on the torque command (`N15a-12:mutant-backlash-deadzone`) fails
both the kinematic loop width and impact closure tests.
