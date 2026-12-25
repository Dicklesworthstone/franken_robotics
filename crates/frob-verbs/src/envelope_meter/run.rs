//! The fit check can also be called separately by the daemon, before its
//! size classifier. Session limits are consulted only after the envelope.
use super::*;
use crate::dispatch::SessionBudget;
use frob_core::envelope::{Outcome, Usage, settle, valid_citation};
use frob_core::envelope_escrow::{EnvelopeClass, ScopeResolutionInputs, resolve_scope_c14};
use frob_core::refusal::{RefusalCode, Repair, RetryPolicy};
use std::sync::Mutex;
use std::time::{Duration, Instant};

pub type FitCheck<'a> = dyn Fn(&Demand) -> Result<(), Box<Refusal>> + 'a;

pub fn fit_first(check: Option<&FitCheck<'_>>, demand: &Demand) -> Result<(), Box<Refusal>> {
    if let Some(check) = check {
        check(demand)?;
    }
    Ok(())
}

pub struct RunInputs<'a> {
    pub demand: Demand,
    pub job: &'a str,
    pub registries: &'a ComputeRegistries,
    pub token: Option<&'a str>,
    pub citation: Option<&'a str>,
    pub fit: Option<&'a FitCheck<'a>>,
    pub session: Option<&'a Mutex<SessionBudget>>,
}

#[derive(Debug)]
enum Authority {
    Own(Admitted),
    Adopt(Permit),
}

#[derive(Debug)]
pub struct AdmittedRun {
    authority: Authority,
    pub demand: Demand,
    pub invalid_token: bool,
    pub source: &'static str,
    pub deadline: Instant,
    start: Instant,
}

impl AdmittedRun {
    #[must_use]
    pub fn permit(&self) -> &Permit {
        match &self.authority {
            Authority::Own(t) => t.permit(),
            Authority::Adopt(p) => p,
        }
    }

    #[must_use]
    pub fn description(&self) -> Tree {
        let mut info = state::permit(self.permit());
        if let Tree::Obj(fields) = &mut info {
            fields.push(("scope_source".into(), state::text(self.source)));
            fields.push(("run_demand".into(), state::demand(&self.demand)));
        }
        info
    }

    /// Only the owner settles. An adopted child cannot close the outer
    /// launcher's token even when it exits early.
    pub fn finish(
        self,
        meter: &Meter,
        outcome: Outcome,
        core_us: u64,
        peak_memory_bytes: u64,
    ) -> Result<Option<Tree>, Error> {
        let Authority::Own(token) = self.authority else {
            return Ok(None);
        };
        let wall_us = u64::try_from(self.start.elapsed().as_micros()).unwrap_or(u64::MAX);
        let row = settle(
            token,
            Usage {
                wall_us,
                core_us,
                peak_memory_bytes,
                outcome,
            },
        );
        meter.append(&row).map(Some)
    }
}

fn check_session(session: Option<&Mutex<SessionBudget>>, d: &Demand) -> Result<(), Error> {
    if let Some(budget) = session {
        let budget = budget
            .lock()
            .map_err(|_| Error::state("poisoned session budget"))?;
        for (unit, required) in [
            ("device_seconds", d.device_s_upper()),
            ("wall_seconds", d.wall_s_upper),
            ("memory_bytes", d.memory_bytes),
        ] {
            if let Some(&remaining) = budget.snapshot().get(unit)
                && required > remaining
            {
                return Err(Error::Refused(Box::new(Refusal::new(
                    RefusalCode::FrobRef701,
                    "upper estimate exceeds remaining session budget",
                    format!("/budget/{unit}"),
                    required.to_string(),
                    remaining.to_string(),
                    unit,
                    RetryPolicy::AfterChange,
                    vec![Repair::new(
                        "Reduce the run estimate to the remaining session budget",
                    )],
                ))));
            }
        }
    }
    Ok(())
}

pub fn admit_run(meter: &Meter, inputs: RunInputs<'_>) -> Result<AdmittedRun, Error> {
    let RunInputs {
        mut demand,
        job,
        registries,
        token,
        citation,
        fit,
        session,
    } = inputs;
    if let Some(scope) = citation
        && !valid_citation(scope)
    {
        return Err(Error::Refused(Box::new(Refusal::new(
            RefusalCode::FrobRef802,
            "invalid envelope scope",
            "/envelope_scope",
            scope,
            "gate:<id>, campaign:<id> or pretrain:<id>",
            "",
            RetryPolicy::AfterChange,
            vec![Repair::new("Omit the citation to use the default scope")],
        ))));
    }
    fit_first(fit, &demand).map_err(Error::Refused)?;
    let run = meter.transaction_now(|s, _, now| {
        let start = Instant::now();
        let active = token.and_then(|id| {
            s.pending
                .iter()
                .find(|p| p.id == id && p.started_us <= now && p.declared_left_us(now) > 0)
        });
        let derived = (demand.scope != "adhoc").then(|| demand.scope.clone());
        let source = if active.is_some() {
            "token"
        } else if citation.is_some() {
            "citation"
        } else if derived.is_some() {
            "verb"
        } else {
            "adhoc"
        };
        demand.scope = resolve_scope_c14(&ScopeResolutionInputs {
            launcher_token_scope: active.map(|p| p.demand.scope.clone()),
            cited_envelope_scope: citation.map(str::to_owned),
            verb_derived_scope: derived,
        })
        .map_err(|r| Error::Refused(Box::new(r)))?;
        let invalid_token = token.is_some() && active.is_none();
        let (authority, left, changed) = if let Some(p) = active {
            if !demand.valid() {
                return Err(Error::state("invalid delegated demand"));
            }
            p.contains(&demand, now).map_err(Error::Refused)?;
            check_session(session, &demand)?;
            (Authority::Adopt(p.clone()), p.declared_left_us(now), false)
        } else {
            let t = meter.issue(s, demand.clone(), job, registries, None, now)?;
            check_session(session, &demand)?;
            // An E0 job is allowed its class timeout. A metered class is
            // bounded by its reservation to protect concurrently running arms.
            let p = t.permit();
            let left = if p.class == EnvelopeClass::E0 {
                p.class_wall_s * US_PER_SECOND
            } else {
                p.declared_left_us(now)
            };
            s.pending.push(p.clone());
            (Authority::Own(t), left, true)
        };
        Ok((
            AdmittedRun {
                authority,
                demand,
                invalid_token,
                source,
                deadline: start + Duration::from_micros(left),
                start,
            },
            changed,
        ))
    })?;
    if matches!(run.authority, Authority::Own(_)) {
        meter.remember_pending(run.permit());
    }
    Ok(run)
}
