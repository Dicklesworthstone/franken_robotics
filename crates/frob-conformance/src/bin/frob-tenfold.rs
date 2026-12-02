//! Operator tool of the adjudicator and gate runner for the FrankenRobotics
//! ten-fold comparative benchmark harness (bead `N39a-01`, §39.1).
//!
//! Not a `frob` product verb and never exposed over MCP (`ADR-GAUNT-01`).
//! Reads and writes only the gate store `tenfold/<gate>/` and harness records;
//! never reads or writes `registries/gates.toml`.

#![forbid(unsafe_code)]
#![allow(clippy::print_stdout, clippy::print_stderr)]

use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use frob_cert::json::{JsonValue, serialize_canonical};
use frob_conformance::tenfold::canon::{
    SchemaKind, check_record_bytes, content_address, parse_json_strict, require_str,
};
use frob_conformance::tenfold::clock::{
    AdjudicationLabel, AgentSamplingSeed, CampaignRecord, CampaignSeeds,
    DEFAULT_LATE_ADJUDICATION_GRACE_MS, DEFAULT_POLL_INTERVAL_MS, DEFAULT_TERMINATION_GRACE_MS,
    MissionAnswerKind, PreconditionRefusal, PreconditionRegistry, TimedCampaignConfig,
    run_timed_campaign, write_overturn_record,
};
use frob_conformance::tenfold::ids::{
    Arm, CampaignIndex, FamilyId, GateId, Hash32, Millis, MissionHash, Regime, StratumId,
};
use frob_conformance::tenfold::phase::{
    AttributionWindow, attribute_exclusive, parse_intervals_bytes,
};
use frob_conformance::tenfold::refusal::{EXIT_REFUSAL_INPUT, TenfoldRefusal};
use frob_conformance::tenfold::store::GateStore;

const HELP: &str = "\
usage: frob-tenfold <command> [subcommand] [args]

Operator tool of the adjudicator and gate runner for the ten-fold harness (N39a-01, N39a-03, N39a-23).
Not a product `frob` verb; never writes `registries/gates.toml`.

Commands:
  record check <file>                     Strictly validate a harness record; exit 0 or refusal code (3/9)
  record address [--allow-blank] <file>   Print the `b3:` BLAKE3 content address of a harness record
  record canon <file>                     Emit unique canonical JSON bytes for a valid harness record
  store init <dir> --gate <gate>          Create the append-only gate store directory layout
  campaign start [flags] -- <arm-cmd...>  Run a timed campaign under the harness clock T (N39a-03)
  campaign verify <campaign.json>         Verify self-hash and pure D0 classification of campaign.json
  campaign overturn <campaign.json> --store <dir> --reason <text>
                                          Append a superseding `overturned` record charged H_s (N39a-03)
  phase attribute <intervals.ndjson> --t0 <ms> --stop <ms> [--cap-breach-horizon <ms>]
                                          Compute the exclusive phase table as canonical JSON (N39a-23)
  --help, -h                              Show this help message

Exit codes:
  0  valid / success
  3  usage error or structural/schema refusal
  9  integrity refusal (record-hash-mismatch or store-overwrite)
";

fn write_stdout(text: &str) {
    let _ = io::stdout().write_all(text.as_bytes());
}

fn write_stderr(text: &str) {
    let _ = io::stderr().write_all(text.as_bytes());
}

fn run_record(args: &[String]) -> u8 {
    let Some(sub) = args.first().map(String::as_str) else {
        write_stderr("usage: frob-tenfold record <check|address|canon> <file>\n");
        return EXIT_REFUSAL_INPUT;
    };

    match sub {
        "check" => {
            if args.len() != 2 {
                write_stderr("usage: frob-tenfold record check <file>\n");
                return EXIT_REFUSAL_INPUT;
            }
            let path = &args[1];
            let bytes = match fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    write_stderr(&format!("frob-tenfold: unreadable file `{path}`: {e}\n"));
                    return EXIT_REFUSAL_INPUT;
                }
            };
            match check_record_bytes(&bytes) {
                Ok(checked) => {
                    let obj = JsonValue::Obj(vec![
                        (
                            "address".to_owned(),
                            JsonValue::Str(checked.address.to_b3_string()),
                        ),
                        ("gate".to_owned(), JsonValue::Str(checked.gate.as_string())),
                        (
                            "schema".to_owned(),
                            JsonValue::Str(checked.schema.as_str().to_owned()),
                        ),
                        ("status".to_owned(), JsonValue::Str("ok".to_owned())),
                    ]);
                    write_stdout(&format!("{}\n", serialize_canonical(&obj)));
                    0
                }
                Err(refusal) => {
                    write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                    refusal.exit_code()
                }
            }
        }
        "address" => {
            let (allow_blank, path) = match args.len() {
                2 => (false, &args[1]),
                3 if args[1] == "--allow-blank" => (true, &args[2]),
                _ => {
                    write_stderr("usage: frob-tenfold record address [--allow-blank] <file>\n");
                    return EXIT_REFUSAL_INPUT;
                }
            };
            let bytes = match fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    write_stderr(&format!("frob-tenfold: unreadable file `{path}`: {e}\n"));
                    return EXIT_REFUSAL_INPUT;
                }
            };
            if allow_blank {
                let val = match parse_json_strict(&bytes) {
                    Ok(v) => v,
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                };
                let schema_str = match require_str(&val, "", "schema") {
                    Ok(s) => s,
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                };
                let schema = match SchemaKind::parse(schema_str) {
                    Ok(s) => s,
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                };
                match content_address(&val, schema) {
                    Ok(addr) => {
                        write_stdout(&format!("{}\n", addr.to_b3_string()));
                        0
                    }
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        refusal.exit_code()
                    }
                }
            } else {
                match check_record_bytes(&bytes) {
                    Ok(checked) => {
                        write_stdout(&format!("{}\n", checked.address.to_b3_string()));
                        0
                    }
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        refusal.exit_code()
                    }
                }
            }
        }
        "canon" => {
            if args.len() != 2 {
                write_stderr("usage: frob-tenfold record canon <file>\n");
                return EXIT_REFUSAL_INPUT;
            }
            let path = &args[1];
            let bytes = match fs::read(path) {
                Ok(b) => b,
                Err(e) => {
                    write_stderr(&format!("frob-tenfold: unreadable file `{path}`: {e}\n"));
                    return EXIT_REFUSAL_INPUT;
                }
            };
            match check_record_bytes(&bytes) {
                Ok(checked) => {
                    let _ = io::stdout().write_all(&checked.canonical_bytes);
                    0
                }
                Err(refusal) => {
                    write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                    refusal.exit_code()
                }
            }
        }
        other => {
            write_stderr(&format!(
                "frob-tenfold: unknown record subcommand `{other}`\n{HELP}"
            ));
            EXIT_REFUSAL_INPUT
        }
    }
}

fn run_store(args: &[String]) -> u8 {
    if args.len() != 4 || args[0] != "init" || args[2] != "--gate" {
        write_stderr("usage: frob-tenfold store init <dir> --gate <gate>\n");
        return EXIT_REFUSAL_INPUT;
    }
    let root = PathBuf::from(&args[1]);
    let gate = match GateId::parse(&args[3], "/gate") {
        Ok(g) => g,
        Err(refusal) => {
            write_stdout(&format!("{}\n", refusal.to_canonical_json()));
            return refusal.exit_code();
        }
    };
    let store = GateStore::new(root, gate);
    match store.init_dirs() {
        Ok(()) => {
            let obj = JsonValue::Obj(vec![
                (
                    "gate_dir".to_owned(),
                    JsonValue::Str(store.gate_dir().display().to_string()),
                ),
                ("status".to_owned(), JsonValue::Str("ok".to_owned())),
            ]);
            write_stdout(&format!("{}\n", serialize_canonical(&obj)));
            0
        }
        Err(refusal) => {
            write_stdout(&format!("{}\n", refusal.to_canonical_json()));
            refusal.exit_code()
        }
    }
}

fn parse_u64_flag(raw: &str, pointer: &str) -> Result<u64, TenfoldRefusal> {
    if raw.is_empty()
        || !raw.bytes().all(|b| b.is_ascii_digit())
        || (raw.len() > 1 && raw.starts_with('0'))
    {
        return Err(TenfoldRefusal::noncanonical_number(
            pointer,
            format!("{raw:?}"),
            "non-negative base-10 integer milliseconds matching ^(0|[1-9][0-9]*)$",
            vec!["Supply --t0, --stop, and --cap-breach-horizon as canonical unsigned integer milliseconds".to_owned()],
        ));
    }
    raw.parse::<u64>().map_err(|_| {
        TenfoldRefusal::noncanonical_number(
            pointer,
            format!("{raw:?}"),
            "unsigned 64-bit integer milliseconds",
            vec!["Ensure millisecond timestamp fits within u64".to_owned()],
        )
    })
}

fn run_phase(args: &[String]) -> u8 {
    let Some(sub) = args.first().map(String::as_str) else {
        write_stderr(
            "usage: frob-tenfold phase attribute <intervals.ndjson> --t0 <ms> --stop <ms> [--cap-breach-horizon <ms>]\n",
        );
        return EXIT_REFUSAL_INPUT;
    };
    if sub != "attribute" {
        write_stderr(&format!(
            "frob-tenfold: unknown phase subcommand `{sub}`\n{HELP}"
        ));
        return EXIT_REFUSAL_INPUT;
    }

    let mut path: Option<&str> = None;
    let mut t0_ms: Option<u64> = None;
    let mut stop_ms: Option<u64> = None;
    let mut horizon_ms: Option<u64> = None;

    let mut i = 1usize;
    while i < args.len() {
        match args[i].as_str() {
            "--t0" => {
                let Some(val) = args.get(i + 1) else {
                    write_stderr("frob-tenfold: --t0 requires an integer millisecond argument\n");
                    return EXIT_REFUSAL_INPUT;
                };
                match parse_u64_flag(val, "/t0_ms") {
                    Ok(v) => t0_ms = Some(v),
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                }
                i += 2;
            }
            "--stop" => {
                let Some(val) = args.get(i + 1) else {
                    write_stderr("frob-tenfold: --stop requires an integer millisecond argument\n");
                    return EXIT_REFUSAL_INPUT;
                };
                match parse_u64_flag(val, "/stop_ms") {
                    Ok(v) => stop_ms = Some(v),
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                }
                i += 2;
            }
            "--cap-breach-horizon" => {
                let Some(val) = args.get(i + 1) else {
                    write_stderr(
                        "frob-tenfold: --cap-breach-horizon requires an integer millisecond argument\n",
                    );
                    return EXIT_REFUSAL_INPUT;
                };
                match parse_u64_flag(val, "/cap_breach_horizon_ms") {
                    Ok(v) => horizon_ms = Some(v),
                    Err(refusal) => {
                        write_stdout(&format!("{}\n", refusal.to_canonical_json()));
                        return refusal.exit_code();
                    }
                }
                i += 2;
            }
            other if other.starts_with('-') => {
                write_stderr(&format!(
                    "frob-tenfold: unknown flag `{other}` for `phase attribute`\n"
                ));
                return EXIT_REFUSAL_INPUT;
            }
            positional => {
                if path.is_some() {
                    write_stderr(
                        "frob-tenfold: unexpected extra positional argument for `phase attribute`\n",
                    );
                    return EXIT_REFUSAL_INPUT;
                }
                path = Some(positional);
                i += 1;
            }
        }
    }

    let (Some(file_path), Some(t0), Some(stop)) = (path, t0_ms, stop_ms) else {
        write_stderr(
            "usage: frob-tenfold phase attribute <intervals.ndjson> --t0 <ms> --stop <ms> [--cap-breach-horizon <ms>]\n",
        );
        return EXIT_REFUSAL_INPUT;
    };

    let bytes = match fs::read(file_path) {
        Ok(b) => b,
        Err(e) => {
            write_stderr(&format!(
                "frob-tenfold: unreadable file `{file_path}`: {e}\n"
            ));
            return EXIT_REFUSAL_INPUT;
        }
    };

    let intervals = match parse_intervals_bytes(&bytes) {
        Ok(ivs) => ivs,
        Err(refusal) => {
            write_stdout(&format!("{}\n", refusal.to_canonical_json()));
            return refusal.exit_code();
        }
    };

    let window = AttributionWindow {
        t0_ms: t0,
        t_stop_ms: stop,
        cap_breach_horizon_ms: horizon_ms,
    };

    match attribute_exclusive(&intervals, window) {
        Ok(table) => {
            write_stdout(&format!("{}\n", table.to_canonical_json()));
            0
        }
        Err(refusal) => {
            write_stdout(&format!("{}\n", refusal.to_canonical_json()));
            refusal.exit_code()
        }
    }
}

fn run_campaign(args: &[String]) -> u8 {
    let Some(sub) = args.first().map(String::as_str) else {
        write_stderr("usage: frob-tenfold campaign <start|verify|overturn> [args...]\n");
        return EXIT_REFUSAL_INPUT;
    };
    match sub {
        "start" => run_campaign_start(&args[1..]),
        "verify" => run_campaign_verify(&args[1..]),
        "overturn" => run_campaign_overturn(&args[1..]),
        other => {
            write_stderr(&format!(
                "frob-tenfold: unknown campaign subcommand `{other}`\n{HELP}"
            ));
            EXIT_REFUSAL_INPUT
        }
    }
}

fn emit_refusal_and_exit(refusal: &TenfoldRefusal) -> u8 {
    write_stdout(&format!("{}\n", refusal.to_canonical_json()));
    refusal.exit_code()
}

fn run_campaign_start(args: &[String]) -> u8 {
    let mut store_root: Option<PathBuf> = None;
    let mut gate: Option<GateId> = None;
    let mut arm: Option<Arm> = None;
    let mut stratum: Option<StratumId> = None;
    let mut family: Option<FamilyId> = None;
    let mut mission: Option<MissionHash> = None;
    let mut campaign: Option<CampaignIndex> = None;
    let mut regime: Option<Regime> = None;
    let mut answer_kind = MissionAnswerKind::QualifiedDesign;
    let mut deadline: Option<Millis> = None;
    let mut freeze: Option<Hash32> = None;
    let mut adjudication = AdjudicationLabel::SelfAdjudicated;
    let mut card_path: Option<PathBuf> = None;
    let mut agent_seed = AgentSamplingSeed::Unavailable;
    let mut optimizer_seeds: Vec<String> = Vec::new();
    let mut arm_world_seeds: Vec<String> = Vec::new();
    let mut cap_mem_kb: Option<u64> = None;
    let mut cap_event_file: Option<PathBuf> = None;
    let mut fault_file: Option<PathBuf> = None;
    let mut grace_ms = DEFAULT_TERMINATION_GRACE_MS;
    let mut late_grace_ms = DEFAULT_LATE_ADJUDICATION_GRACE_MS;
    let mut poll_ms = DEFAULT_POLL_INTERVAL_MS;
    let mut precondition_refusals: Vec<(String, u8)> = Vec::new();
    let mut arm_command: Vec<String> = Vec::new();

    let mut i = 0usize;
    while i < args.len() {
        let flag = args[i].as_str();
        if flag == "--" {
            arm_command.extend_from_slice(&args[i + 1..]);
            break;
        }
        let next_val = |idx: usize, name: &str| -> Result<&str, u8> {
            args.get(idx + 1).map(String::as_str).ok_or_else(|| {
                write_stderr(&format!("frob-tenfold: {name} requires an argument\n"));
                EXIT_REFUSAL_INPUT
            })
        };
        match flag {
            "--store" => match next_val(i, "--store") {
                Ok(v) => {
                    store_root = Some(PathBuf::from(v));
                    i += 2;
                }
                Err(c) => return c,
            },
            "--gate" => match next_val(i, "--gate") {
                Ok(v) => match GateId::parse(v, "/gate") {
                    Ok(g) => {
                        gate = Some(g);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--arm" => match next_val(i, "--arm") {
                Ok(v) => match Arm::parse(v, "/arm") {
                    Ok(a) => {
                        arm = Some(a);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--stratum" => match next_val(i, "--stratum") {
                Ok(v) => match StratumId::parse(v, "/stratum") {
                    Ok(s) => {
                        stratum = Some(s);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--family" => match next_val(i, "--family") {
                Ok(v) => match FamilyId::parse(v, "/family") {
                    Ok(f) => {
                        family = Some(f);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--mission" => match next_val(i, "--mission") {
                Ok(v) => match MissionHash::parse(v, "/mission") {
                    Ok(m) => {
                        mission = Some(m);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--campaign" => match next_val(i, "--campaign") {
                Ok(v) => match parse_u64_flag(v, "/campaign") {
                    Ok(n) => {
                        let Ok(n_i64) = i64::try_from(n) else {
                            let r = TenfoldRefusal::noncanonical_number(
                                "/campaign",
                                v.to_owned(),
                                "campaign index fitting in signed 64-bit integer",
                                vec!["Use a positive integer campaign index".to_owned()],
                            );
                            return emit_refusal_and_exit(&r);
                        };
                        match CampaignIndex::from_i64(n_i64, "/campaign") {
                            Ok(cidx) => {
                                campaign = Some(cidx);
                                i += 2;
                            }
                            Err(r) => return emit_refusal_and_exit(&r),
                        }
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--regime" => match next_val(i, "--regime") {
                Ok(v) => match Regime::parse(v, "/regime") {
                    Ok(r) => {
                        regime = Some(r);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--answer-kind" => match next_val(i, "--answer-kind") {
                Ok(v) => match MissionAnswerKind::parse(v, "/answer_kind") {
                    Ok(k) => {
                        answer_kind = k;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--deadline-s" => match next_val(i, "--deadline-s") {
                Ok(v) => match Millis::parse_canonical_seconds(v, "/deadline_s") {
                    Ok(d) => {
                        deadline = Some(d);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--freeze" => match next_val(i, "--freeze") {
                Ok(v) => match Hash32::parse_b3(v, "/freeze") {
                    Ok(h) => {
                        freeze = Some(h);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--adjudication" => match next_val(i, "--adjudication") {
                Ok(v) => match AdjudicationLabel::parse(v, "/adjudication") {
                    Ok(a) => {
                        adjudication = a;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--card" => match next_val(i, "--card") {
                Ok(v) => {
                    card_path = Some(PathBuf::from(v));
                    i += 2;
                }
                Err(c) => return c,
            },
            "--agent-seed" => match next_val(i, "--agent-seed") {
                Ok(v) => match AgentSamplingSeed::parse(v, "/seeds/agent_sampling") {
                    Ok(s) => {
                        agent_seed = s;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--optimizer-seed" => match next_val(i, "--optimizer-seed") {
                Ok(v) => {
                    optimizer_seeds.push(v.to_owned());
                    i += 2;
                }
                Err(c) => return c,
            },
            "--arm-world-seed" => match next_val(i, "--arm-world-seed") {
                Ok(v) => {
                    arm_world_seeds.push(v.to_owned());
                    i += 2;
                }
                Err(c) => return c,
            },
            "--cap-mem-kb" => match next_val(i, "--cap-mem-kb") {
                Ok(v) => match parse_u64_flag(v, "/cap_mem_kb") {
                    Ok(kb) => {
                        cap_mem_kb = Some(kb);
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--cap-event-file" => match next_val(i, "--cap-event-file") {
                Ok(v) => {
                    cap_event_file = Some(PathBuf::from(v));
                    i += 2;
                }
                Err(c) => return c,
            },
            "--fault-file" => match next_val(i, "--fault-file") {
                Ok(v) => {
                    fault_file = Some(PathBuf::from(v));
                    i += 2;
                }
                Err(c) => return c,
            },
            "--grace-ms" => match next_val(i, "--grace-ms") {
                Ok(v) => match parse_u64_flag(v, "/grace_ms") {
                    Ok(ms) => {
                        grace_ms = ms;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--late-grace-ms" => match next_val(i, "--late-grace-ms") {
                Ok(v) => match parse_u64_flag(v, "/late_grace_ms") {
                    Ok(ms) => {
                        late_grace_ms = ms;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--poll-ms" => match next_val(i, "--poll-ms") {
                Ok(v) => match parse_u64_flag(v, "/poll_ms") {
                    Ok(ms) => {
                        poll_ms = ms;
                        i += 2;
                    }
                    Err(r) => return emit_refusal_and_exit(&r),
                },
                Err(c) => return c,
            },
            "--precondition-refuse" => match next_val(i, "--precondition-refuse") {
                Ok(v) => {
                    let Some((reason_slug, code_str)) = v.rsplit_once(':') else {
                        write_stderr(
                            "frob-tenfold: --precondition-refuse expects <reason>:<exit_code>\n",
                        );
                        return EXIT_REFUSAL_INPUT;
                    };
                    let Ok(code) = code_str.parse::<u8>() else {
                        write_stderr("frob-tenfold: invalid exit code in --precondition-refuse\n");
                        return EXIT_REFUSAL_INPUT;
                    };
                    precondition_refusals.push((reason_slug.to_owned(), code));
                    i += 2;
                }
                Err(c) => return c,
            },
            other => {
                write_stderr(&format!(
                    "frob-tenfold: unknown flag `{other}` for `campaign start`\n"
                ));
                return EXIT_REFUSAL_INPUT;
            }
        }
    }

    let (
        Some(store_root),
        Some(gate),
        Some(arm),
        Some(stratum),
        Some(family),
        Some(mission),
        Some(campaign),
        Some(regime),
        Some(deadline),
        Some(freeze),
        Some(card_path),
    ) = (
        store_root, gate, arm, stratum, family, mission, campaign, regime, deadline, freeze,
        card_path,
    )
    else {
        write_stderr(
            "usage: frob-tenfold campaign start --store <dir> --gate <gate> --arm <A|B|C|D> \
             --stratum <stratum> --family <f:...> --mission <b3:...> --campaign <idx> \
             --regime <cold|warm> --deadline-s <H> --freeze <b3:...> --card <path> \
             [--answer-kind <kind>] [--adjudication <label>] [--cap-mem-kb <kb>] -- <arm-cmd...>\n",
        );
        return EXIT_REFUSAL_INPUT;
    };

    let mut preconditions = PreconditionRegistry::new();
    for (idx, (reason_slug, code)) in precondition_refusals.into_iter().enumerate() {
        preconditions.register(format!("cli-precondition-{idx}"), "CLI", move |_ctx| {
            Err(PreconditionRefusal::new(
                reason_slug.clone(),
                code,
                "/preconditions",
                format!("refused by registered start precondition `{reason_slug}`"),
                "all registered start preconditions satisfied before card_delivered",
                vec![
                    "Resolve the refused start precondition before starting the campaign"
                        .to_owned(),
                ],
            ))
        });
    }

    let cfg = TimedCampaignConfig {
        store_root,
        gate,
        arm,
        stratum,
        family,
        mission,
        campaign,
        regime,
        answer_kind,
        deadline,
        freeze,
        adjudication,
        seeds: CampaignSeeds {
            agent_sampling: agent_seed,
            optimizer: optimizer_seeds,
            arm_world: arm_world_seeds,
        },
        card_path,
        arm_command,
        cap_mem_kb,
        cap_event_file,
        fault_file,
        termination_grace_ms: grace_ms,
        late_adjudication_grace_ms: late_grace_ms,
        poll_interval_ms: poll_ms,
        assume_steady_clock: None,
    };

    match run_timed_campaign(&cfg, &preconditions) {
        Ok(res) => {
            let clock_val = match res.record.clock {
                Some(c) => JsonValue::Str(c.to_canonical_seconds()),
                None => JsonValue::Null,
            };
            let obj = JsonValue::Obj(vec![
                ("accepted".to_owned(), JsonValue::Bool(res.record.accepted)),
                (
                    "arm_pgid".to_owned(),
                    JsonValue::Int(i64::from(res.arm_pgid)),
                ),
                (
                    "campaign_dir".to_owned(),
                    JsonValue::Str(res.campaign_dir.display().to_string()),
                ),
                ("censored".to_owned(), JsonValue::Bool(res.record.censored)),
                ("clock_s".to_owned(), clock_val),
                (
                    "deadline_s".to_owned(),
                    JsonValue::Str(res.record.deadline.to_canonical_seconds()),
                ),
                (
                    "hash".to_owned(),
                    JsonValue::Str(res.record.hash.to_b3_string()),
                ),
                (
                    "outcome".to_owned(),
                    JsonValue::Str(res.record.outcome.as_str().to_owned()),
                ),
                (
                    "process_tree_gone".to_owned(),
                    JsonValue::Bool(res.process_tree_gone),
                ),
                (
                    "record_path".to_owned(),
                    JsonValue::Str(res.record_path.display().to_string()),
                ),
                ("status".to_owned(), JsonValue::Str("ok".to_owned())),
            ]);
            write_stdout(&format!("{}\n", serialize_canonical(&obj)));
            0
        }
        Err(refusal) => {
            write_stdout(&format!("{}\n", refusal.to_canonical_json()));
            refusal.exit_code
        }
    }
}

fn run_campaign_verify(args: &[String]) -> u8 {
    if args.len() != 1 {
        write_stderr("usage: frob-tenfold campaign verify <campaign.json>\n");
        return EXIT_REFUSAL_INPUT;
    }
    let path = &args[0];
    let bytes = match fs::read(path) {
        Ok(b) => b,
        Err(e) => {
            write_stderr(&format!("frob-tenfold: unreadable file `{path}`: {e}\n"));
            return EXIT_REFUSAL_INPUT;
        }
    };
    match CampaignRecord::parse_bytes(&bytes) {
        Ok(rec) => {
            let clock_val = match rec.clock {
                Some(c) => JsonValue::Str(c.to_canonical_seconds()),
                None => JsonValue::Null,
            };
            let restricted_val = match rec.restricted_time() {
                Some(r) => JsonValue::Str(r.to_canonical_seconds()),
                None => JsonValue::Null,
            };
            let obj = JsonValue::Obj(vec![
                ("accepted".to_owned(), JsonValue::Bool(rec.accepted)),
                ("censored".to_owned(), JsonValue::Bool(rec.censored)),
                ("clock_s".to_owned(), clock_val),
                (
                    "deadline_s".to_owned(),
                    JsonValue::Str(rec.deadline.to_canonical_seconds()),
                ),
                ("hash".to_owned(), JsonValue::Str(rec.hash.to_b3_string())),
                (
                    "outcome".to_owned(),
                    JsonValue::Str(rec.outcome.as_str().to_owned()),
                ),
                ("restricted_s".to_owned(), restricted_val),
                ("status".to_owned(), JsonValue::Str("ok".to_owned())),
            ]);
            write_stdout(&format!("{}\n", serialize_canonical(&obj)));
            0
        }
        Err(refusal) => emit_refusal_and_exit(&refusal),
    }
}

fn run_campaign_overturn(args: &[String]) -> u8 {
    let mut path: Option<&str> = None;
    let mut store_root: Option<PathBuf> = None;
    let mut reason: Option<&str> = None;

    let mut i = 0usize;
    while i < args.len() {
        match args[i].as_str() {
            "--store" => {
                let Some(v) = args.get(i + 1) else {
                    write_stderr("frob-tenfold: --store requires a directory argument\n");
                    return EXIT_REFUSAL_INPUT;
                };
                store_root = Some(PathBuf::from(v));
                i += 2;
            }
            "--reason" => {
                let Some(v) = args.get(i + 1) else {
                    write_stderr("frob-tenfold: --reason requires a text argument\n");
                    return EXIT_REFUSAL_INPUT;
                };
                reason = Some(v.as_str());
                i += 2;
            }
            other if other.starts_with('-') => {
                write_stderr(&format!(
                    "frob-tenfold: unknown flag `{other}` for `campaign overturn`\n"
                ));
                return EXIT_REFUSAL_INPUT;
            }
            positional => {
                if path.is_some() {
                    write_stderr("frob-tenfold: unexpected extra positional argument\n");
                    return EXIT_REFUSAL_INPUT;
                }
                path = Some(positional);
                i += 1;
            }
        }
    }

    let (Some(file_path), Some(store_root), Some(reason_text)) = (path, store_root, reason) else {
        write_stderr(
            "usage: frob-tenfold campaign overturn <campaign.json> --store <dir> --reason <text>\n",
        );
        return EXIT_REFUSAL_INPUT;
    };

    let bytes = match fs::read(file_path) {
        Ok(b) => b,
        Err(e) => {
            write_stderr(&format!(
                "frob-tenfold: unreadable file `{file_path}`: {e}\n"
            ));
            return EXIT_REFUSAL_INPUT;
        }
    };
    let original = match CampaignRecord::parse_bytes(&bytes) {
        Ok(r) => r,
        Err(refusal) => return emit_refusal_and_exit(&refusal),
    };
    let store = GateStore::new(store_root, original.gate.clone());
    match write_overturn_record(&store, &original, reason_text) {
        Ok((overturned, rec_path, _)) => {
            let obj = JsonValue::Obj(vec![
                (
                    "clock_s".to_owned(),
                    JsonValue::Str(
                        overturned
                            .clock
                            .unwrap_or(overturned.deadline)
                            .to_canonical_seconds(),
                    ),
                ),
                (
                    "hash".to_owned(),
                    JsonValue::Str(overturned.hash.to_b3_string()),
                ),
                (
                    "outcome".to_owned(),
                    JsonValue::Str(overturned.outcome.as_str().to_owned()),
                ),
                (
                    "record_path".to_owned(),
                    JsonValue::Str(rec_path.display().to_string()),
                ),
                ("status".to_owned(), JsonValue::Str("ok".to_owned())),
                (
                    "supersedes".to_owned(),
                    JsonValue::Str(original.hash.to_b3_string()),
                ),
            ]);
            write_stdout(&format!("{}\n", serialize_canonical(&obj)));
            0
        }
        Err(refusal) => emit_refusal_and_exit(&refusal),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(first) = args.first().map(String::as_str) else {
        write_stderr(HELP);
        return ExitCode::from(EXIT_REFUSAL_INPUT);
    };

    let code = match first {
        "--help" | "-h" | "help" => {
            write_stdout(HELP);
            0
        }
        "record" => run_record(&args[1..]),
        "store" => run_store(&args[1..]),
        "campaign" => run_campaign(&args[1..]),
        "phase" => run_phase(&args[1..]),
        other => {
            write_stderr(&format!("frob-tenfold: unknown command `{other}`\n{HELP}"));
            EXIT_REFUSAL_INPUT
        }
    };
    ExitCode::from(code)
}
