#![forbid(unsafe_code)]

//! Exact backward belief-set observation-game solver for the three-tick docking mission
//! (`RC2-24`, `BD-129`, `NS-22`, `KA-023`, `KA-025`, `KA-026`, `KA-036`, `KA-098`,
//! `KA-099`, `KA-103`, `KA-105`, `KA-205`, `KA-224`).
//!
//! Carries sets of feasible commands backwards over belief sets as exact unions of rational
//! intervals (`RatIntervalSet`), never on a grid and never using floating point.
//! Depends only on `frob-core` (`Ratio`); never touches `frob-lemma` or `frob-cert` (Rule L-1).

use std::fmt::Write as _;

use frob_core::proof::Ratio;

use crate::SafeModeOutcome;
use crate::doc::{DockingSpec, MissionTemplate, QuantifierOrder};
use crate::rat::{
    RatError, RatInterval, RatIntervalSet, rat_abs, rat_add, rat_div, rat_inv, rat_midpoint,
    rat_mul, rat_neg, rat_sub,
};

/// Exact three-tick command trajectory for one world gain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorldTrajectory {
    pub gain: Ratio,
    pub commands: [Ratio; 3],
    pub reading_interval: [Ratio; 2],
    pub terminal_position: Ratio,
    pub terminal_velocity: Ratio,
}

/// One causal observation-feedback branch mapping readings `<= max_reading` (or all remaining
/// readings when `max_reading` is `None`) to tick-1 and tick-2 commands `[u_1, u_2]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ObservationBranch {
    pub max_reading: Option<Ratio>,
    pub commands: [Ratio; 2],
}

/// Exact 2-branch causal threshold policy matching the `frob-lemma` / `frob-cert`
/// `finite-game/1` profile (`three-tick-docking`). Present only when `|G| <= 2`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TwoBranchThreshold {
    pub threshold: Ratio,
    pub without_packet: [Ratio; 2],
    pub reading_le: [Ratio; 2],
    pub reading_gt: [Ratio; 2],
}

/// Exact causal policy witness for a winning docking cell.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingPolicyWitness {
    pub probe: Ratio,
    /// Complete ordered causal branch table covering every admitted world gain.
    pub branches: Vec<ObservationBranch>,
    /// Populated only for `|G| <= 2` where the `finite-game/1` two-branch threshold profile
    /// faithfully represents the entire policy.
    pub two_branch: Option<TwoBranchThreshold>,
    /// Exact winning probe set `W_0` at the representative point `(rep_u, rep_eps)`.
    pub winning_probe_set: RatIntervalSet,
    /// Exact uniform winning probe set `W_0(cell)` valid across every point in the cell
    /// (on open-upper `reading_error` cells like `[0, 5/16)`, strictly narrower than the
    /// midpoint set: `[5/8, 5/8]` rather than `(5/16, 5/8]`).
    pub uniform_winning_probe_set: RatIntervalSet,
    /// Per-world trajectories verified by exact three-tick replay.
    pub trajectories: Vec<WorldTrajectory>,
    /// Minimum strict separation margin between adjacent reading intervals at the
    /// representative point (when `|G| >= 2`).
    pub separation_margin: Option<Ratio>,
    /// Exact infimum of separation margin across the entire cell (when `|G| >= 2`):
    /// `min_i ((g_{i+1} - g_i) * |probe| - 2 * eps_hi)` (e.g. `0` on `[0, 5/16)` at `probe = 5/8`).
    pub uniform_separation_margin_inf: Option<Ratio>,
}

impl DockingPolicyWitness {
    /// Evaluate the emitted causal policy directly for a given tick-1 velocity reading.
    #[must_use]
    pub fn commands_for_reading(&self, reading: Ratio, packet_arrival_time: Ratio) -> [Ratio; 3] {
        let arrived_t1 = packet_arrival_time <= Ratio::one();
        let arrived_t2 = packet_arrival_time <= Ratio::from_int(2);
        if let Some(tb) = &self.two_branch {
            let obs = if reading <= tb.threshold {
                tb.reading_le
            } else {
                tb.reading_gt
            };
            return [
                self.probe,
                if arrived_t1 {
                    obs[0]
                } else {
                    tb.without_packet[0]
                },
                if arrived_t2 {
                    obs[1]
                } else {
                    tb.without_packet[1]
                },
            ];
        }
        let branch = self
            .branches
            .iter()
            .find(|b| b.max_reading.is_none_or(|cut| reading <= cut))
            .or_else(|| self.branches.last())
            .expect("non-empty observation branches");
        let fallback = self.branches[0].commands;
        [
            self.probe,
            if arrived_t1 {
                branch.commands[0]
            } else {
                fallback[0]
            },
            if arrived_t2 {
                branch.commands[1]
            } else {
                fallback[1]
            },
        ]
    }
}

/// Independently execute the emitted policy `wit` on every gain `g in gains` and every reading
/// endpoint (`g*p - eps`, `g*p`, `g*p + eps`), verifying `|u_k| <= command_bound` and exact
/// terminal docking `(x_3, v_3) == (1, 0)`.
pub fn verify_emitted_policy(
    gains: &[Ratio],
    command_bound: Ratio,
    reading_error: Ratio,
    packet_arrival_time: Ratio,
    wit: &DockingPolicyWitness,
) -> Result<(), String> {
    if gains.is_empty() {
        return Err("empty gain set".to_owned());
    }
    if wit.branches.is_empty() {
        return Err("emitted policy has no branches".to_owned());
    }
    if rat_abs(wit.probe).map_err(|e| e.to_string())? > command_bound {
        return Err(format!(
            "probe {} exceeds command_bound {command_bound}",
            wit.probe
        ));
    }
    let arrived_t1 = packet_arrival_time <= Ratio::one();
    let arrived_t2 = packet_arrival_time <= Ratio::from_int(2);
    for &g in gains {
        let v1 = rat_mul(g, wit.probe).map_err(|e| e.to_string())?;
        let r_lo = rat_sub(v1, reading_error).map_err(|e| e.to_string())?;
        let r_hi = rat_add(v1, reading_error).map_err(|e| e.to_string())?;
        for reading in [r_lo, v1, r_hi] {
            let cmds = wit.commands_for_reading(reading, packet_arrival_time);
            for (k, &u) in cmds.iter().enumerate() {
                if rat_abs(u).map_err(|e| e.to_string())? > command_bound {
                    return Err(format!(
                        "gain {g} reading {reading} tick {k} command {u} exceeds bound {command_bound}"
                    ));
                }
            }
            let (pos, vel) = replay_three_ticks(g, &cmds).map_err(|e| e.to_string())?;
            if pos != Ratio::one() || vel != Ratio::zero() {
                return Err(format!(
                    "emitted policy fails replay for gain {g} at reading {reading}: ended at ({pos}, {vel}), required (1, 0)"
                ));
            }
            // Also verify branch table agrees with two_branch when both are present.
            if wit.two_branch.is_some() {
                let b = wit
                    .branches
                    .iter()
                    .find(|b| b.max_reading.is_none_or(|cut| reading <= cut))
                    .ok_or_else(|| "branch table missing catch-all branch".to_owned())?;
                let fallback = wit.branches[0].commands;
                let branch_cmds = [
                    wit.probe,
                    if arrived_t1 {
                        b.commands[0]
                    } else {
                        fallback[0]
                    },
                    if arrived_t2 {
                        b.commands[1]
                    } else {
                        fallback[1]
                    },
                ];
                if branch_cmds != cmds {
                    return Err(format!(
                        "branch table disagrees with two_branch policy for gain {g} at reading {reading}"
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Exact uniform winning probe set `W_0(cell)` over a docking cell `command_bound_iv x reading_error_iv`.
///
/// A constant probe `p` must stay feasible at the tightest command bound `command_bound_iv.lo`
/// (even when `!command_bound_iv.lo_closed`) and strictly separate every adjacent gain pair across
/// all `eps in reading_error_iv`: when `reading_error_iv.hi_closed`, subtracts the closed aliasing
/// interval `[-2*eps_hi/dg, +2*eps_hi/dg]`; when `!reading_error_iv.hi_closed`, subtracts the open
/// interval `(-2*eps_hi/dg, +2*eps_hi/dg)` (e.g. `[5/8, 5/8]` on `[0, 5/16)` for `{1, 2}, U=3/4`).
pub fn uniform_winning_probe_set_for_cell(
    gains_unsorted: &[Ratio],
    command_bound_iv: RatInterval,
    reading_error_iv: RatInterval,
) -> Result<RatIntervalSet, RatError> {
    let mut gains = gains_unsorted.to_vec();
    gains.sort();
    gains.dedup();
    if gains.is_empty() {
        return Ok(RatIntervalSet::empty());
    }
    let mut joint: Option<RatInterval> = None;
    for &g in &gains {
        let Some(iv) = feasible_probe_interval_for_gain(g, command_bound_iv.lo)? else {
            return Ok(RatIntervalSet::empty());
        };
        joint = match joint {
            None => Some(iv),
            Some(cur) => match cur.intersect(iv) {
                Some(next) => Some(next),
                None => return Ok(RatIntervalSet::empty()),
            },
        };
    }
    let mut winning = RatIntervalSet::from_interval(joint.expect("nonempty gains"));
    if gains.len() < 2 {
        return Ok(winning);
    }
    let two_eps_hi = rat_add(reading_error_iv.hi, reading_error_iv.hi)?;
    for pair in gains.windows(2) {
        let dg = rat_sub(pair[1], pair[0])?;
        let cutoff = rat_div(two_eps_hi, dg)?;
        let neg_cutoff = rat_neg(cutoff)?;
        if let Some(alias_iv) = RatInterval::new(
            neg_cutoff,
            cutoff,
            reading_error_iv.hi_closed,
            reading_error_iv.hi_closed,
        ) {
            winning = winning.subtract_interval(alias_iv);
        }
    }
    Ok(winning)
}

/// Exact cell-wide infimum of the adjacent-gain reading separation margin for `probe`
/// across `reading_error <= reading_error_hi` (returns `None` when `|G| < 2`).
pub fn uniform_separation_margin_inf_for_cell(
    gains_unsorted: &[Ratio],
    probe: Ratio,
    reading_error_hi: Ratio,
) -> Result<Option<Ratio>, RatError> {
    let mut gains = gains_unsorted.to_vec();
    gains.sort();
    gains.dedup();
    if gains.len() < 2 {
        return Ok(None);
    }
    let abs_p = rat_abs(probe)?;
    let two_eps_hi = rat_add(reading_error_hi, reading_error_hi)?;
    let mut min_gap: Option<Ratio> = None;
    for pair in gains.windows(2) {
        let dg = rat_sub(pair[1], pair[0])?;
        let gap = rat_sub(rat_mul(dg, abs_p)?, two_eps_hi)?;
        min_gap = Some(match min_gap {
            Some(cur) => cur.min(gap),
            None => gap,
        });
    }
    Ok(min_gap)
}

/// Independently verify that `wit` docks every `g in gains` uniformly across the entire cell
/// `command_bound_iv x reading_error_iv` (including open upper `reading_error` limits and open
/// lower `command_bound` limits): every reachable command satisfies `|u_k| <= command_bound_iv.lo`
/// and every reachable reading in `[v1 - eps_hi, v1 + eps_hi]` (closed) or `(v1 - eps_hi, v1 + eps_hi)`
/// (open when `!reading_error_iv.hi_closed`) drives `(x_3, v_3) == (1, 0)`.
pub fn verify_emitted_policy_on_cell(
    gains: &[Ratio],
    command_bound_iv: RatInterval,
    reading_error_iv: RatInterval,
    packet_arrival_time: Ratio,
    wit: &DockingPolicyWitness,
) -> Result<(), String> {
    if gains.is_empty() {
        return Err("empty gain set".to_owned());
    }
    if wit.branches.is_empty() {
        return Err("emitted policy has no branches".to_owned());
    }
    let u_min = command_bound_iv.lo;
    if rat_abs(wit.probe).map_err(|e| e.to_string())? > u_min {
        return Err(format!(
            "probe {} exceeds cell minimum command_bound {u_min}",
            wit.probe
        ));
    }
    if let Some(tb) = &wit.two_branch {
        for (name, pair) in [
            ("without_packet", tb.without_packet),
            ("reading_le", tb.reading_le),
            ("reading_gt", tb.reading_gt),
        ] {
            for (k, u) in pair.into_iter().enumerate() {
                if rat_abs(u).map_err(|e| e.to_string())? > u_min {
                    return Err(format!(
                        "two_branch.{name}[{k}] command {u} exceeds cell minimum command_bound {u_min}"
                    ));
                }
            }
        }
    }
    if wit.branches.last().is_none_or(|b| b.max_reading.is_some()) {
        return Err("emitted policy branch table must end with a catch-all branch".to_owned());
    }
    let mut last_cut: Option<Ratio> = None;
    for (idx, branch) in wit.branches.iter().enumerate() {
        if let Some(cut) = branch.max_reading {
            if last_cut.is_some_and(|prev| cut <= prev) {
                return Err(format!(
                    "branch[{idx}] max_reading {cut} is not strictly increasing"
                ));
            }
            last_cut = Some(cut);
        } else if idx + 1 != wit.branches.len() {
            return Err(format!(
                "catch-all branch[{idx}] appears before end of branch table"
            ));
        }
    }
    let arrived_t1 = packet_arrival_time <= Ratio::one();
    let arrived_t2 = packet_arrival_time <= Ratio::from_int(2);
    let fallback = wit.branches[0].commands;
    let eps_hi = reading_error_iv.hi;
    let hi_closed = reading_error_iv.hi_closed;

    let check_cmds = |g: Ratio, cmds: &[Ratio; 3], label: &str| -> Result<(), String> {
        for (k, &u) in cmds.iter().enumerate() {
            if rat_abs(u).map_err(|e| e.to_string())? > u_min {
                return Err(format!(
                    "gain {g} {label} tick {k} command {u} exceeds cell minimum command_bound {u_min}"
                ));
            }
        }
        let (pos, vel) = replay_three_ticks(g, cmds).map_err(|e| e.to_string())?;
        if pos != Ratio::one() || vel != Ratio::zero() {
            return Err(format!(
                "emitted policy fails cell replay for gain {g} ({label}): ended at ({pos}, {vel}), required (1, 0)"
            ));
        }
        Ok(())
    };

    for &g in gains {
        let v1 = rat_mul(g, wit.probe).map_err(|e| e.to_string())?;
        let lo_r = rat_sub(v1, eps_hi).map_err(|e| e.to_string())?;
        let hi_r = rat_add(v1, eps_hi).map_err(|e| e.to_string())?;

        if let Some(tb) = &wit.two_branch {
            let le_reachable = if hi_closed {
                lo_r <= tb.threshold
            } else {
                lo_r < tb.threshold
            };
            let gt_reachable = hi_r > tb.threshold;
            for (lower, reachable, label) in [
                (true, le_reachable, "two_branch reading_le"),
                (false, gt_reachable, "two_branch reading_gt"),
            ] {
                if reachable {
                    let obs = if lower { tb.reading_le } else { tb.reading_gt };
                    let cmds = [
                        wit.probe,
                        if arrived_t1 {
                            obs[0]
                        } else {
                            tb.without_packet[0]
                        },
                        if arrived_t2 {
                            obs[1]
                        } else {
                            tb.without_packet[1]
                        },
                    ];
                    check_cmds(g, &cmds, label)?;
                }
            }
        }

        let mut prev_cut: Option<Ratio> = None;
        for (idx, branch) in wit.branches.iter().enumerate() {
            let above_prev = prev_cut.is_none_or(|c| hi_r > c);
            let below_cur = branch
                .max_reading
                .is_none_or(|c| if hi_closed { lo_r <= c } else { lo_r < c });
            if above_prev && below_cur {
                let cmds = [
                    wit.probe,
                    if arrived_t1 {
                        branch.commands[0]
                    } else {
                        fallback[0]
                    },
                    if arrived_t2 {
                        branch.commands[1]
                    } else {
                        fallback[1]
                    },
                ];
                check_cmds(g, &cmds, &format!("branch[{idx}]"))?;
            }
            prev_cut = branch.max_reading;
        }
    }
    Ok(())
}

/// Why no causal controller can dock the admitted world set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AliasReason {
    /// Packet arrives after decision `k = 1`, so `u_0` and `u_1` are shared across all worlds.
    LatePacket,
    /// Observations are merged into one indistinguishable symbol across all worlds.
    MergedObservations,
    /// Per-world feasible probe intervals have empty intersection (`I(g_a) ∩ I(g_b) = ∅`).
    EmptyProbeIntersection,
    /// For every feasible probe `p ∈ ⋂ I(g)`, reading intervals for `g_a` and `g_b` overlap
    /// (`|g_b - g_a| * |p| <= 2 * reading_error`).
    ObservationOverlap,
}

impl AliasReason {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LatePacket => "late-packet",
            Self::MergedObservations => "merged-observations",
            Self::EmptyProbeIntersection => "empty-probe-intersection",
            Self::ObservationOverlap => "observation-overlap",
        }
    }
}

/// Exact refutation witness for a losing docking cell (feeds `alias-pair` certificate).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingAliasRefutation {
    pub reason: AliasReason,
    pub gain_a: Ratio,
    pub gain_b: Ratio,
    /// Probe command `u_0` witnessing aliasing (maximizing `|p|` over `P` when `P != ∅`).
    pub witness_probe: Ratio,
    /// Shared reading `r*` lying in both worlds' reading intervals (when `P != ∅`).
    pub shared_reading: Ratio,
    pub reading_interval_a: [Ratio; 2],
    pub reading_interval_b: [Ratio; 2],
    /// Exact separation residual `(g_b - g_a) * |p*| - 2 * eps` (`<= 0` for overlap; `0` at strict boundary).
    pub separation_residual: Ratio,
    /// Exact infimum lower bound on worst-case rest-terminal position error `|x_3 - 1|` (in m)
    /// for the selected point `(U, eps, t_arr, merged)` and selected gain/pair `(gain_a, gain_b)`
    /// over all causal policies that satisfy `|u_k| <= U` and terminate at rest (`v_3 = 0`).
    ///
    /// Scoped to the fixed representative point and selected gain/pair (not a uniform bound over
    /// a wider parameter interval). When strictly separating approximate probes exist
    /// (`|p| in (2*eps/(g_b - g_a), U]`), exact docking `(x_3, v_3) = (1, 0)` can remain excluded
    /// even when this infimum is `0` (unattained).
    pub worst_case_position_error_lb_m: Ratio,
    /// Exact infimum lower bound on worst-case rest-terminal position error `|x_3 - 1|` (in m)
    /// across the entire cell interval (evaluated at the hardest endpoint: `interval.hi` for
    /// `command_bound` cells and `interval.lo` for `reading_error` cells). Always `<= worst_case_position_error_lb_m`.
    pub cell_worst_case_position_error_lb_m: Ratio,
    /// Human-readable explanation naming the two indistinguishable worlds.
    pub explanation: String,
}

/// Per-world witness used only under reversed quantifiers (`forall worlds exists policy`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PerWorldDockingWitness {
    pub trajectories: Vec<WorldTrajectory>,
}

/// Exact verdict for one point `(gains, U, eps, t_arr)`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DockingPointVerdict {
    Included(DockingPolicyWitness),
    IncludedPerWorld(PerWorldDockingWitness),
    Excluded(DockingAliasRefutation),
    Undecided { reason: String },
}

/// One cell of an exact docking parameter partition.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingCell {
    pub id: String,
    pub parameter: String,
    pub interval: RatInterval,
    /// Fixed point specification represented/evaluated for this cell.
    pub representative_u: Ratio,
    pub representative_eps: Ratio,
    pub packet_arrival_time: Ratio,
    pub gains: Vec<Ratio>,
    pub verdict: DockingPointVerdict,
}

/// Complete exact partition of a docking mission family.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DockingSolveResult {
    pub model: String,
    pub quantifiers: QuantifierOrder,
    pub quantifier_echo: String,
    pub included: Vec<DockingCell>,
    pub excluded: Vec<DockingCell>,
    pub undecided: Vec<DockingCell>,
    pub steps_used: usize,
    pub budget_exhausted: bool,
    pub safe_mode: Option<SafeModeOutcome>,
}

/// Per-world exact backward projection of `|u_k| <= U` and `(x_3, v_3) = (1, 0)` onto `u_0`.
///
/// Under `v[k+1] = v[k] + g*u[k]`, `x[k+1] = x[k] + v[k] + (1/2)*g*u[k]`:
/// `v[3] = 0 <=> u_0 + u_1 + u_2 = 0`,
/// `x[3] = 1 <=> g*(5/2*u_0 + 3/2*u_1 + 1/2*u_2) = 1 <=> 2*u_0 + u_1 = 1/g`,
/// hence `u_1 = 1/g - 2*u_0` and `u_2 = u_0 - 1/g`.
pub fn feasible_probe_interval_for_gain(
    gain: Ratio,
    command_bound: Ratio,
) -> Result<Option<RatInterval>, RatError> {
    let inv_g = rat_inv(gain)?;
    let two = Ratio::from_int(2);
    let neg_u = rat_neg(command_bound)?;

    // |u_0| <= U
    let i0 = RatInterval::closed(neg_u, command_bound).expect("U >= 0");
    // |1/g - 2*u_0| <= U  <=>  (1/g - U)/2 <= u_0 <= (1/g + U)/2
    let lo1 = rat_div(rat_sub(inv_g, command_bound)?, two)?;
    let hi1 = rat_div(rat_add(inv_g, command_bound)?, two)?;
    let Some(i1) = RatInterval::closed(lo1, hi1) else {
        return Ok(None);
    };
    // |u_0 - 1/g| <= U  <=>  1/g - U <= u_0 <= 1/g + U
    let lo2 = rat_sub(inv_g, command_bound)?;
    let hi2 = rat_add(inv_g, command_bound)?;
    let Some(i2) = RatInterval::closed(lo2, hi2) else {
        return Ok(None);
    };
    Ok(i0.intersect(i1).and_then(|iv| iv.intersect(i2)))
}

/// Exact three-tick commands `(u_0, u_1, u_2)` for a single gain `g` given first command `probe`.
pub fn exact_commands_for_gain(gain: Ratio, probe: Ratio) -> Result<[Ratio; 3], RatError> {
    let inv_g = rat_inv(gain)?;
    let two_p = rat_add(probe, probe)?;
    let u1 = rat_sub(inv_g, two_p)?;
    let u2 = rat_sub(probe, inv_g)?;
    Ok([probe, u1, u2])
}

/// Exact three-tick replay from `(x_0, v_0) = (0, 0)` returning `(x_3, v_3)`.
pub fn replay_three_ticks(gain: Ratio, cmds: &[Ratio; 3]) -> Result<(Ratio, Ratio), RatError> {
    let half = Ratio::new(1, 2).expect("constant");
    let mut x = Ratio::zero();
    let mut v = Ratio::zero();
    for &u in cmds {
        let acc = rat_mul(gain, u)?;
        let half_acc = rat_mul(acc, half)?;
        x = rat_add(x, rat_add(v, half_acc)?)?;
        v = rat_add(v, acc)?;
    }
    Ok((x, v))
}

/// Exact minimum rest-terminal (`v_3 = 0`) position error `|x_3 - 1|` (in m) for a single
/// positive gain `g` under `|u_k| <= command_bound`: `max(0, 1 - 2 * g * command_bound)`.
///
/// Under `v_3 = 0 <=> u_2 = -(u_0 + u_1)`, `x_3 = g * (2 * u_0 + u_1)` with
/// `2 * u_0 + u_1 in [-2 * U, 2 * U]` (attained at `(U, 0, -U)`).
pub fn rest_terminal_error_lb_single(gain: Ratio, command_bound: Ratio) -> Result<Ratio, RatError> {
    let two_u = rat_add(command_bound, command_bound)?;
    let max_x3 = rat_mul(gain, two_u)?;
    let err = rat_sub(Ratio::one(), max_x3)?;
    Ok(err.max(Ratio::zero()))
}

/// Exact infimum lower bound on worst-case rest-terminal (`v_3 = 0`) position error `|x_3 - 1|`
/// (in m) for a fixed two-gain subgame `{gain_a, gain_b}` at a single point
/// `(command_bound, reading_error, packet_arrival_time, merge_observations)`.
///
/// - When `gain_a == gain_b`, reduces to [`rest_terminal_error_lb_single`].
/// - When observations are merged, packets arrive after tick 1 (`t_arr > 1`), or no admissible
///   probe separates the pair (`(g_b - g_a) * U <= 2 * eps`), every causal policy must share
///   `(u_0, u_1)` across both worlds, giving `max((g_b - g_a) / (g_a + g_b), 1 - 2 * g_a * U)`.
/// - Otherwise (`0 <= p_sep = 2 * eps / (g_b - g_a) < U`), compares the best aliasing probe
///   `|p| <= p_sep` (`max((g_b - g_a) / (g_a + g_b), 1 - g_a * (U + p_sep))`) against the infimum
///   over strictly separating probes `p in (p_sep, U]`:
///   `E_sep(p) = max(0, 1 - g_a * (p + U), g_b * (2 * p - U) - 1)`, minimized on `[p_sep, U]` at
///   `p_clamp = clamp((2 + (g_b - g_a) * U) / (g_a + 2 * g_b), p_sep, U)`.
///   Negative separating probes `p in [-U, -p_sep)` never improve on `min(lb_alias, lb_sep)`.
pub fn rest_terminal_error_lb_pair(
    gain_a: Ratio,
    gain_b: Ratio,
    command_bound: Ratio,
    reading_error: Ratio,
    packet_arrival_time: Ratio,
    merge_observations: bool,
) -> Result<Ratio, RatError> {
    if gain_a == gain_b {
        return rest_terminal_error_lb_single(gain_a, command_bound);
    }
    let (ga, gb) = if gain_a < gain_b {
        (gain_a, gain_b)
    } else {
        (gain_b, gain_a)
    };
    let dg = rat_sub(gb, ga)?;
    let sum_g = rat_add(ga, gb)?;
    let shared_unconstrained = rat_div(dg, sum_g)?;

    let two_eps = rat_add(reading_error, reading_error)?;
    let max_sep_lhs = rat_mul(dg, command_bound)?;
    if merge_observations || packet_arrival_time > Ratio::one() || max_sep_lhs <= two_eps {
        let two_u = rat_add(command_bound, command_bound)?;
        let cap_lb = rat_sub(Ratio::one(), rat_mul(ga, two_u)?)?;
        return Ok(shared_unconstrained.max(cap_lb));
    }

    // Strictly separating approximate probes exist: `0 <= p_sep = 2 * eps / (gb - ga) < U`.
    let p_sep = rat_div(two_eps, dg)?;

    // Best aliasing probe `|p| <= p_sep`: shared `s in [-(U + p_sep), U + p_sep]`.
    let s_alias_max = rat_add(command_bound, p_sep)?;
    let alias_cap_lb = rat_sub(Ratio::one(), rat_mul(ga, s_alias_max)?)?;
    let lb_alias = shared_unconstrained.max(alias_cap_lb);

    // Infimum over strictly separating probes `p in (p_sep, U]`:
    // `E_sep(p) = max(0, 1 - ga * (p + U), gb * (2 * p - U) - 1)`.
    let two = Ratio::from_int(2);
    let p_star_num = rat_add(two, max_sep_lhs)?;
    let p_star_den = rat_add(ga, rat_add(gb, gb)?)?;
    let p_star = rat_div(p_star_num, p_star_den)?;
    let p_clamp = p_star.max(p_sep).min(command_bound);

    let f_dec = rat_sub(Ratio::one(), rat_mul(ga, rat_add(p_clamp, command_bound)?)?)?;
    let f_inc = rat_sub(
        rat_mul(gb, rat_sub(rat_add(p_clamp, p_clamp)?, command_bound)?)?,
        Ratio::one(),
    )?;
    let lb_sep = Ratio::zero().max(f_dec).max(f_inc);

    Ok(lb_alias.min(lb_sep))
}

fn consume_step(steps_used: &mut usize, budget: Option<usize>) -> bool {
    if let Some(limit) = budget
        && *steps_used >= limit
    {
        return false;
    }
    *steps_used += 1;
    true
}

/// Solve a single fixed docking game point by exact backward belief-set interval reachability.
#[allow(clippy::too_many_arguments)]
pub fn solve_docking_point(
    gains_unsorted: &[Ratio],
    command_bound: Ratio,
    reading_error: Ratio,
    packet_arrival_time: Ratio,
    merge_observations: bool,
    quantifiers: QuantifierOrder,
    steps_used: &mut usize,
    budget: Option<usize>,
) -> Result<DockingPointVerdict, RatError> {
    let mut gains = gains_unsorted.to_vec();
    gains.sort();
    gains.dedup();
    if gains.is_empty() {
        return Ok(DockingPointVerdict::Undecided {
            reason: "empty gain set".to_owned(),
        });
    }

    // Step 1 (Tick 2 -> Tick 1 -> Tick 0 per-world backward interval projection).
    let mut per_world_intervals: Vec<(Ratio, Option<RatInterval>)> =
        Vec::with_capacity(gains.len());
    for &g in &gains {
        if !consume_step(steps_used, budget) {
            return Ok(DockingPointVerdict::Undecided {
                reason: "step budget exhausted during per-world backward reachability".to_owned(),
            });
        }
        per_world_intervals.push((g, feasible_probe_interval_for_gain(g, command_bound)?));
    }

    // Reversed quantifiers: `forall worlds exists policy` (each world solved independently).
    if quantifiers == QuantifierOrder::PerWorldExists {
        let mut trajectories = Vec::with_capacity(gains.len());
        for &(g, iv_opt) in &per_world_intervals {
            let Some(iv) = iv_opt else {
                let lb = rest_terminal_error_lb_single(g, command_bound)?;
                return Ok(DockingPointVerdict::Excluded(DockingAliasRefutation {
                    reason: AliasReason::EmptyProbeIntersection,
                    gain_a: g,
                    gain_b: g,
                    witness_probe: Ratio::zero(),
                    shared_reading: Ratio::zero(),
                    reading_interval_a: [Ratio::zero(), Ratio::zero()],
                    reading_interval_b: [Ratio::zero(), Ratio::zero()],
                    separation_residual: Ratio::zero(),
                    worst_case_position_error_lb_m: lb,
                    cell_worst_case_position_error_lb_m: lb,
                    explanation: format!(
                        "world gain {g} alone has no exact three-tick docking sequence within |u| <= {command_bound}; at point (U={command_bound}, eps={reading_error}) rest-terminal position error is at least {lb} m"
                    ),
                }));
            };
            let probe = iv.pick_point(iv.lo > Ratio::zero())?;
            let cmds = exact_commands_for_gain(g, probe)?;
            let (pos, vel) = replay_three_ticks(g, &cmds)?;
            let v1 = rat_mul(g, probe)?;
            let r_lo = rat_sub(v1, reading_error)?;
            let r_hi = rat_add(v1, reading_error)?;
            trajectories.push(WorldTrajectory {
                gain: g,
                commands: cmds,
                reading_interval: [r_lo, r_hi],
                terminal_position: pos,
                terminal_velocity: vel,
            });
        }
        return Ok(DockingPointVerdict::IncludedPerWorld(
            PerWorldDockingWitness { trajectories },
        ));
    }

    // Joint quantifiers: `exists causal policy forall worlds`.
    // Intersect per-world probe intervals to form the joint feasible probe set `P = ⋂ I(g)`.
    let mut joint_probe_opt: Option<RatInterval> = None;
    let mut first_feasible_gain: Option<(Ratio, RatInterval)> = None;
    for &(g, iv_opt) in &per_world_intervals {
        let Some(iv) = iv_opt else {
            let other = gains.iter().copied().find(|&x| x != g).unwrap_or(g);
            let (ga, gb) = if g <= other { (g, other) } else { (other, g) };
            let lb = rest_terminal_error_lb_pair(
                ga,
                gb,
                command_bound,
                reading_error,
                packet_arrival_time,
                merge_observations,
            )?;
            let explanation = if ga == gb {
                format!(
                    "world gain {g} has no exact three-tick docking sequence within |u| <= {command_bound}; at point (U={command_bound}, eps={reading_error}) rest-terminal position error is at least {lb} m"
                )
            } else {
                format!(
                    "world gain {g} has no exact three-tick docking probe within |u| <= {command_bound}; for selected pair ({ga}, {gb}) at point (U={command_bound}, eps={reading_error}) rest-terminal position error infimum is {lb} m"
                )
            };
            return Ok(DockingPointVerdict::Excluded(DockingAliasRefutation {
                reason: AliasReason::EmptyProbeIntersection,
                gain_a: ga,
                gain_b: gb,
                witness_probe: Ratio::zero(),
                shared_reading: Ratio::zero(),
                reading_interval_a: [Ratio::zero(), Ratio::zero()],
                reading_interval_b: [Ratio::zero(), Ratio::zero()],
                separation_residual: Ratio::zero(),
                worst_case_position_error_lb_m: lb,
                cell_worst_case_position_error_lb_m: lb,
                explanation,
            }));
        };
        joint_probe_opt = match joint_probe_opt {
            None => {
                first_feasible_gain = Some((g, iv));
                Some(iv)
            }
            Some(cur) => match cur.intersect(iv) {
                Some(next) => Some(next),
                None => {
                    // Find an explicit prior gain whose probe interval is disjoint from `iv`.
                    let conflict_g = per_world_intervals
                        .iter()
                        .find_map(|&(pg, piv)| {
                            if pg < g && piv.is_some_and(|p| p.intersect(iv).is_none()) {
                                Some(pg)
                            } else {
                                None
                            }
                        })
                        .unwrap_or_else(|| first_feasible_gain.map_or(g, |(fg, _)| fg));
                    let (ga, gb) = if conflict_g <= g {
                        (conflict_g, g)
                    } else {
                        (g, conflict_g)
                    };
                    let lb = rest_terminal_error_lb_pair(
                        ga,
                        gb,
                        command_bound,
                        reading_error,
                        packet_arrival_time,
                        merge_observations,
                    )?;
                    return Ok(DockingPointVerdict::Excluded(DockingAliasRefutation {
                        reason: AliasReason::EmptyProbeIntersection,
                        gain_a: ga,
                        gain_b: gb,
                        witness_probe: Ratio::zero(),
                        shared_reading: Ratio::zero(),
                        reading_interval_a: [Ratio::zero(), Ratio::zero()],
                        reading_interval_b: [Ratio::zero(), Ratio::zero()],
                        separation_residual: Ratio::zero(),
                        worst_case_position_error_lb_m: lb,
                        cell_worst_case_position_error_lb_m: lb,
                        explanation: format!(
                            "no shared exact-docking probe u_0 satisfies |u_k| <= {command_bound} simultaneously for gains {ga} and {gb}; for selected pair ({ga}, {gb}) at point (U={command_bound}, eps={reading_error}) rest-terminal position error infimum is {lb} m"
                        ),
                    }));
                }
            },
        };
    }

    let joint_probe = joint_probe_opt.expect("non-empty gain set");

    // Singleton world set: no observation separation required; open-loop succeeds.
    if gains.len() == 1 {
        let g = gains[0];
        let probe = joint_probe.pick_point(joint_probe.lo > Ratio::zero())?;
        let cmds = exact_commands_for_gain(g, probe)?;
        let (pos, vel) = replay_three_ticks(g, &cmds)?;
        let v1 = rat_mul(g, probe)?;
        let r_lo = rat_sub(v1, reading_error)?;
        let r_hi = rat_add(v1, reading_error)?;
        let tail = [cmds[1], cmds[2]];
        let wit = DockingPolicyWitness {
            probe,
            branches: vec![ObservationBranch {
                max_reading: None,
                commands: tail,
            }],
            two_branch: Some(TwoBranchThreshold {
                threshold: v1,
                without_packet: tail,
                reading_le: tail,
                reading_gt: tail,
            }),
            winning_probe_set: RatIntervalSet::from_interval(joint_probe),
            uniform_winning_probe_set: RatIntervalSet::from_interval(joint_probe),
            trajectories: vec![WorldTrajectory {
                gain: g,
                commands: cmds,
                reading_interval: [r_lo, r_hi],
                terminal_position: pos,
                terminal_velocity: vel,
            }],
            separation_margin: None,
            uniform_separation_margin_inf: None,
        };
        if let Err(reason) = verify_emitted_policy(
            &gains,
            command_bound,
            reading_error,
            packet_arrival_time,
            &wit,
        ) {
            return Ok(DockingPointVerdict::Undecided { reason });
        }
        return Ok(DockingPointVerdict::Included(wit));
    }

    // Multiple distinct gains: pick sharpest (closest) adjacent pair `(ga, gb)` for refutations.
    let (tight_a, tight_b) = closest_gain_pair(&gains)?;
    let max_probe_pt = if rat_abs(joint_probe.hi)? >= rat_abs(joint_probe.lo)? {
        joint_probe.hi
    } else {
        joint_probe.lo
    };

    // Check observation merging (negative control) or late packet arrival (`t_arr > 1`).
    // Because `2*u_0 + u_1 = 1/g` is fixed before decision 2, any packet arriving after decision 1
    // leaves belief `B_1 = G` unsplit, so no causal controller can dock two distinct gains.
    if merge_observations || packet_arrival_time > Ratio::one() {
        let reason = if merge_observations {
            AliasReason::MergedObservations
        } else {
            AliasReason::LatePacket
        };
        let (ra, rb, shared) = if merge_observations {
            let merged = rat_midpoint(
                rat_mul(tight_a, max_probe_pt)?,
                rat_mul(tight_b, max_probe_pt)?,
            )?;
            ([merged, merged], [merged, merged], merged)
        } else {
            let va = rat_mul(tight_a, max_probe_pt)?;
            let vb = rat_mul(tight_b, max_probe_pt)?;
            let ra = [rat_sub(va, reading_error)?, rat_add(va, reading_error)?];
            let rb = [rat_sub(vb, reading_error)?, rat_add(vb, reading_error)?];
            (ra, rb, rat_midpoint(va, vb)?)
        };
        let lb = rest_terminal_error_lb_pair(
            tight_a,
            tight_b,
            command_bound,
            reading_error,
            packet_arrival_time,
            merge_observations,
        )?;
        let explanation = if merge_observations {
            format!(
                "merged observations erase the velocity distinction between gains {tight_a} and {tight_b}; for selected pair ({tight_a}, {tight_b}) at point (U={command_bound}, eps={reading_error}) worst-case rest-terminal position error is at least {lb} m"
            )
        } else {
            format!(
                "packet arrives at t={packet_arrival_time} > 1 (after decision 1), so gains {tight_a} and {tight_b} share identical pre-decision-1 histories and cannot both satisfy 2*u_0 + u_1 = 1/g; for selected pair ({tight_a}, {tight_b}) at point (U={command_bound}, eps={reading_error}) worst-case rest-terminal position error is at least {lb} m"
            )
        };
        return Ok(DockingPointVerdict::Excluded(DockingAliasRefutation {
            reason,
            gain_a: tight_a,
            gain_b: tight_b,
            witness_probe: max_probe_pt,
            shared_reading: shared,
            reading_interval_a: ra,
            reading_interval_b: rb,
            separation_residual: Ratio::zero(),
            worst_case_position_error_lb_m: lb,
            cell_worst_case_position_error_lb_m: lb,
            explanation,
        }));
    }

    // Backward belief-set separation step at tick 1 (`t_arr <= 1`):
    // Subtract every exact closed aliasing interval `[-2*eps/(g_{i+1}-g_i), +2*eps/(g_{i+1}-g_i)]`
    // from `W_0 = P`.
    let mut winning_set = RatIntervalSet::from_interval(joint_probe);
    let two_eps = rat_add(reading_error, reading_error)?;
    for pair in gains.windows(2) {
        if !consume_step(steps_used, budget) {
            return Ok(DockingPointVerdict::Undecided {
                reason: "step budget exhausted during belief-set separation".to_owned(),
            });
        }
        let ga = pair[0];
        let gb = pair[1];
        let dg = rat_sub(gb, ga)?;
        let cutoff = rat_div(two_eps, dg)?;
        let neg_cutoff = rat_neg(cutoff)?;
        let alias_iv = RatInterval::closed(neg_cutoff, cutoff).expect("cutoff >= 0");
        winning_set = winning_set.subtract_interval(alias_iv);
    }

    if winning_set.is_empty() {
        let dg = rat_sub(tight_b, tight_a)?;
        let residual = rat_sub(rat_mul(dg, rat_abs(max_probe_pt)?)?, two_eps)?;
        let va = rat_mul(tight_a, max_probe_pt)?;
        let vb = rat_mul(tight_b, max_probe_pt)?;
        let ra = [rat_sub(va, reading_error)?, rat_add(va, reading_error)?];
        let rb = [rat_sub(vb, reading_error)?, rat_add(vb, reading_error)?];
        let overlap_lo = ra[0].max(rb[0]);
        let overlap_hi = ra[1].min(rb[1]);
        let shared = rat_midpoint(overlap_lo, overlap_hi)?;
        let lb = rest_terminal_error_lb_pair(
            tight_a,
            tight_b,
            command_bound,
            reading_error,
            packet_arrival_time,
            merge_observations,
        )?;
        let explanation = format!(
            "gains {tight_a} and {tight_b} alias at error radius {reading_error} across every exact-docking probe in {}: at probe {max_probe_pt} reading {shared} lies in both [{}, {}] and [{}, {}] (separation residual {residual} <= 0; for selected pair ({tight_a}, {tight_b}) at point (U={command_bound}, eps={reading_error}) rest-terminal position error infimum is {lb} m)",
            joint_probe.bracket_string(),
            ra[0],
            ra[1],
            rb[0],
            rb[1]
        );
        return Ok(DockingPointVerdict::Excluded(DockingAliasRefutation {
            reason: AliasReason::ObservationOverlap,
            gain_a: tight_a,
            gain_b: tight_b,
            witness_probe: max_probe_pt,
            shared_reading: shared,
            reading_interval_a: ra,
            reading_interval_b: rb,
            separation_residual: residual,
            worst_case_position_error_lb_m: lb,
            cell_worst_case_position_error_lb_m: lb,
            explanation,
        }));
    }

    // Winning set `W_0` is nonempty: pick an exact canonical rational probe `p* ∈ W_0`.
    // When `reading_error == 0`, preferring the closed positive lower endpoint produces the
    // exact canonical KA-023 probe `p* = 1/4` for `U = 3/4, G = {1, 2}`; when `reading_error > 0`,
    // preferring max `|p|` maximizes separation margin (e.g. `p* = 5/8` for `U = 3/4, eps = 1/4`).
    let prefer_lower = reading_error.is_zero();
    let probe = winning_set
        .pick_point(prefer_lower)?
        .expect("nonempty winning set");

    let mut trajectories = Vec::with_capacity(gains.len());
    for &g in &gains {
        let cmds = exact_commands_for_gain(g, probe)?;
        let (pos, vel) = replay_three_ticks(g, &cmds)?;
        let v1 = rat_mul(g, probe)?;
        trajectories.push(WorldTrajectory {
            gain: g,
            commands: cmds,
            reading_interval: [rat_sub(v1, reading_error)?, rat_add(v1, reading_error)?],
            terminal_position: pos,
            terminal_velocity: vel,
        });
    }

    // Build exact ordered multi-branch causal policy over all sorted reading intervals.
    // Sort by true reading `g * probe` so negative probes still route cleanly.
    let mut by_reading = trajectories.clone();
    by_reading.sort_by_key(|t| t.reading_interval[0]);

    let mut min_margin: Option<Ratio> = None;
    let mut branches = Vec::with_capacity(by_reading.len());
    for (idx, traj) in by_reading.iter().enumerate() {
        let max_reading = if idx + 1 < by_reading.len() {
            let next = &by_reading[idx + 1];
            let gap = rat_sub(next.reading_interval[0], traj.reading_interval[1])?;
            min_margin = Some(match min_margin {
                Some(m) => m.min(gap),
                None => gap,
            });
            Some(rat_midpoint(
                traj.reading_interval[1],
                next.reading_interval[0],
            )?)
        } else {
            None
        };
        branches.push(ObservationBranch {
            max_reading,
            commands: [traj.commands[1], traj.commands[2]],
        });
    }

    // Only publish a 2-branch `finite-game/1` threshold witness when `|G| <= 2`.
    // For `|G| >= 3`, distinct gains require `|G|` distinct tails, so a 2-branch threshold
    // policy is provably impossible by pigeonhole principle and must never be fabricated.
    let two_branch = if by_reading.len() == 2 {
        let threshold = branches[0].max_reading.expect("2-branch cut");
        Some(TwoBranchThreshold {
            threshold,
            without_packet: [Ratio::zero(), Ratio::zero()],
            reading_le: branches[0].commands,
            reading_gt: branches[1].commands,
        })
    } else {
        None
    };

    let wit = DockingPolicyWitness {
        probe,
        branches,
        two_branch,
        uniform_winning_probe_set: winning_set.clone(),
        winning_probe_set: winning_set,
        trajectories,
        separation_margin: min_margin,
        uniform_separation_margin_inf: min_margin,
    };
    if let Err(reason) = verify_emitted_policy(
        &gains,
        command_bound,
        reading_error,
        packet_arrival_time,
        &wit,
    ) {
        return Ok(DockingPointVerdict::Undecided { reason });
    }
    Ok(DockingPointVerdict::Included(wit))
}

fn closest_gain_pair(sorted_gains: &[Ratio]) -> Result<(Ratio, Ratio), RatError> {
    let mut best = (sorted_gains[0], sorted_gains[1]);
    let mut best_gap = rat_sub(best.1, best.0)?;
    for w in sorted_gains.windows(2) {
        let gap = rat_sub(w[1], w[0])?;
        if gap < best_gap {
            best_gap = gap;
            best = (w[0], w[1]);
        }
    }
    Ok(best)
}

/// Exact critical error threshold `eps* = min_i(g_{i+1} - g_i) * max_{p in P(U)} |p| / 2`.
/// Strict separation holds iff `eps < eps*`; exclusion holds iff `eps >= eps*`.
pub fn exact_docking_error_threshold(
    gains_unsorted: &[Ratio],
    command_bound: Ratio,
) -> Result<Option<Ratio>, RatError> {
    let mut gains = gains_unsorted.to_vec();
    gains.sort();
    gains.dedup();
    if gains.len() < 2 {
        return Ok(None);
    }
    let mut joint: Option<RatInterval> = None;
    for &g in &gains {
        let Some(iv) = feasible_probe_interval_for_gain(g, command_bound)? else {
            return Ok(None);
        };
        joint = match joint {
            None => Some(iv),
            Some(cur) => match cur.intersect(iv) {
                Some(next) => Some(next),
                None => return Ok(None),
            },
        };
    }
    let joint = joint.expect("nonempty");
    let max_p = rat_abs(joint.lo)?.max(rat_abs(joint.hi)?);
    let (ga, gb) = closest_gain_pair(&gains)?;
    let dg = rat_sub(gb, ga)?;
    Ok(Some(rat_div(rat_mul(dg, max_p)?, Ratio::from_int(2))?))
}

/// Solve a full docking mission specification (fixed point OR parameter range in `reading_error`
/// or `command_bound`), partitioning the family into exact certified Included / Excluded /
/// Undecided cells with explicit open/closed boundaries.
pub fn solve_docking_family(
    spec: &DockingSpec,
    quantifiers: QuantifierOrder,
    budget_steps: Option<usize>,
) -> Result<DockingSolveResult, RatError> {
    let mut steps_used = 0usize;
    let mut included = Vec::new();
    let mut excluded = Vec::new();
    let mut undecided = Vec::new();
    let mut budget_exhausted = false;

    let mut gains = spec.gains.clone();
    gains.sort();
    gains.dedup();

    let merge_observations = spec.merge_observations;
    let push_cell = |mut cell: DockingCell,
                     inc: &mut Vec<DockingCell>,
                     exc: &mut Vec<DockingCell>,
                     und: &mut Vec<DockingCell>,
                     exhausted: &mut bool|
     -> Result<(), RatError> {
        if !cell.interval.is_point() {
            let (u_iv, eps_iv) = if cell.parameter == "command_bound" {
                (cell.interval, RatInterval::point(cell.representative_eps))
            } else {
                (RatInterval::point(cell.representative_u), cell.interval)
            };
            let mut downgrade_reason: Option<String> = None;
            match &mut cell.verdict {
                DockingPointVerdict::Included(wit) => {
                    wit.uniform_winning_probe_set =
                        uniform_winning_probe_set_for_cell(&cell.gains, u_iv, eps_iv)?;
                    wit.uniform_separation_margin_inf =
                        uniform_separation_margin_inf_for_cell(&cell.gains, wit.probe, eps_iv.hi)?;
                    if let Err(reason) = verify_emitted_policy_on_cell(
                        &cell.gains,
                        u_iv,
                        eps_iv,
                        cell.packet_arrival_time,
                        wit,
                    ) {
                        downgrade_reason = Some(reason);
                    }
                }
                DockingPointVerdict::Excluded(refut) => {
                    refut.cell_worst_case_position_error_lb_m = rest_terminal_error_lb_pair(
                        refut.gain_a,
                        refut.gain_b,
                        u_iv.hi,
                        eps_iv.lo,
                        cell.packet_arrival_time,
                        merge_observations,
                    )?;
                    let _ = write!(
                        refut.explanation,
                        " (representative point only, not a uniform numeric bound across {})",
                        cell.interval.bracket_string()
                    );
                }
                DockingPointVerdict::IncludedPerWorld(_)
                | DockingPointVerdict::Undecided { .. } => {}
            }
            if let Some(reason) = downgrade_reason {
                cell.verdict = DockingPointVerdict::Undecided { reason };
            }
        }
        match &cell.verdict {
            DockingPointVerdict::Included(_) | DockingPointVerdict::IncludedPerWorld(_) => {
                inc.push(cell);
            }
            DockingPointVerdict::Excluded(_) => exc.push(cell),
            DockingPointVerdict::Undecided { .. } => {
                *exhausted = true;
                und.push(cell);
            }
        }
        Ok(())
    };

    if spec.reading_error.is_point() && spec.command_bound.is_point() {
        let u = spec.command_bound.lo;
        let eps = spec.reading_error.lo;
        let verdict = solve_docking_point(
            &gains,
            u,
            eps,
            spec.packet_arrival_time,
            spec.merge_observations,
            quantifiers,
            &mut steps_used,
            budget_steps,
        )?;
        push_cell(
            DockingCell {
                id: "dock-0".to_owned(),
                parameter: "reading_error".to_owned(),
                interval: RatInterval::point(eps),
                representative_u: u,
                representative_eps: eps,
                packet_arrival_time: spec.packet_arrival_time,
                gains,
                verdict,
            },
            &mut included,
            &mut excluded,
            &mut undecided,
            &mut budget_exhausted,
        )?;
    } else if !spec.reading_error.is_point() {
        // Exact parametric split over `reading_error in [eps_lo, eps_hi]` at fixed `U`.
        let u = spec.command_bound.lo;
        let range = spec.reading_error.as_closed_interval();
        if quantifiers == QuantifierOrder::PerWorldExists
            || gains.len() == 1
            || spec.merge_observations
            || spec.packet_arrival_time > Ratio::one()
        {
            // By polarity (KA-103): exclusion is hardest at `range.lo`, inclusion at `range.hi`.
            let rep_eps = if quantifiers == QuantifierOrder::JointForAllWorlds
                && gains.len() >= 2
                && (spec.merge_observations || spec.packet_arrival_time > Ratio::one())
            {
                range.lo
            } else {
                range.hi
            };
            let verdict = solve_docking_point(
                &gains,
                u,
                rep_eps,
                spec.packet_arrival_time,
                spec.merge_observations,
                quantifiers,
                &mut steps_used,
                budget_steps,
            )?;
            push_cell(
                DockingCell {
                    id: "dock-eps-0".to_owned(),
                    parameter: "reading_error".to_owned(),
                    interval: range,
                    representative_u: u,
                    representative_eps: rep_eps,
                    packet_arrival_time: spec.packet_arrival_time,
                    gains,
                    verdict,
                },
                &mut included,
                &mut excluded,
                &mut undecided,
                &mut budget_exhausted,
            )?;
        } else if let Some(eps_star) = exact_docking_error_threshold(&gains, u)? {
            // Included on `[eps_lo, eps_star)` (strictly open at `eps_star`!),
            // Excluded on `[eps_star, eps_hi]` (closed at `eps_star`!).
            if let Some(inc_iv) =
                RatInterval::new(range.lo, eps_star, true, false).and_then(|iv| iv.intersect(range))
            {
                // By polarity (KA-103), inclusion is hardest at the largest `eps`: pick upper
                // closed endpoint (or interior midpoint > 0 on an open upper boundary) so the
                // emitted policy dominates the entire included interval.
                let rep_eps = inc_iv.pick_point(false)?;
                let verdict = solve_docking_point(
                    &gains,
                    u,
                    rep_eps,
                    spec.packet_arrival_time,
                    spec.merge_observations,
                    quantifiers,
                    &mut steps_used,
                    budget_steps,
                )?;
                push_cell(
                    DockingCell {
                        id: "dock-eps-included".to_owned(),
                        parameter: "reading_error".to_owned(),
                        interval: inc_iv,
                        representative_u: u,
                        representative_eps: rep_eps,
                        packet_arrival_time: spec.packet_arrival_time,
                        gains: gains.clone(),
                        verdict,
                    },
                    &mut included,
                    &mut excluded,
                    &mut undecided,
                    &mut budget_exhausted,
                )?;
            }
            if let Some(exc_iv) =
                RatInterval::new(eps_star, range.hi, true, true).and_then(|iv| iv.intersect(range))
            {
                let rep_eps = exc_iv.lo;
                let verdict = solve_docking_point(
                    &gains,
                    u,
                    rep_eps,
                    spec.packet_arrival_time,
                    spec.merge_observations,
                    quantifiers,
                    &mut steps_used,
                    budget_steps,
                )?;
                push_cell(
                    DockingCell {
                        id: "dock-eps-excluded".to_owned(),
                        parameter: "reading_error".to_owned(),
                        interval: exc_iv,
                        representative_u: u,
                        representative_eps: rep_eps,
                        packet_arrival_time: spec.packet_arrival_time,
                        gains,
                        verdict,
                    },
                    &mut included,
                    &mut excluded,
                    &mut undecided,
                    &mut budget_exhausted,
                )?;
            }
        } else {
            let verdict = solve_docking_point(
                &gains,
                u,
                range.lo,
                spec.packet_arrival_time,
                spec.merge_observations,
                quantifiers,
                &mut steps_used,
                budget_steps,
            )?;
            push_cell(
                DockingCell {
                    id: "dock-eps-excluded".to_owned(),
                    parameter: "reading_error".to_owned(),
                    interval: range,
                    representative_u: u,
                    representative_eps: range.lo,
                    packet_arrival_time: spec.packet_arrival_time,
                    gains,
                    verdict,
                },
                &mut included,
                &mut excluded,
                &mut undecided,
                &mut budget_exhausted,
            )?;
        }
    } else {
        // Exact parametric split over `command_bound in [u_lo, u_hi]` at fixed `eps`.
        // Since feasible probe intervals `I(g, U)` grow monotonically with `U`, feasibility is
        // upward-closed in `U`: compute the exact threshold `U*` covering singletons (`1/(2*g)`),
        // multi-gain nonemptiness (`max(1/(2*g_min), (2/g_min - 1/g_max)/3)`), strict observation
        // separation (`max(2*eps/dg, 4*eps/dg - 1/g_max)`), late/merged channels, and quantifiers.
        let eps = spec.reading_error.lo;
        let range = spec.command_bound.as_closed_interval();
        if quantifiers == QuantifierOrder::JointForAllWorlds
            && gains.len() >= 2
            && (spec.merge_observations || spec.packet_arrival_time > Ratio::one())
        {
            // Every U in range is excluded; certify at hardest U (`range.hi`).
            let rep_u = range.hi;
            let verdict = solve_docking_point(
                &gains,
                rep_u,
                eps,
                spec.packet_arrival_time,
                spec.merge_observations,
                quantifiers,
                &mut steps_used,
                budget_steps,
            )?;
            push_cell(
                DockingCell {
                    id: "dock-u-excluded".to_owned(),
                    parameter: "command_bound".to_owned(),
                    interval: range,
                    representative_u: rep_u,
                    representative_eps: eps,
                    packet_arrival_time: spec.packet_arrival_time,
                    gains,
                    verdict,
                },
                &mut included,
                &mut excluded,
                &mut undecided,
                &mut budget_exhausted,
            )?;
        } else {
            let (threshold_u, exc_closed_at_threshold) =
                exact_command_bound_threshold(&gains, eps, quantifiers)?;
            // Excluded on `(-inf, threshold_u]` (closed if strict separation fails at `U*`,
            // open if feasibility starts closed at `U* = U_nonempty`).
            let exc_iv_opt = if threshold_u < range.lo
                || (threshold_u == range.lo && !exc_closed_at_threshold)
            {
                None
            } else if threshold_u > range.hi {
                Some(range)
            } else {
                RatInterval::new(range.lo, threshold_u, true, exc_closed_at_threshold)
                    .and_then(|iv| iv.intersect(range))
            };
            // Included on `[threshold_u, +inf)` (open if strict separation fails at `U*`,
            // closed if feasibility starts closed at `U* = U_nonempty`).
            let inc_iv_opt =
                if threshold_u > range.hi || (threshold_u == range.hi && exc_closed_at_threshold) {
                    None
                } else if threshold_u < range.lo {
                    Some(range)
                } else {
                    RatInterval::new(threshold_u, range.hi, !exc_closed_at_threshold, true)
                        .and_then(|iv| iv.intersect(range))
                };

            if let Some(exc_iv) = exc_iv_opt {
                // Polarity (KA-103): exclusion is hardest at largest U (`pick_point(false)`).
                let rep_u = exc_iv.pick_point(false)?;
                let verdict = solve_docking_point(
                    &gains,
                    rep_u,
                    eps,
                    spec.packet_arrival_time,
                    spec.merge_observations,
                    quantifiers,
                    &mut steps_used,
                    budget_steps,
                )?;
                push_cell(
                    DockingCell {
                        id: "dock-u-excluded".to_owned(),
                        parameter: "command_bound".to_owned(),
                        interval: exc_iv,
                        representative_u: rep_u,
                        representative_eps: eps,
                        packet_arrival_time: spec.packet_arrival_time,
                        gains: gains.clone(),
                        verdict,
                    },
                    &mut included,
                    &mut excluded,
                    &mut undecided,
                    &mut budget_exhausted,
                )?;
            }
            if let Some(inc_iv) = inc_iv_opt {
                if !inc_iv.lo_closed {
                    // When the lower command_bound endpoint is open (`(U*, hi]`), no single
                    // constant policy can satisfy `|u_k| <= U` uniformly as `U -> U*+` because
                    // the required probe pushes `|u_1|` arbitrarily close to `U`. Split off
                    // the open sliver `(U*, u_cert)` as honestly undecided and emit one
                    // constant policy at closed `u_cert = midpoint(U*, hi)` that dominates
                    // every `U in [u_cert, hi]`.
                    let u_cert = rat_midpoint(inc_iv.lo, inc_iv.hi)?;
                    if let Some(sliver) = RatInterval::new(inc_iv.lo, u_cert, false, false) {
                        undecided.push(DockingCell {
                            id: "dock-u-open-boundary".to_owned(),
                            parameter: "command_bound".to_owned(),
                            interval: sliver,
                            representative_u: u_cert,
                            representative_eps: eps,
                            packet_arrival_time: spec.packet_arrival_time,
                            gains: gains.clone(),
                            verdict: DockingPointVerdict::Undecided {
                                reason: format!(
                                    "open lower command_bound boundary {} requires a U-dependent probe as U -> {}+; uniform constant-policy inclusion covers [{}, {}]",
                                    sliver.bracket_string(),
                                    inc_iv.lo,
                                    u_cert,
                                    inc_iv.hi
                                ),
                            },
                        });
                    }
                    if let Some(closed_inc) =
                        RatInterval::new(u_cert, inc_iv.hi, true, inc_iv.hi_closed)
                    {
                        let verdict = solve_docking_point(
                            &gains,
                            u_cert,
                            eps,
                            spec.packet_arrival_time,
                            spec.merge_observations,
                            quantifiers,
                            &mut steps_used,
                            budget_steps,
                        )?;
                        push_cell(
                            DockingCell {
                                id: "dock-u-included".to_owned(),
                                parameter: "command_bound".to_owned(),
                                interval: closed_inc,
                                representative_u: u_cert,
                                representative_eps: eps,
                                packet_arrival_time: spec.packet_arrival_time,
                                gains,
                                verdict,
                            },
                            &mut included,
                            &mut excluded,
                            &mut undecided,
                            &mut budget_exhausted,
                        )?;
                    }
                } else {
                    // Closed lower endpoint: inclusion is hardest at `lo` (KA-103 polarity), so
                    // one witness at `rep_u = lo` dominates every `U in [lo, hi]`.
                    let rep_u = inc_iv.pick_point(true)?;
                    let verdict = solve_docking_point(
                        &gains,
                        rep_u,
                        eps,
                        spec.packet_arrival_time,
                        spec.merge_observations,
                        quantifiers,
                        &mut steps_used,
                        budget_steps,
                    )?;
                    push_cell(
                        DockingCell {
                            id: "dock-u-included".to_owned(),
                            parameter: "command_bound".to_owned(),
                            interval: inc_iv,
                            representative_u: rep_u,
                            representative_eps: eps,
                            packet_arrival_time: spec.packet_arrival_time,
                            gains,
                            verdict,
                        },
                        &mut included,
                        &mut excluded,
                        &mut undecided,
                        &mut budget_exhausted,
                    )?;
                }
            }
        }
    }

    let safe_mode = budget_exhausted.then_some(SafeModeOutcome::PreserveUnresolvedRemainder);
    Ok(DockingSolveResult {
        model: spec.model.clone(),
        quantifiers,
        quantifier_echo: quantifiers
            .plain_english(MissionTemplate::Docking)
            .to_owned(),
        included,
        excluded,
        undecided,
        steps_used,
        budget_exhausted,
        safe_mode,
    })
}

/// Exact global feasibility threshold `(U*, excluded_closed_at_threshold)` in `command_bound`
/// for sorted nonempty `gains` at fixed `eps` (when on-time and unmerged, or for singletons /
/// reversed quantifiers):
/// - Singleton or `PerWorldExists`: `I(g, U) != ∅` iff `U >= 1/(2*g_min)` (closed on included side).
/// - Multi-gain joint:
///   - `P(U) = ⋂ I(g, U) != ∅` iff `U >= max(1/(2*g_min), (2/g_min - 1/g_max)/3)` (closed).
///   - Strict separation `max_{p in P(U)} |p| * dg > 2*eps` iff
///     `U > max(2*eps/dg, 4*eps/dg - 1/g_max)` (strictly open when `eps > 0`, automatic for `eps == 0`).
pub fn exact_command_bound_threshold(
    gains_unsorted: &[Ratio],
    eps: Ratio,
    quantifiers: QuantifierOrder,
) -> Result<(Ratio, bool), RatError> {
    let mut gains = gains_unsorted.to_vec();
    gains.sort();
    gains.dedup();
    let g_min = gains[0];
    let inv_g_min = rat_inv(g_min)?;
    // `1/g_min - U <= U <=> U >= 1 / (2 * g_min)`.
    let u_single = rat_div(inv_g_min, Ratio::from_int(2))?;
    if gains.len() < 2 || quantifiers == QuantifierOrder::PerWorldExists {
        return Ok((u_single, false));
    }
    let g_max = gains[gains.len() - 1];
    let inv_g_max = rat_inv(g_max)?;
    // `1/g_min - U <= (1/g_max + U)/2 <=> U >= (2/g_min - 1/g_max) / 3`.
    let u_pair = rat_div(
        rat_sub(rat_add(inv_g_min, inv_g_min)?, inv_g_max)?,
        Ratio::from_int(3),
    )?;
    let u_nonempty = u_single.max(u_pair);
    if eps.is_zero() {
        // At `eps == 0`, any positive `U >= u_nonempty` has `max |p| = min(U, (1/g_max+U)/2) > 0`,
        // so strict separation holds at `U == u_nonempty` (closed on included side).
        return Ok((u_nonempty, false));
    }
    let (ga, gb) = closest_gain_pair(&gains)?;
    let dg = rat_sub(gb, ga)?;
    let req_p = rat_div(rat_add(eps, eps)?, dg)?;
    // `min(U, (1/g_max + U)/2) > req_p <=> U > req_p && U > 2*req_p - 1/g_max`.
    let u_from_half = rat_sub(rat_add(req_p, req_p)?, inv_g_max)?;
    let u_sep = req_p.max(u_from_half);
    if u_sep >= u_nonempty {
        Ok((u_sep, true))
    } else {
        Ok((u_nonempty, false))
    }
}
