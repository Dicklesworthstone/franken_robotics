//! Run the clean counterparts of the registered Lemma plants. A successful
//! replay of one checked-in specimen cannot certify an entire kernel set,
//! a second machine, or the complete export sweep.

use frob_cert::{Verdict, audit_bytes};
use frob_conformance::{
    control_runner::lemma::check_envelope_flags,
    tiers::{Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable},
};
use frob_core::auth::NoAuthorization;

fn replay(ctx: &Ctx, file: &str, outstanding: &str) -> Outcome {
    let path = ctx.workspace_root.join("crates/frob-cert/tests").join(file);
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) => return Outcome::fail(format!("{}: {error}", path.display())),
    };
    match audit_bytes(&bytes).verdict {
        Verdict::Accept => Outcome::Obligation {
            reason: format!("{file} accepted, still require {outstanding}"),
        },
        other => Outcome::fail(format!("{file}: {other:?}")),
    }
}

fn certificate_flags(ctx: &mut Ctx) -> Outcome {
    for (file, expected_rule, field) in [
        (
            "reject-flags.missing-signoff.frobcert",
            "flags.missing",
            "authorization.hardware_safety_signoff",
        ),
        (
            "reject-flags.true-execution-authorized.frobcert",
            "flags.true",
            "authorization.execution_authorized",
        ),
    ] {
        let path = ctx
            .workspace_root
            .join("crates/frob-cert/tests/golden/mutants")
            .join(file);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) => return Outcome::fail(format!("{}: {error}", path.display())),
        };
        match audit_bytes(&bytes).verdict {
            Verdict::Reject {
                rule,
                path,
                refusal: Some("FROB-REF-833"),
                ..
            } if rule == expected_rule && path == field => {}
            other => return Outcome::fail(format!("{file}: {other:?}")),
        }
    }
    Outcome::pass_plain()
}

fn export(ctx: &mut Ctx) -> Outcome {
    let bytes = format!(
        r#"{{"authorization":{},"result":"tested"}}"#,
        NoAuthorization::new().to_json()
    );
    match check_envelope_flags(bytes.as_bytes()) {
        Ok(None) => Outcome::Obligation {
            reason: format!(
                "clean envelope accepted at {}. N12-11 requires the compile-fail suite and full export sweep",
                ctx.milestone.as_str()
            ),
        },
        other => Outcome::fail(format!("clean envelope rejected: {other:?}")),
    }
}

pub fn extend(base: TierTable) -> Result<TierTable, TableError> {
    let mut entries = base.entries().to_vec();
    let kernel = Entry {
        id: "lemma_gates::t04_replay",
        tier: Tier::G0Laws,
        site: Site::Auditor,
        gates: &["GATE-LEMMA-00"],
        controls: &["NC-2761"],
        milestone: Milestone::M0,
        budget: Budget::DEFAULT,
        target_count: None,
        run: |ctx| {
            replay(
                ctx,
                "specimens/poly-identity/accept-T-04.frobcert",
                "N12-33 offline replay of all M0 kernel certificates",
            )
        },
    };
    entries.extend([
        Entry {
            id: "lemma_gates::stance_replay",
            gates: &["GATE-LEMMA-04"],
            controls: &["NC-2762"],
            milestone: Milestone::M1,
            run: |ctx| {
                replay(
                    ctx,
                    "specimens/lp-primal/accept-stance.frobcert",
                    "N12-35 second-machine replay of the entire mission slice",
                )
            },
            ..kernel
        },
        Entry {
            id: "lemma_gates::certificate_flags",
            gates: &["GATE-LEMMA-06"],
            controls: &[],
            run: certificate_flags,
            ..kernel
        },
        Entry {
            id: "lemma_gates::export",
            site: Site::Host,
            gates: &["GATE-LEMMA-06"],
            controls: &["NC-2763", "NC-2764", "NC-2765"],
            run: export,
            ..kernel
        },
        kernel,
    ]);
    TierTable::new(Tier::G0Laws, &entries)?
        .with_controls(base.controls())
        .with_extensions(base.extensions())
}
