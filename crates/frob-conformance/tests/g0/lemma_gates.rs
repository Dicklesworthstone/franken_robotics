//! Run the clean counterparts of the registered Lemma plants. A successful
//! replay of one checked-in specimen cannot certify an entire kernel set,
//! a second machine, or the complete export sweep.

use frob_cert::{
    Verdict, audit_bytes, blake3,
    json::{JsonValue, parse_canonical, serialize_canonical},
    kinds::registry::Class,
    limits::COMPILED_LIMITS,
    schema::{AUTHORIZATION_FLAGS, bundle_leaf_digest},
};
use frob_conformance::{
    control_runner::lemma::check_envelope_flags,
    tiers::{Budget, Ctx, Entry, Milestone, Outcome, Site, TableError, Tier, TierTable},
};

const STANCE: &str = "specimens/lp-primal/accept-stance.frobcert";

fn specimen(ctx: &Ctx, file: &str) -> Result<Vec<u8>, String> {
    let path = ctx.workspace_root.join("crates/frob-cert/tests").join(file);
    std::fs::read(&path).map_err(|error| format!("{}: {error}", path.display()))
}

fn replay(ctx: &Ctx, file: &str, outstanding: &str) -> Outcome {
    let bytes = match specimen(ctx, file) {
        Ok(bytes) => bytes,
        Err(error) => return Outcome::fail(error),
    };
    match audit_bytes(&bytes).verdict {
        Verdict::Accept => Outcome::Obligation {
            reason: format!("{file} accepted, still require {outstanding}"),
        },
        other => Outcome::fail(format!("{file}: {other:?}")),
    }
}

fn member<'a>(doc: &'a mut JsonValue, key: &str) -> Result<&'a mut JsonValue, String> {
    let JsonValue::Obj(fields) = doc else {
        return Err(format!("expected an object containing {key}"));
    };
    fields
        .iter_mut()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v)
        .ok_or_else(|| format!("missing {key}"))
}

// The historical rejection specimens are schema examples with an unsupported
// cost bound. Also isolate each fault on a proof the auditor actually accepts.
pub(super) fn flag_probes(bytes: &[u8]) -> Result<(), String> {
    let clean = audit_bytes(bytes);
    if clean.verdict != Verdict::Accept
        || clean.kind.as_deref() != Some("lp-primal")
        || clean.claim_class != Some(Class::Certified)
    {
        return Err(format!(
            "expected a certified lp-primal control, got {:?} {:?} {:?}",
            clean.verdict, clean.kind, clean.claim_class
        ));
    }
    if let Some(error) = check_envelope_flags(bytes)? {
        return Err(error);
    }
    let doc = parse_canonical(bytes, &COMPILED_LIMITS).map_err(|e| format!("{e:?}"))?;
    for &key in AUTHORIZATION_FLAGS {
        let field = format!("authorization.{key}");
        for (value, expected, code) in [
            (None, "flags.missing", Some("FROB-REF-833")),
            (
                Some(JsonValue::Bool(true)),
                "flags.true",
                Some("FROB-REF-833"),
            ),
            (
                Some(JsonValue::Str("false".into())),
                "schema.field-type",
                None,
            ),
        ] {
            let mut probe = doc.clone();
            let flags = member(&mut probe, "authorization")?;
            if let Some(value) = value {
                *member(flags, key)? = value;
            } else if let JsonValue::Obj(fields) = flags {
                fields.retain(|(k, _)| k != key);
            }
            // A stale root must not be what causes the rejection.
            let leaf = bundle_leaf_digest(&probe).map_err(|e| e.message)?;
            *member(member(&mut probe, "lineage")?, "merkle_root")? =
                JsonValue::Str(blake3::to_hex(&leaf));
            let wire = serialize_canonical(&probe);
            match audit_bytes(wire.as_bytes()).verdict {
                Verdict::Reject {
                    rule,
                    path,
                    refusal,
                    ..
                } if rule == expected && path == field && refusal == code => {}
                other => return Err(format!("{field}: expected {expected}, got {other:?}")),
            }
        }
    }
    Ok(())
}

fn certificate_flags(ctx: &mut Ctx) -> Outcome {
    if let Err(error) = specimen(ctx, STANCE).and_then(|bytes| flag_probes(&bytes)) {
        return Outcome::fail(format!("{STANCE}: {error}"));
    }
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
        let bytes = match specimen(ctx, &format!("golden/mutants/{file}")) {
            Ok(bytes) => bytes,
            Err(error) => return Outcome::fail(error),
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
    let bytes = match specimen(ctx, STANCE) {
        Ok(bytes) => bytes,
        Err(error) => return Outcome::fail(error),
    };
    match check_envelope_flags(&bytes) {
        Ok(None) => Outcome::Obligation {
            reason: format!(
                "{STANCE} flags accepted at {}. N12-11 requires the compile-fail suite and full export sweep",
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
                    STANCE,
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
