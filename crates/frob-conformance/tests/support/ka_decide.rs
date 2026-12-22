//! Gauntlet tier carriers (G0, G1, G2, G3) for the 29 known-answer rows of Reflex (4),
//! Cortex (1), Arena (11), Augur (8), Autopsy (2), and Atelier (3) (`N38b-33`, `NC-0399`
//! plus `NC-2657..=NC-2691`).
//!
//! Each carrier exercises the real oracle in `known_answers::decide_controls` (backed by
//! `compendium::d6`, `compendium::d8`, `fixtures::gate07`, and `pilots::stance`) so
//! selecting any single planted defect via `FROB_PLANTED` (`RC2-43`) causes the exact
//! corresponding tier entry to fail for the registered reason.

#![allow(dead_code)]

use frob_conformance::known_answers::decide_controls::{
    eval_ka_559, eval_ka_561, eval_ka_567, eval_ka_569, eval_ka_589, eval_ka_602, eval_ka_603,
    eval_ka_604, eval_ka_605, eval_ka_608, eval_ka_609, eval_ka_611, eval_ka_613, eval_ka_614,
    eval_ka_617, eval_ka_621, eval_ka_636, eval_ka_645, eval_ka_649, eval_ka_652, eval_ka_653,
    eval_ka_655, eval_ka_657, eval_ka_658, eval_ka_674, eval_ka_676, eval_ka_694, eval_ka_703,
    eval_ka_706,
};
use frob_conformance::tiers::{
    Budget, Ctx, Entry, Measured, Milestone, Outcome, Site, TableError, Tier, TierTable,
};

fn wrap(name: &'static str, expected: &'static str, res: Result<String, String>) -> Outcome {
    match res {
        Ok(val) => Outcome::pass(Measured::exact(name, val, "value", expected)),
        Err(diff) => Outcome::fail(diff),
    }
}

fn ka_559(_ctx: &mut Ctx) -> Outcome {
    wrap("ka559_zero_failure_episodes", "== 299", eval_ka_559())
}
fn ka_561(_ctx: &mut Ctx) -> Outcome {
    wrap("ka561_compass_gait_floquet", "<= 1e-6", eval_ka_561())
}
fn ka_567(_ctx: &mut Ctx) -> Outcome {
    wrap("ka567_skill_exact_layer", "== 4/4-refused", eval_ka_567())
}
fn ka_569(_ctx: &mut Ctx) -> Outcome {
    wrap("ka569_reflected_rotor_mass", "== 50", eval_ka_569())
}
fn ka_589(_ctx: &mut Ctx) -> Outcome {
    wrap("ka589_family_breakeven", "== 585.4", eval_ka_589())
}
fn ka_602(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka602_fixture1_mass_rollup",
        "== 8.000,8.225,1.5625",
        eval_ka_602(),
    )
}
fn ka_603(_ctx: &mut Ctx) -> Outcome {
    wrap("ka603_tread_force_cap", "== 40N,32N", eval_ka_603())
}
fn ka_604(_ctx: &mut Ctx) -> Outcome {
    wrap("ka604_force_slope", "== 222.22,142.22", eval_ka_604())
}
fn ka_605(_ctx: &mut Ctx) -> Outcome {
    wrap("ka605_lip_lever", "== 36.000,40.694", eval_ka_605())
}
fn ka_608(_ctx: &mut Ctx) -> Outcome {
    wrap("ka608_creep_feasible_offset", "== 22.99mm", eval_ka_608())
}
fn ka_609(_ctx: &mut Ctx) -> Outcome {
    wrap("ka609_sill_climb_energy", "0.378J<0.471J", eval_ka_609())
}
fn ka_611(_ctx: &mut Ctx) -> Outcome {
    wrap("ka611_power_ledger", "== 0.375A,8V,closed", eval_ka_611())
}
fn ka_613(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka613_paired_power_n64",
        "== 0.117,0.406,0.962",
        eval_ka_613(),
    )
}
fn ka_614(_ctx: &mut Ctx) -> Outcome {
    wrap("ka614_zero_discordance_bound", "== 0.0457", eval_ka_614())
}
fn ka_617(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka617_fixture2_mirror_parity",
        "== mirror-parity-exact",
        eval_ka_617(),
    )
}
fn ka_621(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka621_retry_cost_ratios",
        "== 1.23,2.57,4.08,5.15",
        eval_ka_621(),
    )
}
fn ka_636(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka636_late_packet_docking",
        "== 0/561-admitted",
        eval_ka_636(),
    )
}
fn ka_645(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka645_fixed_label_map",
        "== per-reading=2,fixed=3",
        eval_ka_645(),
    )
}
fn ka_649(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka649_holonomy_loop_sideways",
        "== 1.838791w",
        eval_ka_649(),
    )
}
fn ka_652(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka652_mass_placement_exclusion",
        "== infeasible:3/250>1/100",
        eval_ka_652(),
    )
}
fn ka_653(_ctx: &mut Ctx) -> Outcome {
    wrap("ka653_three_pose_dyad", "== (1,1),r^2=2", eval_ka_653())
}
fn ka_655(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka655_continuation_counts",
        "== 40,16-Complete",
        eval_ka_655(),
    )
}
fn ka_657(_ctx: &mut Ctx) -> Outcome {
    wrap("ka657_docking_scenario_lp", "== 51/51-agree", eval_ka_657())
}
fn ka_658(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka658_stance_second_lowering",
        "== 11520/11520-agree",
        eval_ka_658(),
    )
}
fn ka_674(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka674_negative_shapley",
        "== (1/2,-1/2),sum=0",
        eval_ka_674(),
    )
}
fn ka_676(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka676_warm_start_graft_refusal",
        "== FROB-REF-582",
        eval_ka_676(),
    )
}
fn ka_694(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka694_atelier_zero_discordance",
        "== 0.04573",
        eval_ka_694(),
    )
}
fn ka_703(_ctx: &mut Ctx) -> Outcome {
    wrap("ka703_dc09_queue", "== 2000.6,620.9,0.2", eval_ka_703())
}
fn ka_706(_ctx: &mut Ctx) -> Outcome {
    wrap(
        "ka706_audit_false_discard",
        "== 0.0950,0.0495",
        eval_ka_706(),
    )
}

pub fn extend_g0(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, controls, milestone, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G0Laws,
            site: Site::Host,
            gates: &[],
            controls,
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add("ka:KA-694@host", &["NC-2688"], Milestone::M1, ka_694);
    add("ka:KA-706@host", &["NC-2691"], Milestone::M4, ka_706);
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g1(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, site, controls, milestone, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G1KnownAnswers,
            site,
            gates: &[],
            controls,
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    // Reflex (3 G1 rows)
    add(
        "ka:KA-559@host",
        Site::Host,
        &["NC-2657"],
        Milestone::M3,
        ka_559,
    );
    add(
        "ka:KA-567@host",
        Site::Host,
        &["NC-2659"],
        Milestone::M4,
        ka_567,
    );
    add(
        "ka:KA-569@host",
        Site::Host,
        &["NC-2660"],
        Milestone::M4,
        ka_569,
    );
    // Cortex (1 G1 row)
    add(
        "ka:KA-589@host",
        Site::Host,
        &["NC-2661"],
        Milestone::M4,
        ka_589,
    );
    // Arena (10 G1 rows)
    add(
        "ka:KA-602@host",
        Site::Host,
        &["NC-2662"],
        Milestone::M1,
        ka_602,
    );
    add(
        "ka:KA-603@referee",
        Site::Referee,
        &["NC-2663"],
        Milestone::M1,
        ka_603,
    );
    add(
        "ka:KA-604@referee",
        Site::Referee,
        &["NC-2664"],
        Milestone::M1,
        ka_604,
    );
    add(
        "ka:KA-605@host",
        Site::Host,
        &["NC-2665"],
        Milestone::M1,
        ka_605,
    );
    add(
        "ka:KA-608@host",
        Site::Host,
        &["NC-2666"],
        Milestone::M1,
        ka_608,
    );
    add(
        "ka:KA-609@host",
        Site::Host,
        &["NC-2667"],
        Milestone::M1,
        ka_609,
    );
    add(
        "ka:KA-611@host",
        Site::Host,
        &["NC-2668"],
        Milestone::M1,
        ka_611,
    );
    add(
        "ka:KA-613@host",
        Site::Host,
        &["NC-0399", "NC-2669"],
        Milestone::M1,
        ka_613,
    );
    add(
        "ka:KA-614@host",
        Site::Host,
        &["NC-2670"],
        Milestone::M1,
        ka_614,
    );
    add(
        "ka:KA-621@host",
        Site::Host,
        &["NC-2672"],
        Milestone::M1,
        ka_621,
    );
    // Augur (5 G1 rows)
    add(
        "ka:KA-636@host",
        Site::Host,
        &["NC-2673"],
        Milestone::M1,
        ka_636,
    );
    add(
        "ka:KA-645@host",
        Site::Host,
        &["NC-2674"],
        Milestone::M4,
        ka_645,
    );
    add(
        "ka:KA-649@host",
        Site::Host,
        &["NC-2675", "NC-2676"],
        Milestone::M6,
        ka_649,
    );
    add(
        "ka:KA-652@host",
        Site::Host,
        &["NC-2677", "NC-2678"],
        Milestone::M4,
        ka_652,
    );
    add(
        "ka:KA-653@host",
        Site::Host,
        &["NC-2679"],
        Milestone::M4,
        ka_653,
    );
    // Autopsy (2 G1 rows)
    add(
        "ka:KA-674@host",
        Site::Host,
        &["NC-2685"],
        Milestone::M3,
        ka_674,
    );
    add(
        "ka:KA-676@host",
        Site::Host,
        &["NC-2686", "NC-2687"],
        Milestone::M2,
        ka_676,
    );
    // Atelier (1 G1 row)
    add(
        "ka:KA-703@host",
        Site::Host,
        &["NC-2689", "NC-2690"],
        Milestone::M3,
        ka_703,
    );
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g2(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let mut add = |id, site, controls, milestone, run: fn(&mut Ctx) -> Outcome| {
        entries.push(Entry {
            id,
            tier: Tier::G2Parity,
            site,
            gates: &[],
            controls,
            milestone,
            budget: Budget::DEFAULT,
            target_count: None,
            run,
        });
    };
    add(
        "ka:KA-561@referee",
        Site::Referee,
        &["NC-2658"],
        Milestone::M4,
        ka_561,
    );
    add(
        "ka:KA-655@host",
        Site::Host,
        &["NC-2680"],
        Milestone::M6,
        ka_655,
    );
    add(
        "ka:KA-657@host",
        Site::Host,
        &["NC-2681", "NC-2682"],
        Milestone::M1,
        ka_657,
    );
    add(
        "ka:KA-658@host",
        Site::Host,
        &["NC-2683", "NC-2684"],
        Milestone::M1,
        ka_658,
    );
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}

pub fn extend_g3(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    entries.push(Entry {
        id: "ka:KA-617@referee",
        tier: Tier::G3Metamorphic,
        site: Site::Referee,
        gates: &[],
        controls: &["NC-2671"],
        milestone: Milestone::M2,
        budget: Budget::DEFAULT,
        target_count: None,
        run: ka_617,
    });
    TierTable::new(base.tier(), &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
