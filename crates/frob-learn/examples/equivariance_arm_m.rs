//! Simulated BET-30 diagnostic only. No training verb, policy store or export.
use frob_learn::policy::augmentation::velocity::{
    Cohort, M_LABEL, Plan, diagnostic_arm_m_with_development,
};
use std::{
    env,
    io::{self, Write},
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    if args
        != [
            "--design",
            Cohort::FrontLidar.name(),
            "--task",
            "flat-velocity",
            "--json",
        ]
    {
        return Err("diagnostic-override requires --design velocity-quad-front-lidar --task flat-velocity --json".into());
    }
    let seed: u64 = env::var("FROB_TEST_SEED")?.parse()?;
    let plan = Plan {
        addressed_noise: true,
        evaluation_episodes: 128,
        ..Plan::default()
    };
    let result = diagnostic_arm_m_with_development(seed, &plan, 512)?;
    let mut out = io::stdout().lock();
    for c in &result.checkpoints {
        if c.label != M_LABEL || c.left_patch.stats.patch_contacts == 0 {
            return Err("diagnostic-override missing label or film contacts".into());
        }
        writeln!(
            out,
            r#"{{"label":"{M_LABEL}","seed":{seed},"design":"{}","task":"flat-velocity","episodes":{},"steps":{},"model_hash":"{}","training_trace":"{}","development":{},"test":{},"patch":{},"patch_passes":{},"patch_total":{},"shift":{},"exported":false}}"#,
            plan.cohort.name(),
            c.episodes,
            c.work.original_transitions,
            c.model_id,
            c.trajectory_id,
            c.development.mean_score,
            c.test.mean_score,
            c.left_patch.mean_score,
            c.left_patch.passes,
            c.left_patch.episodes.len(),
            c.shift.mean_score,
        )?;
    }
    Ok(())
}
