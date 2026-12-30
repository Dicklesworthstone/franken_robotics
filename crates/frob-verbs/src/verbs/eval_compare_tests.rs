use std::fs;
use std::path::PathBuf;

use super::*;
use crate::dispatch::{CommonArgs, InputSchema, Pipeline, Request};
use crate::envelope::{Outcome, Schema, embedded_registry};
use crate::registry::{lookup, lookup_input_schema, lookup_schema};

const CART_60: &str = include_str!("../../../../fixtures/flagship/cart-60.xml");
const CART_75: &str = include_str!("../../../../fixtures/flagship/cart-75.xml");

fn request(args: &[(&str, Tree)]) -> ResolvedRequest {
    let entry = lookup("eval.compare").unwrap();
    let refusals = embedded_registry().unwrap();
    let raw = lookup_schema(entry.input_schema.as_str()).unwrap();
    let schema = entry.input_schema_with_common_fields_json(raw).unwrap();
    let schema = InputSchema::compile_for(entry, &schema, refusals).unwrap();
    let pipeline = Pipeline::new(
        vec![*entry],
        [("eval.compare".to_owned(), schema)].into(),
        refusals.clone(),
    );
    let mut members = vec![
        ("task".to_owned(), text(TASK)),
        ("run_seed".to_owned(), text("1")),
    ];
    for (k, v) in args {
        members.retain(|(m, _)| m != k);
        members.push(((*k).to_owned(), v.clone()));
    }
    let request = Request::new("eval.compare", Tree::Obj(members)).with_common(CommonArgs {
        idempotency_key: Some("eval-compare-test".to_owned()),
        ..Default::default()
    });
    pipeline.prepare(&request).unwrap().unwrap()
}

/// A directory holding the two fixture carts as `a.xml` and `b.xml`.
fn carts() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = std::env::temp_dir().join(format!(
        "frob-rc202-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("a.xml"), CART_60).unwrap();
    fs::write(dir.join("b.xml"), CART_75).unwrap();
    dir
}

fn args(worlds: i64) -> Vec<(&'static str, Tree)> {
    vec![
        ("baseline", text("a.xml")),
        ("candidate", text("b.xml")),
        ("worlds", num(worlds)),
    ]
}

fn code(fault: HandlerFault) -> String {
    match fault {
        HandlerFault::Refused { code, .. } => Ok(code),
        other => Err(other),
    }
    .expect("comparison must return a typed refusal")
}

#[test]
fn a_world_is_a_function_of_its_address() {
    assert_eq!(world_at(1, 17, "rest"), world_at(1, 17, "rest"));
    let differs = (0..32).any(|i| world_at(1, i, "rest") != world_at(2, i, "rest"));
    assert!(differs, "the seed changes the worlds");
    // Over many addresses every grid value turns up.
    let worlds: Vec<(SillWorld, u32)> = (0..2000).map(|i| world_at(7, i, "rest")).collect();
    for lip in LIPS_MM {
        assert!(worlds.iter().any(|(_, l)| *l == lip), "lip {lip}");
    }
    for mu in FRICTIONS {
        assert!(worlds.iter().any(|(w, _)| w.mu == mu), "mu {mu}");
    }
    for kg in PAYLOADS_KG {
        assert!(
            worlds.iter().any(|(w, _)| w.payload_kg == kg),
            "payload {kg}"
        );
    }
    for x in PAYLOAD_X_M {
        assert!(worlds.iter().any(|(w, _)| w.payload_x_m == x), "offset {x}");
    }
    let (rest, _) = world_at(1, 3, "rest");
    let (run_up, _) = world_at(1, 3, "run-up");
    assert_eq!(
        SillWorld {
            gap_m: RUN_UP_GAP_M,
            ..rest
        },
        run_up,
        "the start family changes only the gap"
    );
}

fn row(index: u64, baseline: Status, candidate: Status) -> Row {
    let (world, lip_mm) = world_at(1, index, "rest");
    let arm = |status| ArmResult {
        status,
        refusal: None,
    };
    Row {
        index,
        world,
        lip_mm,
        baseline: arm(baseline),
        candidate: arm(candidate),
        digest: hash_blob(&index.to_le_bytes()),
    }
}

fn answer(rows: &[Row]) -> (String, f64, f64, u64) {
    let v = verdict(rows).unwrap();
    let s = |k: &str| v.get(k).and_then(Tree::as_str).unwrap().to_owned();
    let n = |k: &str| v.get(k).and_then(Tree::as_f64).expect(k);
    (
        s("answer"),
        n("e_candidate"),
        n("e_baseline"),
        n("pairs_used") as u64,
    )
}

#[test]
fn pairs_count_each_class_and_leave_out_undecided_runs() {
    use Status::{Crossed, Stuck, Tipped, Unknown, Unresolved};
    let rows = [
        row(0, Crossed, Crossed),
        row(1, Crossed, Stuck),
        row(2, Tipped, Crossed),
        row(3, Stuck, Tipped),
        row(4, Unresolved, Crossed),
        row(5, Crossed, Unknown),
    ];
    let mut p = Pairs::default();
    for r in &rows {
        p.add(r);
    }
    assert_eq!(
        (
            p.both,
            p.baseline_only,
            p.candidate_only,
            p.neither,
            p.excluded
        ),
        (1, 1, 1, 1, 2)
    );
    let (_, _, _, used) = answer(&rows);
    assert_eq!(used, 4, "excluded pairs are not fed to the e-process");
}

/// Control: two identical designs agree in every world, so no wealth is ever won.
#[test]
fn identical_designs_are_inconclusive() {
    let statuses = [Status::Crossed, Status::Stuck, Status::Tipped];
    let rows: Vec<Row> = (0..300)
        .map(|i| {
            let s = statuses[(i % 3) as usize];
            row(i, s, s)
        })
        .collect();
    let (verdict, e_c, e_b, used) = answer(&rows);
    assert_eq!(verdict, "inconclusive");
    assert_eq!((e_c, e_b, used), (1.0, 1.0, 300));
}

/// Control: swapping the arms swaps the verdict and the two e-values.
#[test]
fn swapping_the_designs_swaps_the_verdict() {
    // The candidate crosses alone in 40 worlds, the baseline alone in 4, both in the rest.
    let one_way: Vec<Row> = (0..120)
        .map(|i| {
            if i % 3 == 0 {
                row(i, Status::Stuck, Status::Crossed)
            } else if i % 30 == 1 {
                row(i, Status::Crossed, Status::Stuck)
            } else {
                row(i, Status::Crossed, Status::Crossed)
            }
        })
        .collect();
    let swapped: Vec<Row> = one_way
        .iter()
        .map(|r| row(r.index, r.candidate.status, r.baseline.status))
        .collect();
    let (a, e_c, e_b, _) = answer(&one_way);
    let (b, s_c, s_b, _) = answer(&swapped);
    assert_eq!(a, "candidate", "e_candidate {e_c}, e_baseline {e_b}");
    assert_eq!(b, "baseline");
    assert_eq!((e_c, e_b), (s_b, s_c));
}

#[test]
fn bad_arguments_are_refused_before_any_run() {
    let dir = carts();
    let refuse = |extra: &[(&'static str, Tree)]| {
        let mut a = args(4);
        a.extend(extra.iter().cloned());
        check(&request(&a), &dir).map(|_| ()).map_err(code)
    };
    assert_eq!(refuse(&[]), Ok(()));
    assert_eq!(
        refuse(&[("candidate", text("b.obj"))]),
        Err("FROB-REF-724".into())
    );
    assert_eq!(
        refuse(&[("candidate", text("b.urdf"))]),
        Err("FROB-REF-802".into()),
        "a missing URDF is an unreadable input"
    );
    fs::write(
        dir.join("b.urdf"),
        include_str!("../../../frob-fsim/assets/quadruped12.urdf"),
    )
    .unwrap();
    assert_eq!(
        refuse(&[("candidate", text("b.urdf"))]),
        Err("FROB-REF-802".into()),
        "the quadruped has no sill payload mount"
    );
    assert_eq!(
        refuse(&[("candidate", text("missing.xml"))]),
        Err("FROB-REF-802".into())
    );
    assert_eq!(
        refuse(&[("candidate", text("../b.xml"))]),
        Err("FROB-REF-734".into())
    );
    assert_eq!(refuse(&[("world", num(4))]), Err("FROB-REF-802".into()));
    fs::write(
        dir.join("c.xml"),
        CART_60.replace(r#"<site name="payload""#, r#"<site name="tray""#),
    )
    .unwrap();
    assert_eq!(
        refuse(&[("candidate", text("c.xml"))]),
        Err("FROB-REF-802".into()),
        "a cart without a payload site"
    );
}

/// `--contact-profile` (RC2-12, acceptance 5): a named profile that passes the lip laws is taken as
/// named; one that fails a lip law is refused with that law and a profile that passes.
#[test]
fn a_named_contact_profile_runs_or_is_refused_with_the_law_and_one_that_passes() {
    let dir = carts();
    let registry = ContactProfiles::builtin();
    let checked = |name: &str| {
        let mut a = args(4);
        a.push(("contact_profile", text(name)));
        check(&request(&a), &dir)
    };
    let passing = registry.choose(&sill::LAWS).unwrap();
    let ok = checked(&passing.profile.name).unwrap();
    assert!(std::ptr::eq(ok.profile, passing), "named and passing");

    let failing = registry
        .profiles
        .iter()
        .find(|row| row.first_failed(&sill::LAWS).is_some())
        .expect("a registry profile that fails a lip law, as the default does today");
    let law = failing.first_failed(&sill::LAWS).unwrap();
    let Err(HandlerFault::Refused { code, fields }) = checked(&failing.profile.name) else {
        panic!("{} fails {law} and was not refused", failing.profile.name)
    };
    assert_eq!(code, "FROB-REF-802");
    assert_eq!(fields.pointer, "/contact_profile");
    assert_eq!(fields.observed, failing.profile.name);
    assert_eq!(
        fields.required,
        format!("a contact profile that passes {law}")
    );
    assert_eq!(fields.detail.as_deref(), Some("contact-profile-fails-law"));
    assert!(
        fields.message.contains(&format!("`{law}`"))
            && fields
                .message
                .contains(&format!("`{}`", passing.profile.name)),
        "{}",
        fields.message
    );
    assert_eq!(
        fields.repairs[0].action,
        format!("--contact-profile {}", passing.profile.name)
    );
}

/// Every verb argument named `contact_profile` offers exactly the registry's profiles, so a new
/// row cannot be left out of one. Eval compare and sim run take it.
#[test]
fn every_contact_profile_argument_lists_every_registry_profile() {
    let registry: Vec<&str> = ContactProfiles::builtin()
        .profiles
        .iter()
        .map(|row| row.profile.name.as_str())
        .collect();
    let mut verbs = Vec::new();
    for entry in crate::registry::VERBS.iter() {
        let Some(raw) = lookup_input_schema(entry.name) else {
            continue;
        };
        let schema = Tree::parse(raw.as_bytes()).unwrap();
        let Some(argument) = schema
            .get("properties")
            .and_then(|p| p.get("contact_profile"))
        else {
            continue;
        };
        let offered: Vec<&str> = argument
            .get("enum")
            .and_then(Tree::as_array)
            .unwrap_or_else(|| panic!("{}: properties.contact_profile.enum", entry.name))
            .iter()
            .map(|t| t.as_str().unwrap())
            .collect();
        assert_eq!(offered, registry, "{}", entry.name);
        verbs.push(entry.name);
    }
    assert_eq!(
        verbs,
        ["control.synth", "eval.compare", "eval.run", "sim.run"]
    );
}

/// One world through `check` and `finish`: the answer fits its schema, and the fixture carts get
/// a decided outcome in it. Reproduction through the binary is the e2e script's job.
#[test]
fn one_world_runs_end_to_end_and_fits_the_schema() {
    let dir = carts();
    let mut a = args(3);
    a.push(("world", num(2)));
    let req = request(&a);
    let checked = check(&req, &dir).unwrap();
    let env = finish(&DispatchCx::new(), &req, &checked).unwrap();
    let Outcome::Completed { result, .. } = env.outcome() else {
        panic!("not completed: {env:?}")
    };
    let result = result.tree();
    let entry = lookup("eval.compare").unwrap();
    let schema = lookup_schema(entry.output_schema.as_str()).unwrap();
    let schema = Schema::compile(Tree::parse(schema.as_bytes()).unwrap()).unwrap();
    schema.validate(result).unwrap();
    let profile = result.get("contact_profile").expect("contact_profile");
    let listed = |key: &str| -> Vec<String> {
        profile
            .get(key)
            .and_then(Tree::as_array)
            .expect(key)
            .iter()
            .map(|t| t.as_str().expect("text").to_owned())
            .collect()
    };
    let chosen = ContactProfiles::builtin().choose(&sill::LAWS).unwrap();
    assert_eq!(
        profile.get("name").and_then(Tree::as_str),
        Some(chosen.profile.name.as_str())
    );
    assert_eq!(listed("needs"), sill::LAWS.map(str::to_owned));
    assert_eq!(listed("failing_laws"), chosen.failing_laws);
    assert_eq!(listed("defects"), chosen.defects);
    assert_eq!(
        chosen.first_failed(&sill::LAWS),
        None,
        "the comparison runs under a profile that passes the lip laws"
    );
    let Some(Tree::Arr(rows)) = result.get("rows") else {
        panic!("no rows")
    };
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].get("world"), Some(&num(2)));
    assert_eq!(
        rows[0].get("digest").and_then(Tree::as_str).map(str::len),
        Some(64)
    );
    for arm in ["baseline", "candidate"] {
        let status = rows[0].get(arm).and_then(Tree::as_str).unwrap();
        assert!(
            ["crossed", "stuck", "tipped"].contains(&status),
            "{arm}: {status} (both step lengths must agree on the fixture carts)"
        );
    }
}
