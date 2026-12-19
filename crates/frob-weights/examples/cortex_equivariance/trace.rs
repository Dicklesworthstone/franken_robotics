//! Verify world addresses, optimizer work and the time frontier before
//! emitting a row. The reducer checks these again across arms and seeds.
use super::{Cell, Episode, Evaluation, Result, Split, Tying, velocity};
use frob_core::{id::Blake3, proof::CanonicalEncoder};
use frob_learn::policy::augmentation::{Report, velocity::Work};
use std::{collections::BTreeSet, time::Duration};

pub fn worlds(rows: &[Episode]) -> Blake3 {
    let mut h = CanonicalEncoder::new();
    h.tag(b"frob.native.worlds/1");
    for row in rows {
        h.u32(row.index);
        h.blake3(row.world);
    }
    h.finish_digest()
}

fn traces(rows: &[Episode]) -> Blake3 {
    let mut h = CanonicalEncoder::new();
    h.tag(b"frob.native.traces/1");
    for row in rows {
        h.blake3(row.world);
        h.blake3(row.trajectory);
        h.u64(row.return_sum.to_bits());
        h.u64(row.score.to_bits());
        h.bool(row.verdict.is_pass());
        h.bool(row.crossed);
    }
    h.finish_digest()
}

#[derive(Default)]
pub struct Panels {
    seen: BTreeSet<Blake3>,
    fixed: Vec<Blake3>,
}

impl Panels {
    pub fn fresh(&mut self, rows: &[Episode]) -> Result<()> {
        for (i, row) in rows.iter().enumerate() {
            if row.index as usize != i || !self.seen.insert(row.world) {
                return Err("repeated or reordered scene across train/development/holdout".into());
            }
        }
        Ok(())
    }

    pub fn check(&mut self, look: usize, panels: &Measurements<'_>) -> Result<()> {
        self.fresh(&panels.development.episodes)?;
        let fixed = [panels.validation, panels.test, panels.patch, panels.shift];
        if look == 0 {
            for p in fixed {
                self.fresh(&p.episodes)?;
                self.fixed.push(worlds(&p.episodes));
            }
        } else if fixed
            .iter()
            .map(|p| worlds(&p.episodes))
            .ne(self.fixed.iter().copied())
        {
            return Err("fixed evaluation addresses moved".into());
        }
        Ok(())
    }
}

pub fn panel(p: &Evaluation, split: Split, size: u32) -> Result<String> {
    let rows = &p.episodes;
    let n = f64::from(size);
    let mean = rows.iter().map(|e| e.score).sum::<f64>() / n;
    let reward = rows.iter().map(|e| e.return_sum).sum::<f64>() / n;
    let passes = rows.iter().filter(|e| e.verdict.is_pass()).count();
    let contacts = rows.iter().map(|e| e.stats.patch_contacts).sum::<u64>();
    let crosses = rows.iter().filter(|e| e.crossed).count();
    if p.split != split
        || rows.len() != size as usize
        || mean != p.mean_score
        || passes != p.passes as usize
        || contacts != p.stats.patch_contacts
        || rows.iter().any(|e| {
            !(0.0..=1.0).contains(&e.score)
                || !e.return_sum.is_finite()
                || (split == Split::LeftPatch && e.stats.patch_contacts == 0)
        })
        || !reward.is_finite()
        || p.symmetry_residual.is_some_and(|x| !x.is_finite())
    {
        return Err("invalid score, verdict, contact count or panel identity".into());
    }
    let residual = p
        .symmetry_residual
        .map_or_else(|| "null".to_owned(), |r| r.to_string());
    Ok(format!(
        r#"{{"n":{size},"worlds":"{}","trace":"{}","score":{mean},"reward":{reward},"passes":{passes},"contacts":{contacts},"crosses":{crosses},"steps":{},"forwards":{},"residual":{residual},"ns":{}}}"#,
        worlds(rows),
        traces(rows),
        p.stats.environment_steps,
        p.forwards,
        p.elapsed.as_nanos(),
    ))
}

pub fn controls(
    cell: &Cell,
    zero: &Evaluation,
    random: &Evaluation,
    split: Split,
) -> Result<String> {
    let n = cell.plan.evaluation_episodes;
    if worlds(&zero.episodes) != worlds(&random.episodes) {
        return Err("unpaired controls".into());
    }
    Ok(format!(
        r#"{{"split":"{split:?}","zero":{},"random":{}}}"#,
        panel(zero, split, n)?,
        panel(random, split, n)?
    ))
}

pub struct Measurements<'a> {
    pub validation: &'a Evaluation,
    pub development: &'a Evaluation,
    pub test: &'a Evaluation,
    pub patch: &'a Evaluation,
    pub shift: &'a Evaluation,
    pub transfer: Duration,
    pub export: Option<Blake3>,
    pub weights: Blake3,
    pub trajectory: Blake3,
    pub episodes: u32,
    pub work: Work,
}

pub struct Recorder<'a> {
    pub cell: &'a Cell,
    train: &'a [Episode],
    probe: &'a [Episode],
    updates: &'a [Report],
    panels: Panels,
    extra: Duration,
    dev_steps: u64,
    dev_forwards: u64,
}

impl<'a> Recorder<'a> {
    pub fn new(
        cell: &'a Cell,
        train: &'a [Episode],
        probe: &'a [Episode],
        updates: &'a [Report],
    ) -> Result<Self> {
        let mut panels = Panels::default();
        panels.fresh(train)?;
        if train.len() != *cell.plan.schedule.last().ok_or("empty training plan")? as usize
            || worlds(train) != worlds(probe)
            || updates.len() * cell.plan.episodes_per_update as usize != train.len()
        {
            return Err("incomplete training or calibration".into());
        }
        Ok(Self {
            cell,
            train,
            probe,
            updates,
            panels,
            extra: Duration::ZERO,
            dev_steps: 0,
            dev_forwards: 0,
        })
    }

    pub fn record(&mut self, look: usize, m: Measurements<'_>) -> Result<String> {
        self.panels.check(look, &m)?;
        let cell = self.cell;
        let p = &cell.plan;
        let w = m.work;
        let episodes = m.episodes;
        if p.schedule.get(look) != Some(&episodes) {
            return Err("checkpoint outside registered cadence".into());
        }
        let samples = u64::from(episodes) * u64::from(velocity::HORIZON);
        let train = &self.train[..episodes as usize];
        let probe = &self.probe[..episodes as usize];
        let updates = &self.updates[..(episodes / p.episodes_per_update) as usize];
        let mut synthetic = 0;
        let mut orders = Vec::new();
        for update in updates {
            let order = update.elements_used.len();
            if order == 0
                || order > cell.observed
                || update.tying != cell.tying
                || (cell.tying.tied() && order != cell.observed)
            {
                return Err("invalid admitted optimizer group".into());
            }
            orders.push(order);
            if cell.tying == Tying::Augmentation {
                synthetic += (order as u64 - 1) * update.cost.original_transitions;
            }
        }
        let tied = u64::from(cell.tying.tied());
        if w.original_transitions != samples
            || w.synthetic_transitions != synthetic
            || w.free_parameters != cell.free
            || w.updates != updates.len() as u64
            || w.expansions != tied * (w.optimizer_steps + 1)
            || w.pullbacks != tied * w.optimizer_steps
            || w.probe_episodes != u64::from(episodes)
            || w.physical.environment_steps
                != train.iter().map(|e| e.stats.environment_steps).sum::<u64>()
            || w.probe.environment_steps
                != probe.iter().map(|e| e.stats.environment_steps).sum::<u64>()
            || w.probe.environment_steps != w.physical.environment_steps
            || w.probe_elapsed + w.training + w.collection + w.validation > w.elapsed
            || w.training.is_zero()
            || (m.export.is_some() == (cell.name == "M"))
        {
            return Err("optimizer, export, sample or clock mismatch".into());
        }
        self.extra += m.transfer + m.development.elapsed;
        self.dev_steps += m.development.stats.environment_steps;
        self.dev_forwards += m.development.forwards;
        let total = (w.elapsed + self.extra).as_nanos();
        let export = m
            .export
            .map_or_else(|| "null".to_owned(), |id| format!(r#""{id}""#));
        let forwards = w.collection_forwards
            + w.freeze_forwards
            + w.update_forwards
            + w.diagnostic_forwards
            + w.validation_forwards
            + self.dev_forwards;
        let counts = format!(
            r#""steps":{samples},"copies":{synthetic},"orders":{orders:?},"updates":{},"drops":{},"expansions":{},"pullbacks":{},"optimizer_steps":{},"forwards":{forwards},"backwards":{},"physics":{},"probe":{},"validation_steps":{},"development_steps":{},"training_failures":{}"#,
            w.updates,
            w.on_policy_drops,
            w.expansions,
            w.pullbacks,
            w.optimizer_steps,
            w.backwards,
            w.physical.environment_steps,
            w.probe.environment_steps,
            w.validation_steps,
            self.dev_steps,
            w.failed_training_episodes,
        );
        let cost = format!(
            r#""clock_ns":{total},"base_ns":{},"learner_ns":{},"probe_ns":{},"collection_ns":{},"validation_ns":{},"transfer_ns":{},"gpu_ns":0"#,
            w.elapsed.as_nanos(),
            w.training.as_nanos(),
            w.probe_elapsed.as_nanos(),
            w.collection.as_nanos(),
            w.validation.as_nanos(),
            m.transfer.as_nanos(),
        );
        let size = p.evaluation_episodes;
        Ok(format!(
            r#"{{"look":{},"episodes":{episodes},"worlds":"{}","calibration":"{}","weights":"{}","trajectory":"{}","export":{export},{counts},{cost},"validation":{},"development":{},"test":{},"patch":{},"shift":{}}}"#,
            look + 1,
            worlds(train),
            traces(probe),
            m.weights,
            m.trajectory,
            panel(m.validation, Split::Validation, p.validation_episodes)?,
            panel(m.development, Split::Validation, cell.development)?,
            panel(m.test, Split::Test, size)?,
            panel(m.patch, Split::LeftPatch, size)?,
            panel(m.shift, Split::Shift, size)?,
        ))
    }
}
