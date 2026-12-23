//! `frob sim estimate` (`BD-219`, `VERBS-sim`): static, zero-step simulation cost, memory,
//! capacity, and compute-envelope sizing against `registries/compute_envelope.toml`.
//!
//! Never steps physics, creates no ledger rows, charges `Cost::ZERO`, and reports an honest
//! uncalibrated 90% interval (`calibrated: false`) until >= 19 held-out telemetry points exist
//! per stratum (`GATE-TETHER-11`).
//!
//! Determinism class `D0`; zero `unsafe`; zero stdout/stderr printing (rule L-7); works in
//! default builds without `frob-fsim` (`UBR-03`).

#![allow(clippy::result_large_err)]

use std::env;
use std::fs::{self, File, Metadata};
use std::io::Read as _;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt as _;
use std::path::{Component, Path};
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use frob_core::envelope::{Demand, GIB, class_in_force, needed_class, utc};
use frob_core::evidence::{
    ClaimKind, ClaimProduct, DetClass, FlagSet, InputRef, RealityScope, Scope, TierMeet,
};
use frob_core::id::hash_blob;
use frob_core::registries::ComputeRegistries;

use crate::dispatch::in_process::FnHandler;
use crate::dispatch::{DispatchCx, HandlerContext, HandlerTable, ProgressEmit, ResolvedRequest};
use crate::envelope::{Cost, Envelope, EvidenceBlock, HandlerFault, JsonBody, Tree};
use crate::operator::argument_fields;

const MAX_PATH_BYTES: usize = 512;
const MAX_ROBOT_BYTES: u64 = 4 * 1024 * 1024;
const PAGE_ALIGN_BYTES: u64 = 4096;
const MIN_PER_WORLD_BYTES: u64 = 32_768;

pub(super) fn register(table: &mut HandlerTable) {
    table.register("sim.estimate", Arc::new(FnHandler(sim_estimate)));
}

fn text(s: impl ToString) -> Tree {
    Tree::Str(s.to_string())
}

fn num_u64(n: u64) -> Tree {
    Tree::Num(n.to_string())
}

fn num_f64(v: f64) -> Tree {
    let clean = if !v.is_finite() || v == 0.0 { 0.0 } else { v };
    let rounded = (clean * 1_000.0).round() / 1_000.0;
    let final_v = if rounded == 0.0 { 0.0 } else { rounded };
    Tree::Num(format!("{final_v}"))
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

fn read_jailed_robot_bytes(root: &Path, rel: &str) -> Result<Vec<u8>, HandlerFault> {
    if rel.len() > MAX_PATH_BYTES {
        return Err(bad_input(
            "design",
            "too-long",
            "a workspace-relative robot file",
        ));
    }
    if rel.chars().any(char::is_control) || rel.contains('\\') {
        return Err(bad_input(
            "design",
            rel,
            "a workspace-relative robot path without control characters or backslashes",
        ));
    }
    let mut path = root.to_path_buf();
    let mut checked: Option<Metadata> = None;
    for component in Path::new(rel).components() {
        match component {
            Component::Normal(part) => path.push(part),
            Component::CurDir => continue,
            Component::ParentDir => {
                return Err(bad_input(
                    "design",
                    rel,
                    "a workspace-relative robot path (`..` traversal is forbidden)",
                ));
            }
            Component::RootDir | Component::Prefix(_) => {
                return Err(bad_input(
                    "design",
                    rel,
                    "a workspace-relative robot path (absolute paths are forbidden)",
                ));
            }
        }
        let meta = fs::symlink_metadata(&path).map_err(|e| {
            bad_input(
                "design",
                &format!("{rel}: {}", e.kind()),
                "a readable workspace-relative robot file",
            )
        })?;
        if meta.is_symlink() {
            return Err(bad_input("design", rel, "a non-symlink robot file"));
        }
        checked = Some(meta);
    }
    let checked = checked
        .filter(Metadata::is_file)
        .ok_or_else(|| bad_input("design", rel, "a regular robot file"))?;
    let file = File::open(&path).map_err(|e| {
        bad_input(
            "design",
            &format!("{rel}: {}", e.kind()),
            "a readable robot file",
        )
    })?;
    #[cfg(unix)]
    {
        let opened = file.metadata().map_err(|e| {
            bad_input(
                "design",
                &format!("{rel}: {}", e.kind()),
                "a readable robot file",
            )
        })?;
        if (opened.dev(), opened.ino()) != (checked.dev(), checked.ino()) {
            return Err(bad_input("design", rel, "a non-symlink regular robot file"));
        }
    }
    #[cfg(not(unix))]
    let _ = checked;
    let mut bytes = Vec::new();
    file.take(MAX_ROBOT_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|e| bad_input("design", &e.to_string(), "readable robot file"))?;
    if bytes.len() as u64 > MAX_ROBOT_BYTES {
        return Err(bad_input(
            "design",
            "file-too-large",
            &format!("a robot file of at most {MAX_ROBOT_BYTES} bytes"),
        ));
    }
    Ok(bytes)
}

fn resolve_design(root: &Path, design: &str) -> Result<(DesignProfile, String), HandlerFault> {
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

    if design.ends_with(".xml") || design.ends_with(".urdf") {
        let bytes = read_jailed_robot_bytes(root, design)?;
        let text = String::from_utf8_lossy(&bytes);
        let bodies = (text.matches("<body").count() + text.matches("<link").count()).max(1) as u64;
        let joints = text.matches("<joint").count().max(1) as u64;
        let geoms = (text.matches("<geom").count() + text.matches("<collision").count())
            .max(bodies as usize) as u64;
        let dof = (joints + 6).max(6);
        let class = if dof >= 24 {
            "humanoid-file"
        } else if dof >= 12 {
            "legged-file"
        } else {
            "mechanism-file"
        };
        let digest = hash_blob(&bytes).to_hex();
        return Ok((
            DesignProfile {
                class,
                dof,
                bodies,
                geoms,
            },
            digest,
        ));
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
    Ok((profile, digest))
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

    let (design, design_digest) = resolve_design(root, design_arg)?;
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
    let per_world_bytes = raw_per_world.div_ceil(PAGE_ALIGN_BYTES) * PAGE_ALIGN_BYTES;
    let total_bytes = tier
        .fixed_overhead_bytes
        .saturating_add(per_world_bytes.saturating_mul(worlds));

    // Analytical step-time estimate with wide honest uncalibrated 90% interval (GATE-TETHER-11).
    let steps = (seconds * tier.step_hz).ceil().max(1.0);
    let complexity_scale = ((design.dof as f64 / 18.0).max(0.5)) * scene.step_mul;
    let compute_s = (worlds as f64) * steps * (tier.us_per_world_step * 1e-6) * complexity_scale;
    let point_s = (tier.startup_s + compute_s).max(0.01);
    let lo_s = (point_s * 0.5).max(0.005);
    let hi_s = (point_s * 2.5).max(lo_s);

    let (dev_lo, dev_hi) = if tier.uses_gpu_device {
        (lo_s, hi_s)
    } else {
        (0.0, 0.0)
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

    let wall_s_upper = if !hi_s.is_finite() || hi_s >= u64::MAX as f64 {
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

    let body = Tree::Obj(vec![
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
                ("lo_s".to_owned(), num_f64(lo_s)),
                ("hi_s".to_owned(), num_f64(hi_s)),
                ("level".to_owned(), Tree::Num("0.9".to_owned())),
                ("calibrated".to_owned(), Tree::Bool(false)),
                ("stratum".to_owned(), text(&stratum)),
            ]),
        ),
        (
            "device_seconds".to_owned(),
            Tree::Obj(vec![
                ("lo".to_owned(), num_f64(dev_lo)),
                ("hi".to_owned(), num_f64(dev_hi)),
            ]),
        ),
        (
            "envelope".to_owned(),
            Tree::Obj(vec![
                ("needed".to_owned(), text(&needed_label)),
                ("in_force".to_owned(), text(&in_force_label)),
            ]),
        ),
        ("fingerprint".to_owned(), text(&fingerprint)),
    ]);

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

    use crate::dispatch::{Dispatch, DispatchCx, InProcess, InputSchema, Pipeline, Request};
    use crate::envelope::{Schema, Tree, embedded_registry};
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
}
