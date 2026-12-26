//! `frob sim estimate` (`BD-219`, `VERBS-sim`): static, zero-step simulation cost, memory,
//! capacity, and compute-envelope sizing against `registries/compute_envelope.toml`.
//!
//! Never steps physics, creates no ledger rows, charges `Cost::ZERO`, and reports an honest
//! uncalibrated 90% interval (`calibrated: false`) until >= 19 held-out telemetry points exist
//! per stratum (`GATE-TETHER-11`).
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr printing (rule L-7); works in
//! default builds without the referee group (`UBR-03`).

#![allow(clippy::result_large_err)]

use std::env;
use std::fs;
use std::path::Path;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::envelope::{Demand, GIB, class_in_force, needed_class, utc};
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::json::INT53_MAX;
use frob_core::registries::ComputeRegistries;

use crate::dispatch::in_process::FnHandler;
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree};
use crate::operator::argument_fields;

const MAX_PATH_BYTES: usize = 512;
const PAGE_ALIGN_BYTES: u64 = 4096;
const MIN_PER_WORLD_BYTES: u64 = 32_768;
const MAX_INT53_U64: u64 = INT53_MAX as u64;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("sim.estimate", Arc::new(FnHandler(sim_estimate)));
}

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num_u64(n: u64) -> Tree {
    Tree::Num(n.to_string())
}

fn format_positive_seconds(v: f64, parameter: &str, observed: &str) -> Result<Tree, HandlerFault> {
    if !v.is_finite() || v <= 0.0 {
        return Err(bad_input(
            parameter,
            observed,
            "finite positive estimated duration in seconds",
        ));
    }
    // Round sub-trillion-second durations to milliseconds; larger finite durations
    // already carry whole-second (or wider) precision and multiplying by 1,000 would
    // risk overflowing binary64.
    let rounded = if v < 1.0e12 {
        let ms = (v * 1_000.0).round() / 1_000.0;
        if ms.is_finite() && ms > 0.0 { ms } else { v }
    } else {
        v.round()
    };
    if !rounded.is_finite() || rounded <= 0.0 {
        return Err(bad_input(
            parameter,
            observed,
            "finite positive estimated duration in seconds",
        ));
    }
    Ok(Tree::Num(format!("{rounded:e}")))
}

fn unmapped(error: impl ToString) -> HandlerFault {
    HandlerFault::Unmapped(error.to_string())
}

fn bad_input(parameter: &str, observed: &str, required: &str) -> HandlerFault {
    let mut fields = argument_fields(parameter, required);
    fields.observed = observed.to_owned();
    fields.required = required.to_owned();
    HandlerFault::Refused {
        code: "FROB-REF-802".to_owned(),
        fields,
    }
}

#[derive(Debug, Clone, Copy)]
struct DesignProfile {
    class: &'static str,
    dof: u64,
    bodies: u64,
    geoms: u64,
}

fn parse_positive_seconds(raw: &str) -> Result<f64, HandlerFault> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(bad_input(
            "seconds",
            raw,
            "positive finite number or rational `p/q`",
        ));
    }
    let val =
        if let Some((num_s, den_s)) = trimmed.split_once('/') {
            let num = num_s.trim().parse::<f64>().map_err(|_| {
                bad_input("seconds", raw, "positive finite number or rational `p/q`")
            })?;
            let den = den_s.trim().parse::<f64>().map_err(|_| {
                bad_input("seconds", raw, "positive finite number or rational `p/q`")
            })?;
            if !num.is_finite() || !den.is_finite() || den <= 0.0 || num <= 0.0 {
                return Err(bad_input(
                    "seconds",
                    raw,
                    "strictly positive rational `p/q` with denominator > 0",
                ));
            }
            num / den
        } else {
            let v = trimmed.parse::<f64>().map_err(|_| {
                bad_input("seconds", raw, "positive finite number or rational `p/q`")
            })?;
            if !v.is_finite() || v <= 0.0 {
                return Err(bad_input("seconds", raw, "strictly positive duration"));
            }
            v
        };
    if !val.is_finite() || val <= 0.0 {
        return Err(bad_input(
            "seconds",
            raw,
            "strictly positive finite duration",
        ));
    }
    Ok(val)
}

/// The estimate contract attributes malformed files and paths to /design
/// (802), and a missing importer to an unlinked mechanism (724). Preserve
/// the original observed values and repair instructions.
fn estimate_input(error: HandlerFault) -> HandlerFault {
    match error {
        HandlerFault::Refused { code, mut fields } => {
            fields.pointer = "/design".into();
            HandlerFault::Refused {
                code: if code == "FROB-REF-790" {
                    "FROB-REF-724"
                } else {
                    "FROB-REF-802"
                }
                .into(),
                fields,
            }
        }
        other => other,
    }
}

fn file_profile(text: &str) -> DesignProfile {
    let bodies = (text.matches("<body").count() + text.matches("<link").count()).max(1) as u64;
    let joints = text.matches("<joint").count() as u64;
    let geoms = (text.matches("<geom").count() + text.matches("<collision").count())
        .max(bodies as usize) as u64;
    let dof = joints + 6;
    let class = if dof >= 24 {
        "humanoid-file"
    } else if dof >= 12 {
        "legged-file"
    } else {
        "mechanism-file"
    };
    DesignProfile {
        class,
        dof,
        bodies,
        geoms,
    }
}

fn resolve_design(
    root: &Path,
    design: &str,
) -> Result<(DesignProfile, String, Option<String>), HandlerFault> {
    if design.trim().is_empty() || design.chars().any(char::is_control) || design.contains('\\') {
        return Err(bad_input(
            "design",
            design,
            "a valid design identifier or workspace-relative `.xml`/`.urdf`/`.fbot` file",
        ));
    }
    if design.starts_with('/') || design.contains("..") {
        return Err(bad_input(
            "design",
            design,
            "a workspace-relative path or catalog design identifier",
        ));
    }

    if super::sim_run::is_robot_file(design) {
        if design.len() > MAX_PATH_BYTES {
            return Err(bad_input(
                "design",
                "path too long",
                "a robot path of at most 512 bytes",
            ));
        }
        // Retain zero-step raw XML sizing on a host with no importer.
        // It cannot issue a validated DesignId for an unbound source.
        #[cfg(not(feature = "referee"))]
        if !design.ends_with(".fbot") {
            let xml = super::documents::read(root, design, "design").map_err(estimate_input)?;
            return Ok((file_profile(&xml), hash_blob(xml.as_bytes()).to_hex(), None));
        }
        let doc = super::design::open(root, design, "design").map_err(estimate_input)?;
        let convert = |e| estimate_input(super::design::refuse(e));
        let id = doc.design.id().map_err(convert)?;
        let profile = match doc.design.source() {
            Some(source) => file_profile(&source.source),
            None => {
                let xml = doc
                    .design
                    .compile(true)
                    .map_err(convert)?
                    .mjcf()
                    .map_err(|e| bad_input("design", &e, "a physical robot model"))?;
                file_profile(&xml)
            }
        };
        return Ok((profile, id.digest().to_hex(), Some(id.to_string())));
    }

    let profile = match design {
        "g1" => DesignProfile {
            class: "humanoid",
            dof: 37,
            bodies: 29,
            geoms: 48,
        },
        "quadruped-12" | "quad-a" | "quad-sym" | "quad-odd-soles" => DesignProfile {
            class: "quadruped",
            dof: 18,
            bodies: 13,
            geoms: 24,
        },
        "two-latch" => DesignProfile {
            class: "latch",
            dof: 4,
            bodies: 4,
            geoms: 8,
        },
        other if other.starts_with("cart") => DesignProfile {
            class: "wheeled-cart",
            dof: 8,
            bodies: 5,
            geoms: 10,
        },
        _ => DesignProfile {
            class: "catalog-generic",
            dof: 18,
            bodies: 13,
            geoms: 24,
        },
    };
    let digest = hash_blob(format!("catalog:{design}").as_bytes()).to_hex();
    Ok((profile, digest, None))
}

#[derive(Debug, Clone, Copy)]
struct SceneProfile {
    class: &'static str,
    mem_mul: f64,
    step_mul: f64,
}

fn resolve_scene(scene: &str) -> Result<SceneProfile, HandlerFault> {
    if scene.trim().is_empty() || scene.chars().any(char::is_control) {
        return Err(bad_input("scene", scene, "a non-empty scene identifier"));
    }
    if scene == "flat" || scene.starts_with("flat:") {
        Ok(SceneProfile {
            class: "flat",
            mem_mul: 1.0,
            step_mul: 1.0,
        })
    } else if scene.starts_with("terrain:") {
        Ok(SceneProfile {
            class: "terrain",
            mem_mul: 1.35,
            step_mul: 1.6,
        })
    } else if scene.starts_with("sill") {
        Ok(SceneProfile {
            class: "sill",
            mem_mul: 1.15,
            step_mul: 1.3,
        })
    } else {
        Ok(SceneProfile {
            class: "custom",
            mem_mul: 1.25,
            step_mul: 1.35,
        })
    }
}

#[derive(Debug, Clone, Copy)]
struct TierProfile {
    name: &'static str,
    step_hz: f64,
    per_world_base_bytes: u64,
    fixed_overhead_bytes: u64,
    us_per_world_step: f64,
    startup_s: f64,
    cores: u32,
    uses_gpu_device: bool,
}

fn resolve_tier(tier: &str) -> Result<TierProfile, HandlerFault> {
    match tier {
        "referee" => Ok(TierProfile {
            name: "referee",
            step_hz: 480.0,
            per_world_base_bytes: 131_072,
            fixed_overhead_bytes: 64 * 1024 * 1024,
            us_per_world_step: 25.0,
            startup_s: 0.25,
            cores: 2,
            uses_gpu_device: false,
        }),
        "batch-cpu" => Ok(TierProfile {
            name: "batch-cpu",
            step_hz: 480.0,
            per_world_base_bytes: 98_304,
            fixed_overhead_bytes: 128 * 1024 * 1024,
            us_per_world_step: 6.0,
            startup_s: 0.4,
            cores: 8,
            uses_gpu_device: false,
        }),
        "gpu-cuda" => Ok(TierProfile {
            name: "gpu-cuda",
            step_hz: 240.0,
            per_world_base_bytes: 65_536,
            fixed_overhead_bytes: 512 * 1024 * 1024,
            us_per_world_step: 0.08,
            startup_s: 2.5,
            cores: 4,
            uses_gpu_device: true,
        }),
        "gpu-metal" => Ok(TierProfile {
            name: "gpu-metal",
            step_hz: 240.0,
            per_world_base_bytes: 65_536,
            fixed_overhead_bytes: 512 * 1024 * 1024,
            us_per_world_step: 0.15,
            startup_s: 2.5,
            cores: 4,
            uses_gpu_device: true,
        }),
        other => Err(bad_input(
            "tier",
            other,
            "one of: referee, batch-cpu, gpu-cuda, gpu-metal",
        )),
    }
}

fn load_compute_registries() -> ComputeRegistries {
    let override_toml = env::var_os("FROB_REGISTRIES_ROOT")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
        .and_then(|p| fs::read_to_string(p.join("compute_envelope.toml")).ok());
    ComputeRegistries::new(override_toml.as_deref())
}

fn today_utc() -> String {
    let us = u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_micros(),
    )
    .unwrap_or(0);
    let ts = utc(us);
    ts.split_once('T')
        .map_or_else(|| "2026-01-01".to_owned(), |(d, _)| d.to_owned())
}

fn estimate_in_root(
    req: &ResolvedRequest,
    root: &Path,
    registries: &ComputeRegistries,
) -> Result<(Tree, bool, String), HandlerFault> {
    let design_arg = req
        .args
        .get("design")
        .and_then(Tree::as_str)
        .unwrap_or_default();
    let scene_arg = req
        .args
        .get("scene")
        .and_then(Tree::as_str)
        .unwrap_or("flat");
    let worlds = match req.args.get("worlds").and_then(Tree::as_int53) {
        Some(w) if w >= 1 => u64::try_from(w).unwrap_or(1),
        Some(w) => return Err(bad_input("worlds", &w.to_string(), "integer >= 1")),
        None => 1,
    };
    let seconds_str = req
        .args
        .get("seconds")
        .and_then(Tree::as_str)
        .unwrap_or("2");
    let tier_str = req
        .args
        .get("tier")
        .and_then(Tree::as_str)
        .unwrap_or("referee");

    let (design, design_digest, design_id) = resolve_design(root, design_arg)?;
    let scene = resolve_scene(scene_arg)?;
    let seconds = parse_positive_seconds(seconds_str)?;
    let tier = resolve_tier(tier_str)?;

    // Deterministic per-world memory footprint: kinematics + contact + solver workspace,
    // rounded up to 4 KiB pages.
    let state_bytes = (design.dof * 16 + design.bodies * 128 + design.geoms * 1536) as f64;
    let scaled = (tier.per_world_base_bytes as f64 + state_bytes) * scene.mem_mul;
    let raw_per_world = if scaled.is_finite() && scaled > 0.0 {
        (scaled.ceil() as u64).max(MIN_PER_WORLD_BYTES)
    } else {
        MIN_PER_WORLD_BYTES
    };
    let per_world_bytes = raw_per_world
        .div_ceil(PAGE_ALIGN_BYTES)
        .checked_mul(PAGE_ALIGN_BYTES)
        .filter(|&bytes| bytes <= MAX_INT53_U64)
        .ok_or_else(|| {
            bad_input(
                "design",
                design_arg,
                "design whose per-world memory fits within exact int53 bytes",
            )
        })?;
    let total_bytes = per_world_bytes
        .checked_mul(worlds)
        .and_then(|world_bytes| tier.fixed_overhead_bytes.checked_add(world_bytes))
        .filter(|&bytes| bytes <= MAX_INT53_U64)
        .ok_or_else(|| {
            let max_worlds =
                MAX_INT53_U64.saturating_sub(tier.fixed_overhead_bytes) / per_world_bytes;
            bad_input(
                "worlds",
                &worlds.to_string(),
                &format!(
                    "world count <= {max_worlds} so estimated memory fits within exact int53 bytes"
                ),
            )
        })?;

    // Analytical step-time estimate with wide honest uncalibrated 90% interval (GATE-TETHER-11).
    let steps = (seconds * tier.step_hz).ceil().max(1.0);
    if !steps.is_finite() {
        return Err(bad_input(
            "seconds",
            seconds_str,
            "duration whose step count fits in finite binary64",
        ));
    }
    let complexity_scale = ((design.dof as f64 / 18.0).max(0.5)) * scene.step_mul;
    let per_step_s = (tier.us_per_world_step * 1e-6) * complexity_scale;
    let per_world_compute_s = steps * per_step_s;
    let per_world_hi_s = ((tier.startup_s + per_world_compute_s).max(0.01) * 2.5).max(0.005);
    if !per_world_compute_s.is_finite() || !per_world_hi_s.is_finite() {
        return Err(bad_input(
            "seconds",
            seconds_str,
            "duration whose estimated time interval fits in finite binary64 seconds",
        ));
    }
    let compute_s = per_world_compute_s * (worlds as f64);
    let point_s = (tier.startup_s + compute_s).max(0.01);
    let lo_s = (point_s * 0.5).max(0.005);
    let hi_s = (point_s * 2.5).max(lo_s);
    if !(compute_s.is_finite() && point_s.is_finite() && lo_s.is_finite() && hi_s.is_finite()) {
        return Err(bad_input(
            "worlds",
            &worlds.to_string(),
            "world count whose estimated time interval fits in finite binary64 seconds",
        ));
    }

    let time_lo = format_positive_seconds(lo_s, "seconds", seconds_str)?;
    let time_hi = format_positive_seconds(hi_s, "seconds", seconds_str)?;
    let (dev_lo, dev_hi) = if tier.uses_gpu_device {
        (time_lo.clone(), time_hi.clone())
    } else {
        (Tree::Num("0".to_owned()), Tree::Num("0".to_owned()))
    };

    let scope = req
        .common
        .envelope_scope
        .as_deref()
        .unwrap_or("adhoc")
        .to_owned();
    let policy = registries.decision();
    let today = today_utc();
    let active = class_in_force(&scope, policy, &today);

    let wall_s_upper = if hi_s >= u64::MAX as f64 {
        u64::MAX
    } else {
        (hi_s.ceil() as u64).max(1)
    };
    let demand = Demand {
        scope: scope.clone(),
        machine: "estimate".to_owned(),
        memory_bytes: total_bytes.max(1),
        cores: tier.cores,
        devices: vec![0],
        wall_s_upper,
    };
    let needed = needed_class(&demand, 0, policy);
    let needed_label = needed.map_or_else(|| "above-E3".to_owned(), |c| c.to_string());
    let in_force_label = active.class.to_string();

    let mem_cap_bytes = active.limits.mem_gib.saturating_mul(GIB);
    let largest_worlds_that_fit =
        mem_cap_bytes.saturating_sub(tier.fixed_overhead_bytes) / per_world_bytes;
    let mem_fits = total_bytes <= mem_cap_bytes;
    let wall_fits = wall_s_upper <= active.limits.wall_s_per_run;
    let class_fits = needed.is_some_and(|c| c <= active.class);
    let fits = mem_fits && wall_fits && class_fits;

    let stratum = format!("{}/{}/{}", tier.name, design.class, scene.class);
    let fp_material = format!(
        "frob.sim.estimate/1\0{design_digest}\0{scene_arg}\0{worlds}\0{seconds_str}\0{}\0{}\0{scope}",
        tier.name,
        registries.digest().to_hex()
    );
    let fingerprint = format!("est:{}", &hash_blob(fp_material.as_bytes()).to_hex()[..16]);

    let mut fields = vec![
        (
            "memory".to_owned(),
            Tree::Obj(vec![
                ("total_bytes".to_owned(), num_u64(total_bytes)),
                ("per_world_bytes".to_owned(), num_u64(per_world_bytes)),
                ("fits".to_owned(), Tree::Bool(mem_fits)),
                (
                    "largest_worlds_that_fit".to_owned(),
                    num_u64(largest_worlds_that_fit),
                ),
            ]),
        ),
        (
            "time".to_owned(),
            Tree::Obj(vec![
                ("lo_s".to_owned(), time_lo),
                ("hi_s".to_owned(), time_hi),
                ("level".to_owned(), Tree::Num("0.9".to_owned())),
                ("calibrated".to_owned(), Tree::Bool(false)),
                ("stratum".to_owned(), text(&stratum)),
            ]),
        ),
        (
            "device_seconds".to_owned(),
            Tree::Obj(vec![("lo".to_owned(), dev_lo), ("hi".to_owned(), dev_hi)]),
        ),
        (
            "envelope".to_owned(),
            Tree::Obj(vec![
                ("needed".to_owned(), text(&needed_label)),
                ("in_force".to_owned(), text(&in_force_label)),
            ]),
        ),
        ("fingerprint".to_owned(), text(&fingerprint)),
    ];
    if let Some(id) = design_id {
        fields.push(("design_id".into(), text(id)));
    }
    let body = Tree::Obj(fields);

    Ok((body, fits, design_digest))
}

fn sim_estimate(
    cx: &DispatchCx,
    req: &ResolvedRequest,
    _ctx: &HandlerContext<'_>,
    _sink: &mut dyn ProgressEmit,
) -> Result<Envelope, HandlerFault> {
    cx.checkpoint().map_err(unmapped)?;
    let registries = load_compute_registries();
    let (body_tree, fits, design_digest) = estimate_in_root(req, Path::new("."), &registries)?;
    let body = JsonBody::from_term(&body_tree).map_err(unmapped)?;
    let product = ClaimProduct::estimated(
        ClaimKind::KnownAnswer,
        InputRef::new(hash_blob(design_digest.as_bytes()), "/result"),
        Scope::default(),
        TierMeet::Static,
        DetClass::D0Exact,
        RealityScope::NoClaim,
        FlagSet::new(),
    );
    let evidence = EvidenceBlock::from_claim_product(&product, &format!("m:{design_digest}"))
        .map_err(unmapped)?;
    let build = if fits {
        Envelope::completed
    } else {
        Envelope::completed_with_findings
    };
    build(&req.verb, body, evidence, Cost::ZERO).map_err(unmapped)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use frob_core::json::INT53_MAX;

    use crate::dispatch::{Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request};
    use crate::envelope::{Schema, Tree, embedded_registry, envelope_schema};
    use crate::handlers::handler_table;
    use crate::registry::{VERBS, lookup, lookup_input_schema, lookup_schema};

    fn run_sim_estimate(body: &str) -> crate::dispatch::WireEnvelope {
        let entry = *lookup("sim.estimate").expect("sim.estimate registered");
        let reg = embedded_registry().expect("embedded refusals");
        let raw = lookup_input_schema(entry.name).expect("input schema");
        let merged = entry
            .input_schema_with_common_fields_json(raw)
            .expect("merge common");
        let mut schemas = BTreeMap::new();
        schemas.insert(
            entry.name.to_owned(),
            InputSchema::compile_for(&entry, &merged, reg).expect("compile"),
        );
        let pipeline = Pipeline::new(VERBS.to_vec(), schemas, reg.clone());
        let runner = InProcess::new(pipeline, handler_table());
        let req = Request::new(entry.name, Tree::parse(body.as_bytes()).expect("parse"));
        let (_, env) = runner
            .submit(&DispatchCx::new(), &req)
            .expect("submit")
            .into_parts()
            .expect("terminal envelope");
        envelope_schema(&entry)
            .expect("compile sim.estimate envelope schema")
            .validate(env.tree())
            .expect("sim.estimate wire envelope must validate against frob.envelope/1");
        env
    }

    fn validate_output(result: &Tree) {
        let raw = lookup_schema("frob.sim.estimate.out/1").expect("output schema");
        Schema::compile(Tree::parse(raw.as_bytes()).expect("parse"))
            .expect("compile")
            .validate(result)
            .expect("sim.estimate result must validate against frob.sim.estimate.out/1");
    }

    #[test]
    fn estimate_sizes_the_bound_document_and_refuses_missing_designs() {
        use frob_design::{Design, Family};
        let root = std::env::temp_dir().join(format!(
            "frob-estimate-design-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir(&root).unwrap();
        let design = Design::new(Family::Cart).unwrap();
        let count = design.compile(true).unwrap().bodies.len();
        let bytes = design.canonical_bytes().unwrap();
        for name in ["first.fbot", "second.fbot"] {
            std::fs::write(root.join(name), bytes.as_bytes()).unwrap();
            let (profile, hash, id) = super::resolve_design(&root, name).unwrap();
            assert_eq!(hash, design.id().unwrap().digest().to_hex());
            assert_eq!(id, Some(design.id().unwrap().to_string()));
            assert_eq!(profile.bodies, count as u64);
            assert_eq!(profile.dof, 10);
            assert_eq!(profile.geoms, 19);
        }
        std::fs::write(root.join("bad.fbot"), b"{}").unwrap();
        for name in ["bad.fbot", "absent.fbot", "../first.fbot"] {
            let refusal = super::resolve_design(&root, name).unwrap_err();
            assert!(
                matches!(refusal,crate::envelope::HandlerFault::Refused{code,fields} if code=="FROB-REF-802" && fields.pointer=="/design")
            );
        }
    }

    #[test]
    fn registry_example_quad_a_stairs_2048_worlds_fits_e0_and_validates() {
        let env = run_sim_estimate(
            r#"{"design":"quad-a","scene":"terrain:stairs@0.4","worlds":2048,"seconds":"20","tier":"gpu-cuda"}"#,
        );
        assert_eq!(env.exit().code(), 0, "{}", env.as_str());
        assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(true)));
        let res = env.tree().get("result").expect("result");
        validate_output(res);
        assert_eq!(
            res.get("memory").and_then(|m| m.get("fits")),
            Some(&Tree::Bool(true))
        );
        assert_eq!(
            res.get("time").and_then(|t| t.get("calibrated")),
            Some(&Tree::Bool(false))
        );
        assert_eq!(
            res.get("envelope")
                .and_then(|e| e.get("in_force"))
                .and_then(Tree::as_str),
            Some("E0")
        );
        assert_eq!(
            res.get("envelope")
                .and_then(|e| e.get("needed"))
                .and_then(Tree::as_str),
            Some("E0")
        );
        assert!(
            res.get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64)
                .unwrap()
                > 0.0
        );
    }

    #[test]
    fn estimate_scales_monotonically_and_flags_over_e0_requests_exit_2() {
        let small =
            run_sim_estimate(r#"{"design":"g1","worlds":1,"seconds":"2","tier":"referee"}"#);
        assert_eq!(small.exit().code(), 0, "{}", small.as_str());
        let s_res = small.tree().get("result").unwrap();
        validate_output(s_res);
        assert_eq!(
            s_res
                .get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64),
            Some(0.0),
            "CPU referee tier must report 0 GPU device seconds"
        );

        let huge_mem =
            run_sim_estimate(r#"{"design":"g1","worlds":500000,"seconds":"2","tier":"referee"}"#);
        assert_eq!(huge_mem.exit().code(), 2, "{}", huge_mem.as_str());
        assert_eq!(huge_mem.tree().get("ok"), Some(&Tree::Bool(true)));
        let h_res = huge_mem.tree().get("result").unwrap();
        validate_output(h_res);
        assert_eq!(
            h_res.get("memory").and_then(|m| m.get("fits")),
            Some(&Tree::Bool(false))
        );
        assert_ne!(
            h_res
                .get("envelope")
                .and_then(|e| e.get("needed"))
                .and_then(Tree::as_str),
            Some("E0")
        );

        let small_bytes = s_res
            .get("memory")
            .and_then(|m| m.get("total_bytes"))
            .and_then(Tree::as_int53)
            .unwrap();
        let huge_bytes = h_res
            .get("memory")
            .and_then(|m| m.get("total_bytes"))
            .and_then(Tree::as_int53)
            .unwrap();
        assert!(huge_bytes > small_bytes);
    }

    #[test]
    fn refuses_bad_seconds_and_path_traversal_with_802() {
        for bad in [
            r#"{"design":"g1","seconds":"0"}"#,
            r#"{"design":"g1","seconds":"-2"}"#,
            r#"{"design":"g1","seconds":"1/0"}"#,
            r#"{"design":"../escape.xml"}"#,
            r#"{"design":"/etc/passwd.xml"}"#,
        ] {
            let env = run_sim_estimate(bad);
            assert_eq!(
                env.refusal_code(),
                Some("FROB-REF-802"),
                "{bad} -> {}",
                env.as_str()
            );
        }
    }

    #[test]
    fn refuses_overflowing_seconds_with_802_instead_of_zero_time() {
        for (body, expected_ptr, expected_obs) in [
            (
                r#"{"design":"g1","tier":"gpu-cuda","seconds":"1e308","worlds":1}"#,
                "/seconds",
                "1e308",
            ),
            (
                r#"{"design":"g1","tier":"referee","seconds":"1e306","worlds":1}"#,
                "/seconds",
                "1e306",
            ),
            (
                r#"{"design":"g1","tier":"referee","seconds":"1e305","worlds":1000000}"#,
                "/worlds",
                "1000000",
            ),
        ] {
            let env = run_sim_estimate(body);
            assert_eq!(env.exit().code(), 3, "{body} -> {}", env.as_str());
            assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(false)));
            assert_eq!(env.refusal_code(), Some("FROB-REF-802"), "{}", env.as_str());
            let refusal = env.tree().get("refusal").expect("refusal block");
            assert_eq!(
                refusal.get("pointer").and_then(Tree::as_str),
                Some(expected_ptr),
                "{body} -> {}",
                env.as_str()
            );
            assert_eq!(
                refusal.get("observed").and_then(Tree::as_str),
                Some(expected_obs),
                "{body} -> {}",
                env.as_str()
            );
        }
    }

    #[test]
    fn refuses_unrepresentable_world_counts_with_802_instead_of_990() {
        // Confirm exact per-world memory for g1 on gpu-cuda to test the exact int53 byte boundary.
        let one = run_sim_estimate(r#"{"design":"g1","worlds":1,"seconds":"1","tier":"gpu-cuda"}"#);
        assert_eq!(one.exit().code(), 0, "{}", one.as_str());
        let one_mem = one.tree().get("result").unwrap().get("memory").unwrap();
        let per_world = one_mem
            .get("per_world_bytes")
            .and_then(Tree::as_int53)
            .unwrap() as u64;
        let fixed_overhead =
            one_mem.get("total_bytes").and_then(Tree::as_int53).unwrap() as u64 - per_world;
        let max_worlds = ((INT53_MAX as u64) - fixed_overhead) / per_world;

        for body in [
            format!(r#"{{"design":"g1","worlds":{INT53_MAX},"seconds":"1","tier":"referee"}}"#),
            format!(r#"{{"design":"g1","worlds":{INT53_MAX},"seconds":"1","tier":"gpu-cuda"}}"#),
            format!(
                r#"{{"design":"g1","worlds":{},"seconds":"1","tier":"gpu-cuda"}}"#,
                max_worlds + 1
            ),
        ] {
            let env = run_sim_estimate(&body);
            assert_eq!(env.exit().code(), 3, "{body} -> {}", env.as_str());
            assert_eq!(env.tree().get("ok"), Some(&Tree::Bool(false)));
            assert_eq!(env.refusal_code(), Some("FROB-REF-802"), "{}", env.as_str());
            let refusal = env.tree().get("refusal").expect("refusal block");
            assert_eq!(
                refusal.get("pointer").and_then(Tree::as_str),
                Some("/worlds"),
                "{body} -> {}",
                env.as_str()
            );
        }

        // The exact maximum representable world count stays a clean over-budget exit 2.
        let at_cap = run_sim_estimate(&format!(
            r#"{{"design":"g1","worlds":{max_worlds},"seconds":"1","tier":"gpu-cuda"}}"#
        ));
        assert_eq!(at_cap.exit().code(), 2, "{}", at_cap.as_str());
        assert_eq!(at_cap.tree().get("ok"), Some(&Tree::Bool(true)));
        let res = at_cap.tree().get("result").unwrap();
        validate_output(res);
        let total = res
            .get("memory")
            .and_then(|m| m.get("total_bytes"))
            .and_then(Tree::as_int53)
            .expect("exact int53 total_bytes");
        assert!(total <= INT53_MAX);
        assert_eq!(
            total as u64,
            fixed_overhead + per_world * max_worlds,
            "byte total must be exact with no saturation or rounding loss"
        );
        assert_eq!(
            res.get("memory").and_then(|m| m.get("fits")),
            Some(&Tree::Bool(false))
        );
        let lo_s = res
            .get("time")
            .and_then(|t| t.get("lo_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        let hi_s = res
            .get("time")
            .and_then(|t| t.get("hi_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        assert!(lo_s > 0.0 && lo_s.is_finite() && hi_s >= lo_s && hi_s.is_finite());
        assert_eq!(
            res.get("device_seconds")
                .and_then(|d| d.get("lo"))
                .and_then(Tree::as_f64),
            Some(lo_s)
        );
        assert_eq!(
            res.get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64),
            Some(hi_s)
        );
    }

    #[test]
    fn finite_large_and_normal_estimates_preserve_nonzero_time_and_tier_device_seconds() {
        // Large finite duration stays nonzero and valid on both GPU and CPU tiers.
        let gpu_huge_t =
            run_sim_estimate(r#"{"design":"g1","tier":"gpu-cuda","seconds":"1e305","worlds":1}"#);
        assert_eq!(gpu_huge_t.exit().code(), 2, "{}", gpu_huge_t.as_str());
        assert_eq!(gpu_huge_t.tree().get("ok"), Some(&Tree::Bool(true)));
        let g_res = gpu_huge_t.tree().get("result").unwrap();
        validate_output(g_res);
        let g_lo = g_res
            .get("time")
            .and_then(|t| t.get("lo_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        let g_hi = g_res
            .get("time")
            .and_then(|t| t.get("hi_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        assert!(g_lo > 0.0 && g_lo.is_finite() && g_hi >= g_lo && g_hi.is_finite());
        assert_eq!(
            g_res
                .get("device_seconds")
                .and_then(|d| d.get("lo"))
                .and_then(Tree::as_f64),
            Some(g_lo)
        );
        assert_eq!(
            g_res
                .get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64),
            Some(g_hi)
        );
        assert_eq!(
            g_res
                .get("envelope")
                .and_then(|e| e.get("needed"))
                .and_then(Tree::as_str),
            Some("above-E3")
        );

        let cpu_huge_t =
            run_sim_estimate(r#"{"design":"g1","tier":"referee","seconds":"1e305","worlds":1}"#);
        assert_eq!(cpu_huge_t.exit().code(), 2, "{}", cpu_huge_t.as_str());
        let c_res = cpu_huge_t.tree().get("result").unwrap();
        validate_output(c_res);
        let c_lo = c_res
            .get("time")
            .and_then(|t| t.get("lo_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        let c_hi = c_res
            .get("time")
            .and_then(|t| t.get("hi_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        assert!(c_lo > 0.0 && c_lo.is_finite() && c_hi >= c_lo && c_hi.is_finite());
        assert_eq!(
            c_res
                .get("device_seconds")
                .and_then(|d| d.get("lo"))
                .and_then(Tree::as_f64),
            Some(0.0)
        );
        assert_eq!(
            c_res
                .get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64),
            Some(0.0)
        );

        // Ordinary over-budget GPU request stays exit 2 with nonzero device_seconds.
        let gpu_over_mem =
            run_sim_estimate(r#"{"design":"g1","tier":"gpu-cuda","worlds":200000,"seconds":"2"}"#);
        assert_eq!(gpu_over_mem.exit().code(), 2, "{}", gpu_over_mem.as_str());
        assert_eq!(gpu_over_mem.tree().get("ok"), Some(&Tree::Bool(true)));
        let om_res = gpu_over_mem.tree().get("result").unwrap();
        validate_output(om_res);
        assert_eq!(
            om_res.get("memory").and_then(|m| m.get("fits")),
            Some(&Tree::Bool(false))
        );
        assert_ne!(
            om_res
                .get("envelope")
                .and_then(|e| e.get("needed"))
                .and_then(Tree::as_str),
            Some("E0")
        );
        let om_lo = om_res
            .get("time")
            .and_then(|t| t.get("lo_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        let om_hi = om_res
            .get("time")
            .and_then(|t| t.get("hi_s"))
            .and_then(Tree::as_f64)
            .unwrap();
        assert!(om_lo > 0.0 && om_hi >= om_lo);
        assert_eq!(
            om_res
                .get("device_seconds")
                .and_then(|d| d.get("lo"))
                .and_then(Tree::as_f64),
            Some(om_lo)
        );
        assert_eq!(
            om_res
                .get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64),
            Some(om_hi)
        );

        // Verify all four tiers: CPU tiers report zero device_seconds, GPU tiers report nonzero.
        for (tier, expects_gpu) in [
            ("referee", false),
            ("batch-cpu", false),
            ("gpu-cuda", true),
            ("gpu-metal", true),
        ] {
            let env = run_sim_estimate(&format!(
                r#"{{"design":"g1","tier":"{tier}","worlds":1,"seconds":"1e-9"}}"#
            ));
            assert_eq!(env.exit().code(), 0, "{tier} -> {}", env.as_str());
            let res = env.tree().get("result").unwrap();
            validate_output(res);
            let lo_s = res
                .get("time")
                .and_then(|t| t.get("lo_s"))
                .and_then(Tree::as_f64)
                .unwrap();
            let hi_s = res
                .get("time")
                .and_then(|t| t.get("hi_s"))
                .and_then(Tree::as_f64)
                .unwrap();
            let d_lo = res
                .get("device_seconds")
                .and_then(|d| d.get("lo"))
                .and_then(Tree::as_f64)
                .unwrap();
            let d_hi = res
                .get("device_seconds")
                .and_then(|d| d.get("hi"))
                .and_then(Tree::as_f64)
                .unwrap();
            assert!(lo_s > 0.0 && hi_s >= lo_s, "{tier}");
            if expects_gpu {
                assert_eq!((d_lo, d_hi), (lo_s, hi_s), "{tier}");
            } else {
                assert_eq!((d_lo, d_hi), (0.0, 0.0), "{tier}");
            }
        }
    }
}
